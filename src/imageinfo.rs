//! Picture previews and picture details (size, colour, EXIF) via macOS ImageIO.
//!
//! ImageIO reads every format macOS knows (JPEG, PNG, HEIC, GIF, TIFF, WebP,
//! camera RAW …), scales JPEGs while decoding (fast even for large photos),
//! applies the EXIF orientation and converts colour profiles to sRGB.
//! Everything here is thread-safe and meant to run on a background thread.

use crate::i18n::{en, t, tf};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURLRef, CFURL};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::Path;

type CGImageSourceRef = *const c_void;
type CGImageRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGContextRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    fn CGImageSourceCreateWithData(data: core_foundation::data::CFDataRef, options: CFDictionaryRef) -> CGImageSourceRef;
    fn CGImageSourceCreateWithURL(url: CFURLRef, options: CFDictionaryRef) -> CGImageSourceRef;
    fn CGImageSourceGetCount(src: CGImageSourceRef) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(src: CGImageSourceRef, index: usize, options: CFDictionaryRef) -> CFDictionaryRef;
    fn CGImageSourceCreateThumbnailAtIndex(src: CGImageSourceRef, index: usize, options: CFDictionaryRef) -> CGImageRef;
    static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
    static kCGImageSourceShouldCache: CFStringRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetWidth(img: CGImageRef) -> usize;
    fn CGImageGetHeight(img: CGImageRef) -> usize;
    fn CGImageRelease(img: CGImageRef);
    fn CGColorSpaceCreateWithName(name: CFStringRef) -> CGColorSpaceRef;
    fn CGColorSpaceRelease(cs: CGColorSpaceRef);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, cs: CGColorSpaceRef, info: u32) -> CGContextRef;
    fn CGContextDrawImage(c: CGContextRef, rect: CGRect, img: CGImageRef);
    fn CGContextRelease(c: CGContextRef);
    static kCGColorSpaceSRGB: CFStringRef;
}

/// kCGImageAlphaPremultipliedLast: RGBA bytes, colour premultiplied by alpha.
const RGBA_PREMULTIPLIED: u32 = 1;

/// A property value read from the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<Val>),
    Map(BTreeMap<String, Val>),
}

impl Val {
    pub(crate) fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(m) => m.get(key),
            _ => None,
        }
    }
    /// The string under `key`, "" if there is none.
    pub(crate) fn str(&self, key: &str) -> &str {
        match self.get(key) {
            Some(Val::Str(s)) => s,
            _ => "",
        }
    }
    /// The items of a list, none for anything else.
    pub(crate) fn list(&self) -> &[Val] {
        match self {
            Val::List(l) => l,
            _ => &[],
        }
    }
    pub(crate) fn num(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            Val::Bool(b) => Some(*b as u8 as f64),
            Val::List(l) => l.first()?.num(),
            Val::Str(s) => s.trim().parse().ok(),
            Val::Map(_) => None,
        }
    }
    fn text(&self) -> Option<String> {
        match self {
            Val::Str(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            Val::Num(n) => Some(fmt_num(*n, 4)),
            Val::Bool(b) => Some(b.to_string()),
            Val::List(l) => Some(l.iter().filter_map(Val::text).collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty()),
            Val::Map(_) => None,
        }
    }
    fn path(&self, keys: &[&str]) -> Option<&Val> {
        keys.iter().try_fold(self, |v, k| v.get(k))
    }
}

/// What the details pane shows about a picture.
#[derive(Clone, Debug, Default)]
pub struct ImageInfo {
    /// Pixel size as shown (EXIF orientation applied).
    pub width: u32,
    pub height: u32,
    /// Section "Bild": (German label, value).
    pub image: Vec<(&'static str, String)>,
    /// Section "Aufnahme" (camera data from EXIF / TIFF / GPS).
    pub photo: Vec<(&'static str, String)>,
    /// Latitude, longitude.
    pub gps: Option<(f64, f64)>,
    /// Every property as "group › key" = value, for "Alle Metadaten".
    pub all: Vec<(String, String)>,
}

/// A decoded preview: premultiplied sRGB RGBA, `w`×`h` pixels.
pub struct Preview {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub alpha: bool,
    /// It has more pictures to be shown one after the other (`play`).
    pub moves: bool,
}

/// Preview no larger than `max_px` on its long side plus the picture's details.
/// `None` if macOS cannot read the file as a picture.
pub fn load(path: &Path, max_px: usize) -> Option<(Preview, ImageInfo)> {
    open(path, max_px, true).map(|(pv, info)| (pv, info.unwrap_or_default()))
}

/// Only the preview (thumbnails in the icon views): skips the metadata.
pub fn thumbnail(path: &Path, max_px: usize) -> Option<Preview> {
    open(path, max_px, false).map(|(pv, _)| pv)
}

fn open(path: &Path, max_px: usize, details: bool) -> Option<(Preview, Option<ImageInfo>)> {
    let url = CFURL::from_path(path, false)?;
    // SAFETY: plain ImageIO / CoreGraphics calls; every object created here is
    // released exactly once, the bitmap buffer outlives the drawing context.
    unsafe {
        let no_cache = CFDictionary::from_CFType_pairs(&[(
            CFString::wrap_under_get_rule(kCGImageSourceShouldCache).as_CFType(),
            CFBoolean::false_value().as_CFType(),
        )]);
        let src = CGImageSourceCreateWithURL(url.as_concrete_TypeRef(), no_cache.as_concrete_TypeRef());
        if src.is_null() {
            return None;
        }
        let src_cf = CFType::wrap_under_create_rule(src as CFTypeRef);
        let frames = CGImageSourceGetCount(src);
        if frames == 0 {
            return None;
        }
        let props = if details {
            let props_ref = CGImageSourceCopyPropertiesAtIndex(src, 0, std::ptr::null());
            Some(if props_ref.is_null() {
                Val::Map(BTreeMap::new())
            } else {
                to_val(&CFType::wrap_under_create_rule(props_ref as CFTypeRef))
            })
        } else {
            None
        };
        let img = CGImageSourceCreateThumbnailAtIndex(src, 0, scaled(max_px).as_concrete_TypeRef());
        drop(src_cf);
        let (w, h, rgba) = bitmap(img)?;
        let alpha = match &props {
            Some(p) => p.get("HasAlpha").and_then(Val::num).unwrap_or(0.0) != 0.0,
            None => see_through(&rgba),
        };
        let moves = frames > 1 && props.as_ref().is_some_and(|p| delay(p).is_some());
        Some((Preview { w, h, rgba, alpha, moves }, props.map(|p| describe(&p, frames))))
    }
}

/// Larger animations stay still: they are kept in memory while they play.
const MOST_BYTES: u64 = 200 << 20;

/// Plays an animated picture (GIF, APNG, WebP …) over and over: `each` gets every picture, complete
/// and no larger than `max_px`, with the seconds it stays, until it says false. The file is read
/// at once, so it can be changed and its drive ejected meanwhile.
pub fn play(path: &Path, max_px: usize, mut each: impl FnMut(Preview, f64) -> bool) {
    if std::fs::metadata(path).map_or(true, |m| m.len() > MOST_BYTES) {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else { return };
    let data = core_foundation::data::CFData::from_arc(std::sync::Arc::new(bytes));
    // SAFETY: as in `open`.
    unsafe {
        let src = CGImageSourceCreateWithData(data.as_concrete_TypeRef(), std::ptr::null());
        if src.is_null() {
            return;
        }
        let _src = CFType::wrap_under_create_rule(src as CFTypeRef);
        let (count, opts) = (CGImageSourceGetCount(src), scaled(max_px));
        let picture = |n| {
            let props = CGImageSourceCopyPropertiesAtIndex(src, n, std::ptr::null());
            let secs = if props.is_null() { None } else { delay(&to_val(&CFType::wrap_under_create_rule(props as CFTypeRef))) };
            let (w, h, rgba) = bitmap(CGImageSourceCreateThumbnailAtIndex(src, n, opts.as_concrete_TypeRef()))?;
            let alpha = see_through(&rgba);
            Some((Preview { w, h, rgba, alpha, moves: true }, secs.unwrap_or(0.1)))
        };
        let mut shown = true;
        while count > 1 && shown {
            shown = false;
            for n in 0..count {
                // (A damaged one is left out; none at all ends it.)
                let Some((pv, secs)) = objc2::rc::autoreleasepool(|_| picture(n)) else { continue };
                shown = true;
                if !each(pv, secs) {
                    return;
                }
            }
        }
    }
}

/// Seconds a picture of an animation stays; nothing for pages, bursts and other files with several.
fn delay(p: &Val) -> Option<f64> {
    let kind = ["{GIF}", "{PNG}", "{WebP}", "{HEICS}"].iter().find_map(|k| p.get(k).filter(|v| v.get("DelayTime").is_some()))?;
    let secs = kind.get("UnclampedDelayTime").and_then(Val::num).filter(|s| *s > 0.0).or(kind.get("DelayTime")?.num())?;
    // "As fast as you can" was meant for old computers: like browsers.
    Some(if secs < 0.011 { 0.1 } else { secs })
}

fn see_through(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|px| px[3] < 255)
}

/// How ImageIO shall decode: upright, no larger than `max_px`.
fn scaled(max_px: usize) -> CFDictionary<CFType, CFType> {
    // SAFETY: constant strings of ImageIO.
    unsafe {
        CFDictionary::from_CFType_pairs(&[
            (CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailFromImageAlways).as_CFType(), CFBoolean::true_value().as_CFType()),
            (CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailWithTransform).as_CFType(), CFBoolean::true_value().as_CFType()),
            (CFString::wrap_under_get_rule(kCGImageSourceThumbnailMaxPixelSize).as_CFType(), CFNumber::from(max_px as i64).as_CFType()),
            (CFString::wrap_under_get_rule(kCGImageSourceShouldCache).as_CFType(), CFBoolean::false_value().as_CFType()),
        ])
    }
}

/// The pixels of `img`, which is released: size, premultiplied sRGB RGBA.
unsafe fn bitmap(img: CGImageRef) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        if img.is_null() {
            return None;
        }
        let (w, h) = (CGImageGetWidth(img), CGImageGetHeight(img));
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            CGImageRelease(img);
            return None;
        }
        let mut rgba = vec![0u8; w * h * 4];
        let cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr() as *mut c_void, w, h, 8, w * 4, cs, RGBA_PREMULTIPLIED);
        if !ctx.is_null() {
            CGContextDrawImage(ctx, CGRect { x: 0.0, y: 0.0, w: w as f64, h: h as f64 }, img);
            CGContextRelease(ctx);
        }
        CGColorSpaceRelease(cs);
        CGImageRelease(img);
        (!ctx.is_null()).then_some((w, h, rgba))
    }
}

/// A property list (XML or binary; also diskutil's `-plist` output) as `Val`.
pub fn plist(data: &[u8]) -> Option<Val> {
    let data = core_foundation::data::CFData::from_buffer(data);
    let (p, _) = core_foundation::propertylist::create_with_data(data, 0).ok()?;
    if p.is_null() {
        return None;
    }
    // SAFETY: from a "Create" function: this is the one reference, released on drop.
    let v = unsafe { CFType::wrap_under_create_rule(p as CFTypeRef) };
    Some(to_val(&v))
}

/// CoreFoundation property value → `Val`.
fn to_val(v: &CFType) -> Val {
    if let Some(s) = v.downcast::<CFString>() {
        return Val::Str(s.to_string());
    }
    if let Some(b) = v.downcast::<CFBoolean>() {
        return Val::Bool(b.into());
    }
    if let Some(n) = v.downcast::<CFNumber>() {
        return Val::Num(n.to_f64().or_else(|| n.to_i64().map(|i| i as f64)).unwrap_or(0.0));
    }
    if let Some(a) = v.downcast::<CFArray>() {
        // SAFETY: the array holds CF objects; each is retained by the wrapper.
        return Val::List(a.iter().map(|p| to_val(unsafe { &CFType::wrap_under_get_rule(*p as CFTypeRef) })).collect());
    }
    if let Some(d) = v.downcast::<CFDictionary>() {
        let (keys, vals) = d.get_keys_and_values();
        let mut m = BTreeMap::new();
        for (k, v) in keys.into_iter().zip(vals) {
            // SAFETY: keys and values of a CF dictionary are CF objects.
            let (k, v) = unsafe { (CFType::wrap_under_get_rule(k as CFTypeRef), CFType::wrap_under_get_rule(v as CFTypeRef)) };
            let key = k.downcast::<CFString>().map(|s| s.to_string()).unwrap_or_else(|| format!("{k:?}"));
            m.insert(key, to_val(&v));
        }
        return Val::Map(m);
    }
    Val::Str(String::new())
}

/// Number with up to `prec` decimals, trailing zeros removed, comma in German.
pub fn fmt_num(v: f64, prec: usize) -> String {
    let mut s = format!("{v:.prec$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        s = "0".into();
    }
    if en() {
        s
    } else {
        s.replace('.', ",")
    }
}

/// 1/120 s, 0,5 s, 2 s
fn fmt_exposure(t: f64) -> String {
    if t > 0.0 && t < 0.3 {
        format!("1/{} s", (1.0 / t).round())
    } else {
        format!("{} s", fmt_num(t, 1))
    }
}

/// "2026:11:08 14:29:01" → local date format like the file list.
fn fmt_exif_date(s: &str) -> String {
    match chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y:%m:%d %H:%M:%S") {
        Ok(dt) if en() => dt.format("%-m/%-d/%Y %-I:%M %p").to_string(),
        Ok(dt) => dt.format("%d.%m.%Y %H:%M").to_string(),
        Err(_) => s.trim().to_string(),
    }
}

/// 47,37690° N, 8,54170° O
pub fn fmt_gps(lat: f64, lon: f64) -> String {
    let ns = if lat >= 0.0 { t("N") } else { t("S") };
    let ew = if lon >= 0.0 { t("O") } else { t("W") };
    format!("{}° {ns}, {}° {ew}", fmt_num(lat.abs(), 5), fmt_num(lon.abs(), 5))
}

/// Turns ImageIO's property dictionary into the rows of the details pane.
pub fn describe(p: &Val, frames: usize) -> ImageInfo {
    let mut info = ImageInfo::default();
    let n = |k: &str| p.get(k).and_then(Val::num);
    let (mut w, mut h) = (n("PixelWidth").unwrap_or(0.0) as u32, n("PixelHeight").unwrap_or(0.0) as u32);
    // Orientations 5–8 turn the picture by 90°.
    if matches!(n("Orientation").map(|o| o as u32), Some(5..=8)) {
        std::mem::swap(&mut w, &mut h);
    }
    info.width = w;
    info.height = h;
    if w > 0 && h > 0 {
        let mp = w as f64 * h as f64 / 1e6;
        let mut s = format!("{w} × {h}");
        if mp >= 0.95 {
            s += &format!(" ({} MP)", fmt_num(mp, 1));
        }
        info.image.push(("Abmessungen", s));
    }
    if let Some(dx) = n("DPIWidth").filter(|d| *d > 0.0) {
        let dy = n("DPIHeight").unwrap_or(dx);
        let s = if (dx - dy).abs() < 0.5 { format!("{} dpi", fmt_num(dx, 0)) } else { format!("{} × {} dpi", fmt_num(dx, 0), fmt_num(dy, 0)) };
        info.image.push(("Auflösung", s));
    }
    let model = p.get("ColorModel").and_then(Val::text);
    let depth = n("Depth").map(|d| d as u32);
    if model.is_some() || depth.is_some() {
        let mut parts = Vec::new();
        if let Some(m) = &model {
            parts.push(match m.as_str() {
                "Gray" => t("Graustufen").to_string(),
                "RGB" => "RGB".into(),
                "CMYK" => "CMYK".into(),
                "Lab" => "Lab".into(),
                other => other.to_string(),
            });
        }
        if let Some(d) = depth {
            parts.push(tf("{} Bit", &[&d]));
        }
        if n("HasAlpha").unwrap_or(0.0) != 0.0 {
            parts.push(t("Transparenz").to_string());
        }
        info.image.push(("Farbe", parts.join(", ")));
    }
    if let Some(prof) = p.get("ProfileName").and_then(Val::text) {
        info.image.push(("Farbprofil", prof));
    }
    if frames > 1 {
        info.image.push(("Einzelbilder", frames.to_string()));
    }

    let exif = |k: &str| p.path(&["{Exif}", k]);
    let tiff = |k: &str| p.path(&["{TIFF}", k]).and_then(Val::text);
    if let Some(d) = exif("DateTimeOriginal").or_else(|| exif("DateTimeDigitized")).and_then(Val::text) {
        info.photo.push(("Aufnahmedatum", fmt_exif_date(&d)));
    }
    let make = tiff("Make");
    let model = tiff("Model");
    let camera = match (make, model) {
        (Some(mk), Some(md)) if md.to_lowercase().starts_with(&mk.to_lowercase()) => Some(md),
        (Some(mk), Some(md)) => Some(format!("{mk} {md}")),
        (a, b) => a.or(b),
    };
    if let Some(c) = camera {
        info.photo.push(("Kamera", c));
    }
    if let Some(l) = exif("LensModel").and_then(Val::text).or_else(|| p.path(&["{ExifAux}", "LensModel"]).and_then(Val::text)) {
        info.photo.push(("Objektiv", l));
    }
    // Exposure in one line, like photo programs: 1/250 s · f/1,8 · ISO 80 · −0,7 EV
    let mut expo = Vec::new();
    if let Some(t) = exif("ExposureTime").and_then(Val::num).filter(|t| *t > 0.0) {
        expo.push(fmt_exposure(t));
    }
    if let Some(f) = exif("FNumber").and_then(Val::num).filter(|f| *f > 0.0) {
        expo.push(format!("f/{}", fmt_num(f, 1)));
    }
    if let Some(iso) = exif("ISOSpeedRatings").and_then(Val::num).filter(|i| *i > 0.0) {
        expo.push(format!("ISO {}", iso as u32));
    }
    if let Some(ev) = exif("ExposureBiasValue").and_then(Val::num).filter(|e| e.abs() > 0.01) {
        expo.push(format!("{}{} EV", if ev > 0.0 { "+" } else { "−" }, fmt_num(ev.abs(), 1)));
    }
    if !expo.is_empty() {
        info.photo.push(("Belichtung", expo.join(" · ")));
    }
    if let Some(fl) = exif("FocalLength").and_then(Val::num).filter(|f| *f > 0.0) {
        let mut s = format!("{} mm", fmt_num(fl, 1));
        if let Some(kb) = exif("FocalLenIn35mmFilm").and_then(Val::num).filter(|k| *k > 0.0 && (*k - fl).abs() > 0.5) {
            s += &tf(" (entspricht {} mm)", &[&(kb as u32)]);
        }
        info.photo.push(("Brennweite", s));
    }
    if let Some(fl) = exif("Flash").and_then(Val::num) {
        let fired = fl as u32 & 1 == 1;
        info.photo.push(("Blitz", if fired { t("ausgelöst") } else { t("nicht ausgelöst") }.to_string()));
    }
    if let Some(s) = tiff("Software") {
        info.photo.push(("Software", s));
    }
    if let Some(a) = tiff("Artist") {
        info.photo.push(("Urheber", a));
    }
    if let Some(c) = tiff("Copyright") {
        info.photo.push(("Copyright", c));
    }
    let gps = |k: &str| p.path(&["{GPS}", k]);
    if let (Some(lat), Some(lon)) = (gps("Latitude").and_then(Val::num), gps("Longitude").and_then(Val::num)) {
        let south = gps("LatitudeRef").and_then(Val::text).is_some_and(|r| r.eq_ignore_ascii_case("S"));
        let west = gps("LongitudeRef").and_then(Val::text).is_some_and(|r| r.eq_ignore_ascii_case("W"));
        let (lat, lon) = (if south { -lat.abs() } else { lat }, if west { -lon.abs() } else { lon });
        if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && (lat, lon) != (0.0, 0.0) {
            info.gps = Some((lat, lon));
            info.photo.push(("Aufnahmeort", fmt_gps(lat, lon)));
            if let Some(alt) = gps("Altitude").and_then(Val::num) {
                let below = gps("AltitudeRef").and_then(Val::num).unwrap_or(0.0) == 1.0;
                info.photo.push(("Höhe", format!("{} m", fmt_num(if below { -alt } else { alt }, 0))));
            }
        }
    }

    // All metadata, flattened: top-level values first, then each group.
    if let Val::Map(m) = p {
        for (k, v) in m {
            if let Some(s) = v.text().filter(|_| !matches!(v, Val::Map(_))) {
                info.all.push((k.clone(), s));
            }
        }
        for (group, v) in m {
            if let Val::Map(g) = v {
                let name = group.trim_start_matches('{').trim_end_matches('}');
                for (k, v) in g {
                    if let Some(s) = v.text() {
                        info.all.push((format!("{name} › {k}"), s));
                    }
                }
            }
        }
    }
    for (_, s) in &mut info.all {
        if s.chars().count() > 200 {
            *s = s.chars().take(200).collect::<String>() + "…";
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, Val)]) -> Val {
        Val::Map(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }

    /// Two pictures of 2 × 2 dots, the second one changes a single dot.
    fn moving_gif() -> Vec<u8> {
        let mut gif = b"GIF89a\x02\0\x02\0\x91\0\0".to_vec();
        gif.extend([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        gif.extend(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
        // Codes of three bits, the dictionary emptied (4) after every two dots, 5 at the end.
        let mut picture = |hundredths: u8, [x, y, w, h]: [u8; 4], codes: &[u32]| {
            gif.extend([0x21, 0xF9, 4, 4, hundredths, 0, 0, 0, 0x2C, x, 0, y, 0, w, 0, h, 0, 0, 2]);
            let bits = codes.iter().rev().fold(0u32, |n, c| n << 3 | c);
            let bytes = &bits.to_le_bytes()[..(codes.len() * 3).div_ceil(8)];
            gif.push(bytes.len() as u8);
            gif.extend(bytes);
            gif.push(0);
        };
        picture(20, [0, 0, 2, 2], &[4, 0, 1, 4, 2, 3, 5]);
        picture(0, [1, 1, 1, 1], &[4, 0, 5]);
        gif.push(0x3B);
        gif
    }

    /// Every picture complete, in the file's time, and again from the start; a still one does not play.
    #[test]
    fn plays_a_gif() {
        let path = std::env::temp_dir().join(format!("challenger-moves-{}.gif", std::process::id()));
        std::fs::write(&path, moving_gif()).unwrap();
        assert!(load(&path, 100).unwrap().0.moves && !thumbnail(&path, 100).unwrap().moves);
        let mut seen = vec![];
        play(&path, 100, |pv, secs| {
            assert_eq!((pv.w, pv.h, pv.alpha), (2, 2, false));
            // Red, green, blue or white, whatever the colour profile makes of them.
            let dots: String = pv.rgba.chunks_exact(4).map(|p| match (p[0] > 128, p[1] > 128, p[2] > 128) {
                (true, true, true) => 'w',
                (true, ..) => 'r',
                (_, true, _) => 'g',
                _ => 'b',
            }).collect();
            seen.push((dots, (secs * 100.0).round() as i32));
            seen.len() < 5
        });
        let (first, second) = (("rgbw".to_string(), 20), ("rgbr".to_string(), 10));
        assert_eq!(seen, [first.clone(), second.clone(), first.clone(), second, first]);

        let logo = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/logo.png");
        assert!(!load(Path::new(logo), 100).unwrap().0.moves);
        play(Path::new(logo), 100, |_, _| panic!("plays"));
        std::fs::write(&path, &moving_gif()[..40]).unwrap();
        play(&path, 100, |_, _| false);
        std::fs::remove_file(&path).unwrap();
    }

    /// `CHALLENGER_TEST_GIF=<file> cargo test --release -- --ignored gif_speed --nocapture`
    #[test]
    #[ignore]
    fn gif_speed() {
        let Ok(path) = std::env::var("CHALLENGER_TEST_GIF") else { return };
        let (start, mut n, mut secs, mut slowest, mut last) = (std::time::Instant::now(), 0, 0.0, 0.0f64, std::time::Instant::now());
        play(Path::new(&path), 1200, |_, s| {
            (n, secs, slowest) = (n + 1, secs + s, slowest.max(last.elapsed().as_secs_f64()));
            last = std::time::Instant::now();
            start.elapsed().as_secs_f64() < 5.0
        });
        println!("{n} pictures for {secs:.1} s took {:.1} s, the slowest {:.0} ms", start.elapsed().as_secs_f64(), slowest * 1000.0);
    }

    #[test]
    fn describes_photo() {
        crate::i18n::set(crate::i18n::LangSetting::German);
        let p = map(&[
            ("PixelWidth", Val::Num(4032.0)),
            ("PixelHeight", Val::Num(3024.0)),
            ("Orientation", Val::Num(6.0)),
            ("DPIWidth", Val::Num(72.0)),
            ("DPIHeight", Val::Num(72.0)),
            ("ColorModel", Val::Str("RGB".into())),
            ("Depth", Val::Num(8.0)),
            ("ProfileName", Val::Str("Display P3".into())),
            (
                "{Exif}",
                map(&[
                    ("DateTimeOriginal", Val::Str("2026:11:08 14:29:01".into())),
                    ("ExposureTime", Val::Num(1.0 / 120.0)),
                    ("FNumber", Val::Num(1.78)),
                    ("ISOSpeedRatings", Val::List(vec![Val::Num(100.0)])),
                    ("FocalLength", Val::Num(6.86)),
                    ("FocalLenIn35mmFilm", Val::Num(24.0)),
                    ("Flash", Val::Num(16.0)),
                    ("ExposureBiasValue", Val::Num(0.0)),
                    ("LensModel", Val::Str("iPhone 15 Pro back camera 6.86mm f/1.78".into())),
                ]),
            ),
            ("{TIFF}", map(&[("Make", Val::Str("Apple".into())), ("Model", Val::Str("iPhone 15 Pro".into()))])),
            (
                "{GPS}",
                map(&[
                    ("Latitude", Val::Num(47.3769)),
                    ("LatitudeRef", Val::Str("N".into())),
                    ("Longitude", Val::Num(8.5417)),
                    ("LongitudeRef", Val::Str("W".into())),
                    ("Altitude", Val::Num(408.2)),
                ]),
            ),
        ]);
        let i = describe(&p, 1);
        let get = |rows: &[(&str, String)], k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.clone());
        assert_eq!((i.width, i.height), (3024, 4032), "orientation 6 swaps width and height");
        assert_eq!(get(&i.image, "Abmessungen").unwrap(), "3024 × 4032 (12,2 MP)");
        assert_eq!(get(&i.image, "Auflösung").unwrap(), "72 dpi");
        assert_eq!(get(&i.image, "Farbe").unwrap(), "RGB, 8 Bit");
        assert_eq!(get(&i.image, "Farbprofil").unwrap(), "Display P3");
        assert_eq!(get(&i.photo, "Aufnahmedatum").unwrap(), "08.11.2026 14:29");
        assert_eq!(get(&i.photo, "Kamera").unwrap(), "Apple iPhone 15 Pro");
        assert_eq!(get(&i.photo, "Belichtung").unwrap(), "1/120 s · f/1,8 · ISO 100");
        assert_eq!(get(&i.photo, "Brennweite").unwrap(), "6,9 mm (entspricht 24 mm)");
        assert_eq!(get(&i.photo, "Blitz").unwrap(), "nicht ausgelöst");
        assert_eq!(get(&i.photo, "Aufnahmeort").unwrap(), "47,3769° N, 8,5417° W");
        assert_eq!(i.gps, Some((47.3769, -8.5417)));
        assert_eq!(get(&i.photo, "Höhe").unwrap(), "408 m");
        assert!(i.all.iter().any(|(k, v)| k == "Exif › FNumber" && v == "1,78"));
        assert!(i.all.iter().any(|(k, _)| k == "PixelWidth"));
    }

    #[test]
    fn exposure_and_numbers() {
        crate::i18n::set(crate::i18n::LangSetting::German);
        assert_eq!(fmt_exposure(0.004), "1/250 s");
        assert_eq!(fmt_exposure(2.0), "2 s");
        assert_eq!(fmt_exposure(0.5), "0,5 s");
        assert_eq!(fmt_num(-0.0001, 1), "0");
    }

    /// Real decode of a PNG written here: size, orientation of the rows, alpha,
    /// and a read of the actual ImageIO property names.
    #[test]
    fn loads_png_preview_and_details() {
        let dir = std::env::temp_dir().join(format!("challenger-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.png");
        // 400×200: top half red, bottom half half-transparent blue.
        let img = image::RgbaImage::from_fn(400, 200, |_, y| if y < 100 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 128]) });
        img.save(&path).unwrap();
        let (pv, info) = load(&path, 100).expect("ImageIO reads PNG");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!((pv.w, pv.h), (100, 50), "scaled to the long side");
        assert_eq!(pv.rgba.len(), 100 * 50 * 4);
        assert!(pv.alpha);
        let top = &pv.rgba[(5 * 100 + 50) * 4..][..4];
        let bottom = &pv.rgba[(45 * 100 + 50) * 4..][..4];
        assert!(top[0] > 200 && top[2] < 40 && top[3] == 255, "first row is the top: {top:?}");
        assert!(bottom[2] > 90 && bottom[0] < 30 && (100..160).contains(&bottom[3]), "premultiplied blue: {bottom:?}");
        assert_eq!((info.width, info.height), (400, 200));
        assert!(info.image.iter().any(|r| r.0 == "Abmessungen"));
        assert!(info.all.iter().any(|(k, _)| k.starts_with("PNG ›")), "{:?}", info.all);
    }

    #[test]
    fn thumbnail_only() {
        let dir = std::env::temp_dir().join(format!("challenger-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.png");
        image::RgbaImage::from_pixel(300, 150, image::Rgba([10, 200, 30, 255])).save(&path).unwrap();
        let pv = thumbnail(&path, 64).expect("thumbnail");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!((pv.w, pv.h), (64, 32));
        assert!(!pv.alpha);
    }

    #[test]
    fn not_a_picture() {
        assert!(load(Path::new("/etc/hosts"), 100).is_none());
        assert!(load(Path::new("/::remote/1/x.jpg"), 100).is_none());
        assert!(thumbnail(Path::new("/etc/hosts"), 100).is_none());
    }
}
