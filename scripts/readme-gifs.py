#!/usr/bin/env python3
"""Films Challenger's effects for the README: docs/effect-*.gif.

Challenger itself plays the scripts below (src/app/film.rs) in a made-up home folder on a small
disk image of its own, so nothing of the Mac it runs on is in the pictures.

Usage: scripts/readme-gifs.py <work folder> [name …]     (needs ffmpeg, Pillow, numpy)
       scripts/readme-gifs.py <work folder> --still      (one picture of the window, for coordinates)
"""
import os, shutil, subprocess, sys, time
import numpy as np
from PIL import Image, ImageFilter

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
APP = os.environ.get("CHALLENGER_APP") or os.path.join(REPO, "target/release/Challenger")
VOLUME = "/Volumes/Challenger Demo"
HOME = VOLUME + "/Alex"
TRIP = HOME + "/Pictures/Norway"
RETRO = HOME + "/Documents/Retro"
IMAGES = HOME + "/Documents/Disk images"
SIZE = (1000, 680)

# ------------------------------------------------------------------ the folder


def ridge(width, seed, rough):
    rng, x = np.random.default_rng(seed), np.linspace(0, 1, width)
    return sum(np.sin(x * f * 6.28 + rng.uniform(0, 6.28)) * rng.uniform(0.5, 1) / f ** rough for f in (1, 2, 3, 5, 9, 17, 31, 60))


def landscape(path, seed, sky, sun, hills, water):
    """Sky, sun, rows of mountains, a lake that mirrors them."""
    w, h = 1200, 800
    y, x = np.mgrid[0:h, 0:w].astype(float)
    line = int(h * 0.66)
    top, low = np.array(sky[0], float), np.array(sky[1], float)
    img = top + (low - top) * np.clip(y / line, 0, 1)[..., None] ** 1.3
    sx, sy = w * sun[0], h * sun[1]
    d = np.hypot(x - sx, y - sy)
    img += (np.array(sun[2], float) - img) * (np.clip(1 - d / 420, 0, 1) ** 2.4 * 0.8)[..., None]
    img[d < 34] = np.clip(np.array(sun[2], float) + 25, 0, 255)
    for i in range(4):
        k = i / 3
        edge = h * (0.40 + 0.085 * i) + ridge(w, seed * 10 + i, 0.9) * h * (0.055 - 0.008 * i)
        color = np.array(hills[0], float) * (1 - k) + np.array(hills[1], float) * k
        img[y > edge[None, :]] = color
    depth = h - line
    mirror = img[line - depth:line][::-1].copy()
    shift = (np.sin(np.arange(depth) * 0.55) * np.linspace(0, 9, depth)).astype(int)
    for r in range(depth):
        mirror[r] = np.roll(mirror[r], shift[r], axis=0)
    img[line:] = mirror * 0.62 + np.array(water, float) * 0.38
    Image.fromarray(np.clip(img, 0, 255).astype("uint8")).filter(ImageFilter.GaussianBlur(0.7)).save(path, quality=90)


LOOKS = [
    (((38, 46, 102), (250, 150, 96)), (0.68, 0.40, (255, 214, 150)), ((150, 96, 120), (30, 24, 48)), (60, 50, 90)),
    (((70, 140, 210), (206, 230, 244)), (0.25, 0.18, (255, 250, 225)), ((130, 164, 190), (28, 62, 58)), (40, 96, 130)),
    (((12, 18, 48), (34, 96, 104)), (0.5, 0.20, (150, 255, 205)), ((30, 60, 84), (6, 12, 26)), (14, 40, 60)),
    (((232, 130, 140), (255, 214, 170)), (0.35, 0.36, (255, 240, 205)), ((200, 130, 150), (86, 44, 84)), (170, 100, 130)),
    (((120, 150, 170), (222, 226, 226)), (0.75, 0.22, (255, 255, 250)), ((160, 176, 184), (52, 70, 76)), (110, 130, 140)),
    (((24, 90, 160), (120, 200, 220)), (0.55, 0.14, (255, 255, 235)), ((84, 140, 120), (16, 62, 44)), (20, 120, 130)),
    (((90, 40, 92), (250, 120, 70)), (0.45, 0.45, (255, 226, 140)), ((140, 60, 84), (30, 14, 36)), (110, 50, 70)),
    (((150, 190, 226), (250, 236, 214)), (0.18, 0.30, (255, 244, 214)), ((180, 190, 206), (76, 90, 122)), (130, 160, 190)),
]
PHOTOS = ["Aurora", "Bergen harbour", "Cabin", "Geiranger", "Lofoten", "Morning fog", "Red houses", "Snowy pass"]
OTHERS = {"Boat tickets.pdf": 310, "Packing list.txt": 4, "Playlist.mp3": 5200, "Route.numbers": 780, "Hike.mov": 1_900_000}
# Too long for its column: the end fades, the extension stays.
LONG = "Bergen to Geiranger by boat, the whole coast in one very long panorama.jpg"


def mount(work):
    unmount()
    image = f"{work}/demo.sparseimage"
    if os.path.exists(image):
        os.remove(image)
    run("hdiutil", "create", "-size", "300m", "-fs", "APFS", "-type", "SPARSE", "-volname", os.path.basename(VOLUME), image)
    run("hdiutil", "attach", "-nobrowse", image)


def make_home():
    shutil.rmtree(HOME, ignore_errors=True)
    for d in ("Desktop", "Documents", "Downloads", "Music", "Movies", "Pictures/Norway/Best shots", "Pictures/Norway/Maps"):
        os.makedirs(f"{HOME}/{d}")
    order = [2, 1, 5, 3, 0, 4, 6, 7]
    for i, name in enumerate(PHOTOS):
        landscape(f"{TRIP}/{name}.jpg", i + 3, *LOOKS[order[i]])
    landscape(f"{TRIP}/{LONG}", 40, *LOOKS[3])
    for name, kb in OTHERS.items():
        with open(f"{TRIP}/{name}", "wb") as f:
            f.write(b"Warm socks, rain jacket, camera\n" * 120)
            f.truncate(kb * 1024)  # (takes no room)
    # For the terminal: a list without the names of the Mac's user and group.
    with open(f"{HOME}/.zshrc", "w") as f:
        f.write("export LANG=en_US.UTF-8\nalias ll='ls -goh'\nHISTFILE=/dev/null\nunsetopt beep\n")
    for i, name in enumerate(sorted(os.listdir(TRIP))):
        t = time.mktime((2026, 8, 3 + i, 9 + i % 9, (i * 17) % 60, 0, 0, 0, -1))
        os.utime(f"{TRIP}/{name}", (t, t))


def make_disks(folder):
    """An Amiga and a C64 floppy image, or the NTFS disk of a PC; written by Challenger's own tests."""
    os.makedirs(folder)
    names = ["film_disk_ntfs"] if folder == IMAGES else ["film_disk_amiga", "film_disk_c64"]
    subprocess.run(["cargo", "test", "--quiet", "--offline", "--bins", "--", "--ignored", *names], cwd=REPO, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env={**os.environ, "CHALLENGER_MAKE_IMAGES": folder, "CHALLENGER_FILM_PHOTOS": TRIP})
    if folder == IMAGES:  # (Only seen, never opened.)
        for name, mb in {"Camera card.vhd": 62, "NAS backup.qcow2": 840}.items():
            with open(f"{folder}/{name}", "wb") as f:
                f.truncate(mb << 20)


def unmount():
    # macOS looks through new files for a moment.
    for _ in range(20):
        if not os.path.ismount(VOLUME) or subprocess.run(["hdiutil", "detach", VOLUME], capture_output=True).returncode == 0:
            return
        time.sleep(1)
    sys.exit(f"{VOLUME} is busy")


def run(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL if args[0] == "hdiutil" else None)


# ------------------------------------------------------------------ the films

SETTINGS = {"columns": "name:330:1,status:70:0,date:140:1,type:150:1,size:90:1,created:160:0", "sort": "name:1", "view": "details",
            "extensions": "1", "striped": "1", "fda_asked": "1", "nav": "1", "nav_width": "200", "pane": "none", "ribbon_tab": "view",
            "ribbon_open": "1", "dark": "1", "lang": "en", "window": f"{SIZE[0]}x{SIZE[1]}"}

# Points in the window; `--still` gives a picture to read them from (it has two pixels a point).
DETAILS, LARGE, TILES, MEDIUM = "436,106", "279,52", "596,52", "279,106"



def old_disk(row):
    """Opens the image in this row: the pointer turns into the old computer's, and back where the files end (slower there)."""
    return {"folder": RETRO, "crop": "800:560:0:300", "settings": {"columns": "name:190:1,type:130:1,size:80:1,status:60:0,date:130:0,created:160:0"},
            "script": f"""
        move 355,360 0
        wait 2
        roll
        wait 0.5
        move 345,{row} 0.5
        wait 0.2
        double
        slow 4
        wait 0.4
        slow 1
        wait 0.8
        move 355,330 0.5
        wait 0.4
        move 225,325 0.5
        slow 4
        move 150,322 0.4
        wait 0.1
        slow 1
        wait 0.6
        move 185,322 0.2
        slow 4
        move 260,308 0.4
        slow 1
        move 350,295 0.3
        click
        wait 1.0
        move 20,170 0.7
        wait 0.1
        click
        wait 0.6
        move 355,360 0.6
    """}


FILMS = {
    # Pointers of old computers over the files of their disks. (Close-ups, dot by dot.)
    "amiga": old_disk(269),
    "c64": old_disk(243),
    # A high score on a C64 disk, changed in the hex editor. (Its folder has the disk only.)
    "hex": {"every": 2, "folder": RETRO, "settings": {"columns": "name:330:1,status:70:0,date:140:0,type:150:1,size:90:1,created:160:0"}, "script": """
        move 600,520 0
        wait 2
        move 300,243 0
        double
        wait 3
        roll
        move 300,269 0.5
        right
        wait 0.6
        move 364,315 0.35
        wait 0.2
        click
        wait 0.9
        move 773,352 0.7
        click
        wait 0.4
        type 999999
        wait 0.7
        move 786,583 0.6
        wait 0.2
        click
        wait 1.3
        move 562,458 0.6
        wait 0.2
        click
        wait 2.0
    """},
    # The NTFS disk of an old PC opens like a drive; a photo is taken out of it.
    "image": {"every": 2, "folder": IMAGES, "script": """
        move 600,520 0
        wait 2
        roll
        wait 0.3
        move 300,293 0.6
        wait 0.2
        double
        wait 1.6
        move 300,241 0.5
        double
        wait 1.2
        move 300,345 0.5
        right
        wait 0.6
        move 385,391 0.35
        wait 0.2
        click
        wait 1.0
        move 96,270 0.6
        click
        wait 1.0
        move 279,52 0.6
        click
        wait 2.2
    """},
    # Every file flies to its place in the new view. The thumbnails are loaded before it starts.
    "views": {"every": 2, "script": f"""
        move {LARGE} 0
        click
        wait 3
        move {DETAILS} 0.1
        click
        wait 1.5
        roll
        wait 0.6
        move {LARGE} 0.45
        click
        wait 1.3
        move {TILES} 0.45
        click
        wait 1.3
        move {MEDIUM} 0.45
        click
        wait 1.3
        move {DETAILS} 0.45
        click
        wait 1.2
    """},
    # The terminal: typing, a long line, going to the open folder. (Its shell starts before it rolls.)
    "terminal": {"every": 2, "crop": "iw:ih*0.86:0:0", "settings": {"terminal_width": "460"}, "script": """
        move 150,104 0
        wait 2
        click
        wait 6
        click
        wait 2
        move 320,560 0
        wait 1
        roll
        wait 0.4
        move 150,104 0.6
        click
        wait 1.0
        type ll
        wait 0.15
        key Enter
        wait 1.0
        move 800,420 0.6
        wheel -260,0
        wait 1.0
        wheel 260,0
        wait 0.8
        move 300,243 0.6
        double
        wait 1.1
        move 925,210 0.7
        wait 0.2
        click
        wait 0.7
        type echo "Hello Norway"
        wait 0.15
        key Enter
        wait 1.6
    """},
    # A rubber band ties the files to their place, the card springs after the pointer.
    "drag": {"script": f"""
        move 300,423 0
        wait 2
        roll
        wait 0.3
        click
        wait 0.15
        move 300,475 0.25
        click command
        move 300,501 0.2
        click command
        wait 0.25
        grab {TRIP}/Morning fog.jpg|{TRIP}/Lofoten.jpg|{TRIP}/Geiranger.jpg
        move 420,360 0.5
        move 330,272 0.5
        wait 0.35
        move 330,243 0.3
        wait 0.5
        drop
        wait 1.1
        move 300,423 0.5
        click
        wait 0.25
        grab {TRIP}/Hike.mov
        move 190,400 0.45
        move 110,384 0.3
        wait 0.45
        move 110,410 0.3
        wait 0.5
        drop
        wait 1.4
    """},
    # Rubber band and magnet in slow motion with large icons, 50 pictures a second: into a folder (zeros and ones rise), then snapping back.
    "rubber": {"width": 860, "settings": {"view": "icons:128", "ribbon_open": "0"}, "script": f"""
        move 900,560 0
        wait 3
        roll
        wait 0.3
        move 812,340 0.5
        click
        wait 0.1
        move 660,530 0.35
        click command
        wait 0.1
        move 640,340 0.35
        click command
        wait 0.2
        slow 4
        grab {TRIP}/Cabin.jpg|{TRIP}/Geiranger.jpg|{TRIP}/Morning fog.jpg
        move 830,480 0.4
        move 474,170 0.45
        wait 0.35
        drop
        wait 1.2
        slow 1
        wait 0.6
        move 296,520 0.5
        click
        wait 0.2
        slow 4
        grab {TRIP}/Packing list.txt
        move 760,420 0.5
        wait 0.35
        drop
        wait 0.5
        slow 1
        wait 1.2
    """},
    # The progress window flows out of the click that started the job, and folds.
    "progress": {"script": """
        move 101,15 0
        wait 2
        click
        wait 1
        move 320,490 0
        wait 1
        roll
        wait 0.4
        move 300,449 0.25
        click
        wait 0.2
        move 389,62 0.6
        click
        wait 0.35
        move 435,243 0.4
        click
        jobs 1
        wait 3.2
        jobs 3
        wait 1.6
        move 834,254 0.5
        click
        wait 1.4
        click
        wait 1.0
        jobs 0
        wait 0.7
        move 320,490 0.4
    """},
}


def challenger(work, name, script, settings, folder=TRIP, still=False):
    cfg, out = f"{work}/cfg", f"{work}/frames/{name}"
    for d in (cfg, out):
        shutil.rmtree(d, ignore_errors=True)
        os.makedirs(d)
    with open(f"{cfg}/einstellungen.txt", "w") as f:
        f.writelines(f"{k}={v}\n" for k, v in {**SETTINGS, **settings}.items())
    env = {k: v for k, v in os.environ.items() if not k.startswith("CHALLENGER_")}
    env.update(HOME=HOME, CHALLENGER_CONFIG_DIR=cfg, CHALLENGER_LAUNCH_AGENTS_DIR=f"{work}/agents", CHALLENGER_BACKUP_DIR=f"{work}/backups",
               CHALLENGER_DESKTOP_DIR=f"{work}/desktop", CHALLENGER_SHOT_SIZE="%dx%d" % SIZE)
    if not still:
        with open(f"{work}/{name}.film", "w") as f:
            f.write(script)
        env["CHALLENGER_FILM"] = f"{work}/{name}.film"
    subprocess.run([APP, folder, "--screenshot", f"{out}/x.png"], env=env, check=True)
    return out


def gif(frames, out, crop=None, every=1, width=800):
    """Equal pictures become one that stays longer; 50 pictures a second while something moves, or every
    second one of them (smaller)."""
    names, secs = sorted(n for n in os.listdir(frames) if n.endswith(".png"))[::every], 0.02 * every
    shown, last = [], None
    for n in names:
        data = np.asarray(Image.open(f"{frames}/{n}"))
        if last is not None and np.array_equal(data, last):
            shown[-1][1] += secs
        else:
            shown.append([n, secs])
            last = data
    with open(f"{frames}/list.txt", "w") as f:
        f.writelines(f"file '{n}'\noption framerate 100\nduration {s:.2f}\n" for n, s in shown)
        f.write(f"file '{shown[-1][0]}'\noption framerate 100\n")
    cut = f"crop={crop}," if crop else ""
    look = (f"{cut}scale={width}:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=255:stats_mode=full[p];"
            "[b][p]paletteuse=dither=none:diff_mode=rectangle")
    run("ffmpeg", "-y", "-v", "error", "-f", "concat", "-safe", "0", "-i", f"{frames}/list.txt", "-filter_complex", look, "-fps_mode", "vfr", "-loop", "0", out)
    print(f"{out}: {os.path.getsize(out) / 1e6:.1f} MB, {len(shown)} of {len(names)} pictures, {sum(s for _, s in shown):.1f} s")


def main():
    work, names = os.path.abspath(sys.argv[1]), sys.argv[2:]
    os.makedirs(work, exist_ok=True)
    mount(work)
    try:
        if names == ["--still"]:
            make_home()
            print(challenger(work, "still", "", {}, still=True) + "/x.png")
            return
        for name, film in FILMS.items():
            if not names or name in names:
                make_home()
                if film.get("folder") in (RETRO, IMAGES):
                    make_disks(film["folder"])
                frames = challenger(work, name, film["script"], film.get("settings", {}), film.get("folder", TRIP))
                gif(frames, f"{REPO}/docs/effect-{name}.gif", film.get("crop"), film.get("every", 1), film.get("width", 800))
    finally:
        unmount()


if __name__ == "__main__":
    main()
