#!/usr/bin/env python3
"""Collects the licenses of everything built into Challenger.

Writes assets/licenses/third-party.txt (shown in the About window, "Lizenzen der
eingebauten Bibliotheken"). Run it after changing Cargo.lock; `cargo test` fails while
the versions in the file are not the ones in Cargo.lock.

    python3 scripts/licenses.py

Reads only what cargo has already downloaded (no network). Listed are the crates linked
into the program (no build tools, no proc macros), the C / C++ code compiled in with
them, egui's fonts and Rust's standard library. zlib and bzip2 are macOS's own.
"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "licenses", "third-party.txt")
TARGET = "aarch64-apple-darwin"
FILES = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)

# Code and fonts inside crates with a license of their own:
# crate -> [(name, license, link, files, which version: regex in a file, or None)].
VENDORED = {
    "openssl-src": [("OpenSSL", "Apache-2.0", "https://www.openssl.org", ["openssl/LICENSE.txt"])],
    "libssh2-sys": [("libssh2", "BSD-3-Clause", "https://libssh2.org", ["libssh2/COPYING"])],
    "zstd-sys": [("Zstandard", "BSD-3-Clause", "https://github.com/facebook/zstd", ["zstd/LICENSE"])],
    "unrar_sys": [("UnRAR", "UnRAR license", "https://www.rarlab.com", ["vendor/unrar/license.txt"])],
    "epaint_default_fonts": [
        ("Ubuntu (font)", "UFL-1.0", "https://design.ubuntu.com/font", ["fonts/UFL.txt"]),
        ("Hack (font)", "MIT AND Bitstream-Vera", "https://sourcefoundry.org/hack", ["fonts/Hack-Regular.txt"]),
        ("Noto Emoji (font)", "OFL-1.1", "https://fonts.google.com/noto", ["fonts/OFL.txt"]),
        ("emoji-icon-font", "MIT", "https://github.com/jslegers/emoji-icon-font", ["fonts/emoji-icon-font-mit-license.txt"]),
    ],
}

MIT = """MIT License

Copyright (c) {owner}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*cmd):
    return subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read().replace("\r\n", "\n").replace("\f", "\n")
    return "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")


def linked(meta):
    """Packages whose code ends up in the program."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, todo = set(), [root]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for dep in nodes[i]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            macro = any("proc-macro" in t["kind"] for t in packages[dep["pkg"]]["targets"])
            if normal and not macro:
                todo.append(dep["pkg"])
    seen.discard(root)
    return [packages[i] for i in seen]


def authors(package, packages):
    """The names for a missing MIT copyright line: the package's, else its repository's."""
    names = package["authors"]
    if not names:
        names = [a for p in packages if p["repository"] == package["repository"] for a in p["authors"]]
    names = list(dict.fromkeys(re.sub(r"\s*<.*?>", "", a) for a in names))
    return ", ".join(sorted(names)) or "the {} authors".format(package["name"])


def texts_of(package, packages, apache):
    """The license texts for one crate. Of "A OR B" one is enough: MIT if there is a file for it."""
    folder = os.path.dirname(package["manifest_path"])
    files = sorted(f for f in os.listdir(folder) if FILES.match(f) and os.path.isfile(os.path.join(folder, f)))
    either = " AND " not in (package["license"] or "")
    mit = [f for f in files if re.search(r"mit", f, re.I)]
    if either and mit:
        files = mit
    if files:
        return [read(os.path.join(folder, f)) for f in files]
    if "Apache-2.0" in package["license"]:
        return [apache]
    if package["license"] == "MIT":
        return [MIT.format(owner=authors(package, packages))]
    sys.exit("No license text for {} {} ({})".format(package["name"], package["version"], package["license"]))


def main():
    meta = json.loads(run("cargo", "metadata", "--offline", "--format-version", "1", "--filter-platform", TARGET))
    everything = meta["packages"]
    folders = {p["name"]: os.path.dirname(p["manifest_path"]) for p in everything}
    apache = read(os.path.join(folders["openssl-src"], "openssl", "LICENSE.txt"))

    # (name, version, license, link, [text])
    rows = []
    for p in linked(meta):
        # "git+https://github.com/x/y?tag=v1#commit": not on crates.io.
        source = p["source"] or ""
        git = re.match(r"git\+(https://[^?#]+)", source)
        link = p["repository"] or p["homepage"] or (git[1] if git else "https://crates.io/crates/" + p["name"])
        rows.append((p["name"], p["version"], p["license"], link, texts_of(p, everything, apache)))
    for crate, parts in VENDORED.items():
        for name, license, link, files in parts:
            rows.append((name, "", license, link, [read(os.path.join(folders[crate], f)) for f in files]))
    docs = os.path.join(run("rustc", "--print", "sysroot").strip(), "share", "doc", "rust", "licenses")
    rows.append(("Rust standard library", "", "MIT OR Apache-2.0", "https://www.rust-lang.org", [read(os.path.join(docs, "Apache-2.0.txt"))]))
    rows.sort(key=lambda r: (r[0].lower(), r[1]))

    numbers, texts, lines = {}, [], []
    for name, version, license, link, own in rows:
        ids = []
        for text in own:
            key = " ".join(text.split())
            if key not in numbers:
                texts.append(text)
                numbers[key] = len(texts)
            if numbers[key] not in ids:
                ids.append(numbers[key])
        lines.append("\t".join([name, version, license, link, ",".join(map(str, ids))]))

    with open(OUT, "w", encoding="utf-8") as f:
        f.write("Software built into Challenger. Written by scripts/licenses.py, do not edit.\n")
        f.write("name, version, license, link, numbers of the texts below\n\n")
        f.write("\n".join(lines) + "\n")
        for n, text in enumerate(texts, 1):
            f.write("\f{}\n{}\n".format(n, text))
    print("{}: {} entries, {} texts, {} KB".format(os.path.relpath(OUT, ROOT), len(rows), len(texts), os.path.getsize(OUT) // 1024))


if __name__ == "__main__":
    main()
