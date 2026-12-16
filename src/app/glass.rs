//! Frosted glass: what lies behind something see-through, blurred. egui cannot do that, the graphics
//! card can: when everything below is drawn (a paint callback), the picture so far is copied at half
//! its size, blurred (a Gaussian, across, then down) and put into a texture as large as the window,
//! which a mesh then shows. Sharp, the same picture can be shown bent (water). Needs egui and eframe's OpenGL (glow) painter; without it, or when a
//! shader fails, the mesh stays empty and what is see-through is merely see-through.

use eframe::egui::{self, pos2, Color32, ColorImage, Context, Mesh, Pos2, Rect, Shape, TextureHandle, TextureId, TextureOptions};
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext as _};
use std::sync::{Arc, Mutex};

/// The picture of what lies below, for one Challenger window (one for all that lies above each
/// other in it: each is drawn right after its own picture was taken).
#[derive(Default)]
pub struct Glass {
    /// egui's texture, and how large it was made (by us: egui only knows a single point).
    image: Option<(TextureHandle, Arc<Mutex<[i32; 2]>>)>,
}

impl Glass {
    /// What lies behind `sheet`, whose points `to` puts on the screen (bent: in `cells` × `cells`
    /// parts), blurred by `blur` points (as in CSS), each point of the sheet shown with `alpha`.
    /// To be drawn right before what is see-through.
    pub fn behind(&mut self, ctx: &Context, sheet: Rect, to: &dyn Fn(Pos2) -> Pos2, cells: u32, blur: f32, alpha: &dyn Fn(Pos2) -> f32) -> Shape {
        let mut mesh = mesh(sheet, to, cells, ctx.viewport_rect(), alpha);
        let region = mesh.calc_bounds().intersect(ctx.viewport_rect());
        if !region.is_positive() {
            return Shape::Noop;
        }
        let (image, taken) = self.picture(ctx, region, blur);
        mesh.texture_id = image;
        Shape::Vec(vec![taken, Shape::mesh(mesh)])
    }

    /// Takes the picture of all that is drawn so far within `region`, blurred by `blur` points (0 =
    /// sharp), when the shape given back is painted; `place` says where a point is in it.
    pub fn picture(&mut self, ctx: &Context, region: Rect, blur: f32) -> (TextureId, Shape) {
        let (image, made) = self.image.get_or_insert_with(|| {
            let point = ColorImage::filled([1, 1], Color32::TRANSPARENT);
            (ctx.load_texture("glass", point, TextureOptions::LINEAR), Arc::new(Mutex::new([1, 1])))
        });
        let (image, made) = (image.id(), made.clone());
        // Blurred it needs only half the points.
        let sharp = blur <= 0.0;
        let scale = ctx.pixels_per_point() / if sharp { 1.0 } else { 2.0 };
        let (part, sigma) = (texels(region, ctx.viewport_rect(), scale), blur * scale);
        let work = move |info: egui::PaintCallbackInfo, painter: &egui_glow::Painter| {
            let Some(into) = painter.texture(image) else { return };
            let mut tools = TOOLS.lock().unwrap_or_else(|e| e.into_inner());
            let mut made = made.lock().unwrap_or_else(|e| e.into_inner());
            let gl = painter.gl();
            let screen = info.screen_size_px.map(|x| x as i32);
            let size = if sharp { screen } else { screen.map(|x| ((x + 1) / 2).max(1)) };
            // SAFETY: eframe has made its context current to paint; all windows share it.
            unsafe {
                if matches!(*tools, Tools::None) {
                    *tools = Kit::new(gl).map_or_else(
                        |e| {
                            eprintln!("glass: {e}");
                            Tools::Failed
                        },
                        Tools::Ready,
                    );
                }
                let Tools::Ready(kit) = &mut *tools else { return };
                if *made != size {
                    gl.active_texture(glow::TEXTURE0);
                    room(gl, into, size);
                    *made = size;
                }
                if sharp {
                    kit.copy(gl, into, screen, part);
                } else {
                    kit.blur(gl, into, size, screen, part, sigma);
                }
            }
        };
        (image, Shape::Callback(egui::PaintCallback { rect: region, callback: Arc::new(egui_glow::CallbackFn::new(work)) }))
    }

    /// Nothing see-through is open: gives the memory back.
    pub fn clear(&mut self) {
        self.image = None;
    }
}

/// Where the point `p` of the window is in the picture. OpenGL's pictures begin at the bottom.
pub fn place(screen: Rect, p: Pos2) -> Pos2 {
    pos2((p.x - screen.min.x) / screen.width(), 1.0 - (p.y - screen.min.y) / screen.height())
}

/// Makes the texture as large as `size`, empty.
unsafe fn room(gl: &glow::Context, texture: glow::Texture, size: [i32; 2]) {
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        let (format, none) = (glow::RGBA8 as i32, glow::PixelUnpackData::Slice(None));
        gl.tex_image_2d(glow::TEXTURE_2D, 0, format, size[0], size[1], 0, glow::RGBA, glow::UNSIGNED_BYTE, none);
    }
}

/// `sheet` on the screen, showing the part of the picture that lies there.
fn mesh(sheet: Rect, to: &dyn Fn(Pos2) -> Pos2, cells: u32, screen: Rect, alpha: &dyn Fn(Pos2) -> f32) -> Mesh {
    let mut mesh = Mesh::default();
    let n = cells.max(1);
    for j in 0..=n {
        for i in 0..=n {
            let k = egui::vec2(i as f32, j as f32) / n as f32;
            let at = sheet.min + sheet.size() * k;
            let (p, color) = (to(at), Color32::from_white_alpha((alpha(at).clamp(0.0, 1.0) * 255.0).round() as u8));
            mesh.vertices.push(egui::epaint::Vertex { pos: p, uv: place(screen, p), color });
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            mesh.add_triangle(a, a + 1, a + n + 1);
            mesh.add_triangle(a + 1, a + n + 1, a + n + 2);
        }
    }
    mesh
}

/// Where `region` lies in the picture (`scale` of its points to one of egui's): left, bottom, right, top (counted from the bottom).
fn texels(region: Rect, screen: Rect, scale: f32) -> [i32; 4] {
    let r = region.translate(-screen.min.to_vec2());
    let height = screen.height();
    // One more on each side for the smoothing between two of them.
    [
        (r.min.x * scale).floor() as i32 - 1,
        ((height - r.max.y) * scale).floor() as i32 - 1,
        (r.max.x * scale).ceil() as i32 + 1,
        ((height - r.min.y) * scale).ceil() as i32 + 1,
    ]
}

/// One set for the whole program: all windows are painted with the same OpenGL context.
static TOOLS: Mutex<Tools> = Mutex::new(Tools::None);

enum Tools {
    None,
    Ready(Kit),
    Failed,
}

struct Kit {
    program: glow::Program,
    vao: glow::VertexArray,
    frame: glow::Framebuffer,
    /// The copy, and it blurred across.
    half: glow::Texture,
    across: glow::Texture,
    size: [i32; 2],
    step: Option<glow::UniformLocation>,
    sigma: Option<glow::UniformLocation>,
}

/// One triangle that covers everything.
const VERTEX: &str = "
out vec2 uv;
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    uv = p;
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";

/// Two neighbours are read at once, between them.
const FRAGMENT: &str = "
uniform sampler2D picture;
uniform vec2 one;
uniform float sigma;
in vec2 uv;
out vec4 color;
void main() {
    vec3 sum = texture(picture, uv).rgb;
    float all = 1.0;
    float k = -0.5 / (sigma * sigma);
    int far = int(ceil(sigma * 3.0));
    for (int i = 1; i <= far; i += 2) {
        float a = exp(k * float(i * i));
        float b = exp(k * float((i + 1) * (i + 1)));
        vec2 at = one * (float(i) + b / (a + b));
        sum += (a + b) * (texture(picture, uv + at).rgb + texture(picture, uv - at).rgb);
        all += 2.0 * (a + b);
    }
    color = vec4(sum / all, 1.0);
}";

impl Kit {
    unsafe fn new(gl: &glow::Context) -> Result<Kit, String> {
        unsafe {
            let version = ShaderVersion::get(gl);
            if !version.is_new_shader_interface() {
                return Err("OpenGL too old".into());
            }
            let program = gl.create_program()?;
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, &format!("{}{source}", version.version_declaration()));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            Ok(Kit {
                program,
                vao: gl.create_vertex_array()?,
                frame: gl.create_framebuffer()?,
                half: gl.create_texture()?,
                across: gl.create_texture()?,
                size: [0, 0],
                step: gl.get_uniform_location(program, "one"),
                sigma: gl.get_uniform_location(program, "sigma"),
            })
        }
    }

    /// Copies what `screen` (pixels) shows so far into `into` (as large), only where `part` is.
    unsafe fn copy(&self, gl: &glow::Context, into: glow::Texture, screen: [i32; 2], part: [i32; 4]) {
        unsafe {
            let shown = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(part[0], part[1], (part[2] - part[0]).max(0), (part[3] - part[1]).max(0));
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, shown);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.frame));
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(into), 0);
            let [w, h] = screen;
            gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, shown);
        }
    }

    /// Blurs what `screen` (pixels) shows so far into `into` (`size`), only where `part` is.
    /// egui sets up its own state again afterwards, but for the framebuffer.
    unsafe fn blur(&mut self, gl: &glow::Context, into: glow::Texture, size: [i32; 2], screen: [i32; 2], part: [i32; 4], sigma: f32) {
        unsafe {
            let shown = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.active_texture(glow::TEXTURE0);
            if self.size != size {
                for t in [self.half, self.across] {
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    for (what, how) in [
                        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                    ] {
                        gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
                    }
                    room(gl, t, size);
                }
                self.size = size;
            }
            // Very small ones would divide by nothing.
            let sigma = sigma.max(0.3);
            let more = (sigma * 3.0).ceil() as i32 + 2;
            let [left, bottom, right, top] = part;
            let only = |x: i32, y: i32| gl.scissor(left - x, bottom - y, (right - left + 2 * x).max(0), (top - bottom + 2 * y).max(0));
            let draw_to = |t: glow::Texture| gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
            gl.disable(glow::BLEND);
            gl.enable(glow::SCISSOR_TEST);

            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, shown);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.frame));
            draw_to(self.half);
            only(more, more);
            gl.blit_framebuffer(0, 0, screen[0], screen[1], 0, 0, size[0], size[1], glow::COLOR_BUFFER_BIT, glow::LINEAR);

            gl.viewport(0, 0, size[0], size[1]);
            gl.use_program(Some(self.program));
            gl.uniform_1_f32(self.sigma.as_ref(), sigma);
            gl.bind_vertex_array(Some(self.vao));
            for (from, to, one, high) in [(self.half, self.across, [1.0 / size[0] as f32, 0.0], more), (self.across, into, [0.0, 1.0 / size[1] as f32], 0)] {
                draw_to(to);
                only(0, high);
                gl.bind_texture(glow::TEXTURE_2D, Some(from));
                gl.uniform_2_f32(self.step.as_ref(), one[0], one[1]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    #[test]
    fn shows_the_part_of_the_picture_behind_it() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 500.0));
        let sheet = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0));
        // Moved: the picture does not move along.
        let m = mesh(sheet, &|p| p + vec2(50.0, 0.0), 2, screen, &|_| 1.0);
        assert_eq!((m.vertices.len(), m.indices.len()), (9, 24));
        assert_eq!((m.vertices[0].pos, m.vertices[0].uv), (pos2(150.0, 50.0), pos2(0.15, 0.9)));
        assert_eq!((m.vertices[8].pos, m.vertices[8].uv), (pos2(350.0, 150.0), pos2(0.35, 0.7)));
        assert_eq!(texels(sheet, screen, 1.0), [99, 349, 301, 451]);
    }
}
