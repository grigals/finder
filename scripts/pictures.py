"""Draws the README pictures from the program's own --screenshot mode, on a colourful wallpaper in the manner
of macOS, the window with rounded corners and a soft shadow. Each picture is made in light and in dark (`-dark`).

The search pictures list only Windows' own folders, and the duplicates picture a folder of invented files, so no
personal file is ever shown. Needs Pillow and a build in app/target/debug (scripts\\try.ps1 makes one).

    python scripts/pictures.py
"""
import os
import pathlib
import shutil
import subprocess
import tempfile

from PIL import Image, ImageDraw, ImageFilter

ROOT = pathlib.Path(__file__).resolve().parents[1]
# FINDER_EXE names another build, e.g. when a second folder shares this one's build folder.
EXE = pathlib.Path(os.environ.get("FINDER_EXE") or ROOT / "app" / "target" / "debug" / "Finder.exe")
DOCS = ROOT / "docs" / "screenshots"
SIZE = (1440, 900)
TMP = pathlib.Path(tempfile.mkdtemp())


def invented_duplicates():
    """A folder of made-up photos and documents with copies named the way Windows and browsers name them.

    It is made in the shared Public folder: a path in the user's own folder would show their name, and one in AppData
    marks every copy as "May be needed here"."""
    root = pathlib.Path(os.environ.get("PUBLIC", r"C:\Users\Public")) / "Photos"
    if root.exists():
        raise SystemExit(f"{root} is there already; move it away first")
    files = {
        "Holiday 2024/beach.jpg": b"beach" * 40_000,
        "Holiday 2024/beach (1).jpg": b"beach" * 40_000,
        "Downloads/beach (2).jpg": b"beach" * 40_000,
        "Holiday 2024/sunset.jpg": b"sunset" * 60_000,
        "Backup/sunset.jpg": b"sunset" * 60_000,
        "Documents/report.pdf": b"report" * 30_000,
        "Documents/Copy of report.pdf": b"report" * 30_000,
        "Downloads/setup.exe": b"setup" * 90_000,
        "Downloads/setup (1).exe": b"setup" * 90_000,
    }
    for name, data in files.items():
        p = root / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
    return str(root)


def shot(name, *args, dark=False):
    path = TMP / f"{name}{'-dark' if dark else ''}.png"
    extra = ["--dark"] if dark else []
    subprocess.run([str(EXE), "--screenshot", str(path), *extra, *args], check=True, timeout=120)
    img = Image.open(path).convert("RGBA")
    big = Image.new("L", (img.width * 4, img.height * 4), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, big.width - 1, big.height - 1), 40, fill=255)
    img.putalpha(big.resize(img.size, Image.LANCZOS))
    return img



def desktop(dark, size=SIZE):
    """A colourful wallpaper in the manner of macOS: a blue to coral gradient with large, soft blobs of colour.
    In dark it is the same picture at dusk."""
    w, h = size
    k = 0.62 if dark else 1.0
    dim = lambda c: tuple(round(x * k) for x in c)
    ramp = Image.linear_gradient("L").resize((w * 2, h * 2)).rotate(60, resample=Image.BICUBIC)
    crop = ramp.crop((w // 2, h // 2, w // 2 + w, h // 2 + h))
    img = Image.composite(Image.new("RGB", size, dim((250, 128, 112))), Image.new("RGB", size, dim((44, 76, 190))), crop)
    # Where each blob sits, as parts of the width and height, its radius as a part of the width, and its colour.
    for x, y, r, c in (
        (0.10, 0.12, 0.30, (255, 186, 70)),
        (0.88, 0.80, 0.34, (60, 200, 190)),
        (0.46, 0.92, 0.26, (176, 92, 226)),
        (0.86, 0.06, 0.24, (255, 96, 140)),
    ):
        mask = Image.new("L", size, 0)
        ImageDraw.Draw(mask).ellipse((x * w - r * w, y * h - r * w, x * w + r * w, y * h + r * w), fill=225)
        img.paste(dim(c), mask=mask.filter(ImageFilter.GaussianBlur(w // 14)))
    return img.convert("RGBA")


def framed(window, dark, size=SIZE):
    canvas = desktop(dark, size)
    if window.width > size[0] - 120 or window.height > size[1] - 120:
        scale = min((size[0] - 120) / window.width, (size[1] - 120) / window.height)
        window = window.resize((round(window.width * scale), round(window.height * scale)), Image.LANCZOS)
    at = ((size[0] - window.width) // 2, (size[1] - window.height) // 2)
    shadow = Image.new("L", size, 0)
    shadow.paste(window.getchannel("A").point(lambda a: a * (150 if dark else 110) // 255), (at[0], at[1] + 16))
    canvas.paste((0, 0, 0, 255) if dark else (20, 20, 60, 255), mask=shadow.filter(ImageFilter.GaussianBlur(28)))
    canvas.alpha_composite(window, at)
    return canvas


def main():
    folder = invented_duplicates()
    scenes = {
        "search": ["--search", "*.dll path:system32 shell"],
        "duplicates": ["--dialog", "duplicates", "--search", folder],
        "space": ["--dialog", "space"],
        "options": ["--dialog", "appearance"],
    }
    DOCS.mkdir(parents=True, exist_ok=True)
    for name, args in scenes.items():
        for dark in (False, True):
            out = DOCS / f"{name}{'-dark' if dark else ''}.png"
            framed(shot(name, *args, dark=dark), dark).convert("RGB").save(out, optimize=True)
            print("wrote", out.relative_to(ROOT))
    shutil.rmtree(TMP, ignore_errors=True)
    shutil.rmtree(folder, ignore_errors=True)


if __name__ == "__main__":
    main()
