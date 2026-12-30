#!/usr/bin/env python3
"""Pack the licences of Pogue and of everything in its x86-64 program into licenses/texts.zst, which `pogue licenses` shows.
usage: scripts/crate-licenses.py [--check]
--check changes nothing: it fails when that file isn't what this would write now.
In it are the crates that are linked, the C code and the fonts in them, what a few are generated from, the fonts and the AppImage
runtime in this repository, Rust's standard library and what Zig links (from the build image, scripts/build.sh). A crate's texts are
the ones in it, and those in licenses/ from its own repository. One without any that may be used under the Apache License gets the text
of that; any other without one is an error, and so is a licence that isn't in FITS.
It needs cargo, docker and zstd."""
import argparse, hashlib, html.parser, json, re, subprocess, sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "licenses/texts.zst"
TARGET = "x86_64-unknown-linux-gnu"
IMAGE = "pogue-build"
# what can be a part of a program under the GPL 3
FITS = {"0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "CDLA-Permissive-2.0", "GPL-3.0-or-later",
        "ISC", "LGPL-3.0-or-later", "MIT", "MIT-0", "OFL-1.1", "Unicode-3.0", "Unlicense", "Zlib"}
APACHE = REPO / "vendor/winit/LICENSE"
# crates whose build scripts write code from what is in these
MADE_FROM = {"glutin_egl_sys": ["gl_generator", "khronos_api"], "glutin_glx_sys": ["gl_generator", "khronos_api"]}
# a text by another name
MORE = {"epaint_default_fonts": ["fonts/Hack-Regular.txt"]}
# the comment that this file begins with
COMMENT = {"qrcodegen": "src/lib.rs"}
# (zstd is under the BSD licence beside it or this one)
LEAVE = {"zstd-sys": ["zstd/COPYING"], "epaint_default_fonts": ["fonts/UFL.txt"]}
# the licence of what is linked of a crate, where that isn't all of it: vendor/epaint has no Ubuntu Light
LINKED = {"epaint_default_fonts": ("(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0", "(MIT OR Apache-2.0) AND OFL-1.1")}
# what a crate leaves out, from its repository at the commit that this version of it was made from
ACCESSKIT = ("licenses/accesskit-chromium.txt", "https://github.com/AccessKit/accesskit/blob/405d578cdfd8496ee79020d24cfaac8c29a8a48f/LICENSE.chromium")
LEFT_OUT = {"accesskit": ("0.17.1", *ACCESSKIT), "accesskit_atspi_common": ("0.10.1", *ACCESSKIT), "accesskit_consumer": ("0.26.0", *ACCESSKIT),
            "chd": ("0.3.5", "licenses/chd.txt", "https://github.com/SnowflakePowered/chd-rs/blob/29ad1057a958d3553b4f1afb619dc557bdaf12b1/LICENSE.md"),
            "zbus_xml": ("4.0.0", "licenses/zbus_xml.txt", "https://github.com/dbus2/zbus/blob/25876f399b068749c337374505c35e92dc9e5872/LICENSE-MIT")}
OURS = [("Onest, the font in fonts/", "fonts/OFL.txt"), ("Noto, the fonts in fonts/noto/", "fonts/noto/OFL.txt"),
        ("the AppImage runtime, which AppImages made by Pogue begin with", "src/export/appimage/LICENSE.type2-runtime")]
NAME = re.compile(r"(.*[-._])?(LICEN[CS]ES?|COPYING|COPYRIGHT|NOTICE|UNLICENSE|PATENTS|OFL|UFL)([-._].*)?", re.I)

class Wrong(Exception): pass

def run(*command, **more):
    r = subprocess.run([str(c) for c in command], cwd=REPO, stdout=subprocess.PIPE, **more)
    if r.returncode: raise Wrong(f"{command[0]} {command[1]} failed with {r.returncode}")
    return r.stdout

def lock_sum():
    """Of Cargo.lock without Pogue's own version. (src/licenses.rs does the same.)"""
    text = (REPO / "Cargo.lock").read_text()
    return hashlib.sha256(re.sub(r'(name = "pogue"\n)version = "[^"]*"\n', r"\1", text).encode()).hexdigest()

def fits(licence):
    """Whether all of it that has to be kept to can be."""
    atoms = r"[A-Za-z0-9.-]+(?: WITH [A-Za-z0-9.-]+)?"
    said = re.sub(atoms, lambda m: {"AND": "and", "OR": "or"}.get(m[0], str(m[0] in FITS)), licence.replace("/", " OR "))
    return bool(re.fullmatch(r"(True|False|and|or|[() ])+", said)) and eval(said)

def texts_of(name, folder):
    """Every licence in a crate, and in the code from elsewhere that is in it."""
    found = []
    for f in sorted(folder.rglob("*")):
        inside = f.relative_to(folder)
        named = NAME.fullmatch(f.name) and f.suffix not in (".rs", ".c", ".h", ".S") or str(inside) in MORE.get(name, [])
        if named and f.is_file() and not {"tests", "benches", "examples"} & set(inside.parts[:-1]) and str(inside) not in LEAVE.get(name, []):
            found.append(f.read_text(errors="replace"))
    if name in COMMENT:
        found.append(re.match(r"\s*/\*(.*?)\*/", (folder / COMMENT[name]).read_text(), re.S)[1].replace("\n * ", "\n"))
    # (a file that only names the licences isn't a text of one)
    return found if any(len(t) > 300 for t in found) else []

class Plain(html.parser.HTMLParser):
    """The text of a page."""
    def __init__(self):
        super().__init__()
        self.text, self.hidden = [], 0
    def handle_starttag(self, tag, _):
        if tag in ("style", "script", "title"): self.hidden += 1
        elif tag in ("p", "li", "pre", "h1", "h2", "h3", "h4", "br", "summary", "details", "div"): self.text.append("\n")
    def handle_endtag(self, tag):
        if tag in ("style", "script", "title"): self.hidden -= 1
        elif tag in ("p", "li", "pre", "h1", "h2", "h3", "h4", "summary"): self.text.append("\n")
    def handle_data(self, data):
        if not self.hidden: self.text.append(data)

def in_image(command):
    return run("docker", "run", "--rm", "--network", "none", IMAGE, "sh", "-ec", command).decode()

def built_with():
    if subprocess.run(["docker", "image", "inspect", IMAGE], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode:
        raise Wrong(f"there is no {IMAGE} yet: scripts/build.sh makes it")
    page = Plain()
    page.feed(in_image('cat "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html"'))
    rust = re.sub(r"\n\s*\n\s*\n+", "\n\n", "".join(page.text))
    zig = in_image("cat /opt/zig/LICENSE")
    unwind = in_image("cat /opt/zig/lib/libunwind/LICENSE.TXT")
    if min(map(len, (rust, zig, unwind))) < 300: raise Wrong("the build image lacks a licence of Rust's or Zig's")
    return [(in_image("rustc --version").strip() + ": its standard library", rust), ("Zig " + in_image("zig version").strip() + ": its runtime library", zig),
            ("LLVM's libunwind", unwind)]

def crates():
    """Name, version, licence, address and folder of each that is linked."""
    def tree(kinds):
        said = run("cargo", "tree", "--locked", "-e", kinds, "--target", TARGET, "--prefix", "none", "--format", "{p}").decode()
        return {tuple(line.split()[:2]) for line in said.splitlines() if line}
    used = tree("normal,no-proc-macro")
    made_from = {n for name, _ in used for n in MADE_FROM.get(name, [])}
    used |= {c for c in tree("normal,build") if c[0] in made_from}
    all = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    found = [(p["name"], p["version"], p["license"] or "?", p["repository"] or "", Path(p["manifest_path"]).parent) for p in all if (p["name"], "v" + p["version"]) in used]
    if len(found) != len(used): raise Wrong("cargo names some crates twice, or not at all")
    return sorted(c for c in found if c[0] != "pogue")

def clean(text): return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")

def make():
    wrong, texts, lines = [], [], []
    def number(text):
        text = clean(text)
        if text not in texts: texts.append(text)
        return texts.index(text) + 1
    parts = [(what, "", [(REPO / f).read_text()]) for what, f in OURS] + [(what, "", [text]) for what, text in built_with()]
    for name, version, licence, address, folder in crates():
        found = texts_of(name, folder)
        if name in LINKED and licence == LINKED[name][0]: licence = LINKED[name][1]
        if not fits(licence): wrong.append(f"{name} {version}: look at its licence, {licence}")
        if not found and re.search(r"Apache-2\.0(?! WITH)", licence) and " AND " not in licence: found = [APACHE.read_text()]
        if name in LEFT_OUT:
            of, file, there = LEFT_OUT[name]
            if of != version: wrong.append(f"{name} {version}: take {file} from its repository again, as LEFT_OUT has it for {of}")
            found.append((REPO / file).read_text())
            address += f", {there}"
        if not found: wrong.append(f"{name} {version} ({licence}) comes without a licence text: {address}")
        parts.append((f"{name} {version}", f": {licence}, {address}".rstrip(", "), found))
    if wrong: raise Wrong("\n".join(wrong))
    for what, more, found in parts:
        lines.append(f"{what}{more} [{', '.join(str(n) for n in sorted({number(t) for t in found}))}]")
    out = [f"Cargo.lock {lock_sum()}"]
    for name in "LICENSE", "NOTICE": out.append(f"==== {name} ====\n\n{clean((REPO / name).read_text())}\n")
    out.append("==== What is in Pogue from others, and the numbers of its licences below ====\n\n" + "\n".join(lines) + "\n")
    out += [f"==== {n} ====\n\n{text}\n" for n, text in enumerate(texts, 1)]
    return "\n".join(out).encode()

def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--check", action="store_true")
    check = p.parse_args().check
    new = make()
    if check:
        if not OUT.is_file() or run("zstd", "-dc", OUT) != new: raise Wrong("licenses/texts.zst is out of date: run scripts/crate-licenses.py")
        return
    OUT.write_bytes(run("zstd", "-19", "-c", input=new))
    print(f"{OUT.relative_to(REPO)}: {len(new)} bytes, {OUT.stat().st_size} packed")

try: main()
except Wrong as e: sys.exit(f"error: {e}")
