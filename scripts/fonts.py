#!/usr/bin/env python3
"""Make fonts/noto/ from the full Noto fonts: run it after changing a translation in Chinese, Japanese or Korean.

usage: scripts/fonts.py <folder of NotoSans*.ttf> <folder of NotoSansCJK-*.ttc>
Needs fonttools (pip install fonttools).
"""
import pathlib, re, sys
from fontTools import subset
from fontTools.ttLib import TTCollection, TTFont

root = pathlib.Path(__file__).resolve().parent.parent
out = root / "fonts/noto"
# Alphabets whose letters change with their neighbours: all of each, with what joins and separates letters.
JOINERS = [(0x200C, 0x200F), (0x25CC, 0x25CC)]
ALPHABETS = {"hi": ("Devanagari", [(0x900, 0x97F)]), "th": ("Thai", [(0xE00, 0xE7F)]), "ar": ("Arabic", [(0x600, 0x6FF)])}
# For names, which may have letters that Onest lacks: all Latin, Greek and Cyrillic, small raised and lowered characters, currencies.
NAMES = [(0x20, 0x7E), (0xA0, 0x52F), (0x1C80, 0x1C88), (0x1D00, 0x1DBF), (0x1E00, 0x20BF), (0x2100, 0x218F), (0x2C60, 0x2C7F),
         (0x2DE0, 0x2E52), (0xA640, 0xA69F), (0xA720, 0xA7FF), (0xAB30, 0xAB6F), (0xFB00, 0xFB06)]
# Chinese, Japanese and Korean: the characters of the translations, and the language's own name.
FACES = {"zh-CN": ("Noto Sans CJK SC", "简体中文"), "zh-TW": ("Noto Sans CJK TC", "繁體中文"),
         "ja": ("Noto Sans CJK JP", "日本語"), "ko": ("Noto Sans CJK KR", "한국어")}
PUNCTUATION = [(0x3000, 0x3003), (0x3008, 0x3011), (0xFF01, 0xFF5E)]
# (on a PlayStation controller)
SHAPES = "□△○×"
KANA = [(0x3041, 0x3096), (0x3099, 0x30FF)]


def write(font, chars, path, features):
    o = subset.Options(hinting=False, glyph_names=False, notdef_outline=False, name_IDs=[0, 1, 2, 13, 14],
                       layout_features=features, drop_tables=["vhea", "vmtx", "VORG", "BASE"])
    s = subset.Subsetter(o)
    s.populate(unicodes=chars)
    s.subset(font)
    font["head"].modified = font["head"].created  # the same file each time
    font.recalcTimestamp = False
    font.save(path)
    print(f"{path.name}: {len(chars)} characters asked for, {path.stat().st_size} bytes")


def every(ranges):
    return {c for a, b in ranges for c in range(a, b + 1)}


def texts(lang):
    file = root / f"i18n/{lang}.po"
    if not file.exists():
        return ""
    shown, field = [], ""
    for line in file.read_text(encoding="utf8").splitlines():
        if m := re.match(r'(msg\w+)(?:\[\d\])? "', line):
            field = m[1]
        if field == "msgstr" and '"' in line and not line.startswith("#"):
            shown.append(line[line.index('"') + 1:line.rindex('"')])
    return "".join(shown)


def main(folder, cjk):
    folder, cjk = pathlib.Path(folder), pathlib.Path(cjk)
    out.mkdir(exist_ok=True)
    for weight in ("Regular", "Bold"):
        write(TTFont(folder / f"NotoSans-{weight}.ttf"), every(NAMES + JOINERS), out / f"names-{weight}.ttf", ["kern", "mark", "mkmk", "ccmp", "locl"])
        for lang, (script, ranges) in ALPHABETS.items():
            # with the features shaping needs, but not the ones a reader has to ask for
            write(TTFont(folder / f"NotoSans{script}-{weight}.ttf"), every(ranges + JOINERS), out / f"{lang}-{weight}.ttf",
                  subset.Options().layout_features)
        for lang, (face, name) in FACES.items():
            font = next(f for f in TTCollection(cjk / f"NotoSansCJK-{weight}.ttc", lazy=True).fonts if f["name"].getDebugName(1) == face)
            chars = {ord(c) for c in texts(lang) + name if ord(c) >= 0x2E80 or c in SHAPES} | every(PUNCTUATION + (KANA if lang == "ja" else []))
            write(font, chars, out / f"{lang}-{weight}.otf", ["kern", "locl"])


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
