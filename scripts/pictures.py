"""Draws the README pictures from the program's own --screenshot mode, on the same backdrop as NetScan and
PasteHistory: a calm gradient with one faint glow of the app's colour, the window with rounded corners and a soft
shadow. Each picture is made in light and in dark (`-dark`).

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
# SWIFTFIND_EXE names another build, e.g. when a second folder shares this one's build folder.
EXE = pathlib.Path(os.environ.get("SWIFTFIND_EXE") or ROOT / "app" / "target" / "debug" / "swiftfind.exe")
DOCS = ROOT / "docs" / "screenshots"
SIZE = (1440, 900)
TMP = pathlib.Path(tempfile.mkdtemp())

# Swiftfind's blue; the backdrop is tinted with it, so each app's pictures feel its own.
ACCENT = (59, 111, 245)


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


def mix(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def desktop(dark):
    """A plain, calm backdrop: a soft diagonal gradient and one faint glow of the app's colour."""
    top, bottom = ((30, 36, 48), (14, 17, 24)) if dark else ((238, 241, 248), (216, 222, 236))
    w, h = SIZE
    ramp = Image.linear_gradient("L").resize((w * 2, h * 2)).rotate(-30, resample=Image.BICUBIC)
    crop = ramp.crop((w // 2, h // 2, w // 2 + w, h // 2 + h))
    img = Image.composite(Image.new("RGB", SIZE, bottom), Image.new("RGB", SIZE, top), crop)
    glow = Image.new("L", SIZE, 0)
    ImageDraw.Draw(glow).ellipse((-300, -420, 900, 420), fill=90 if dark else 70)
    tint = Image.new("RGB", SIZE, mix(top, ACCENT, 0.35 if dark else 0.25))
    img.paste(tint, mask=glow.filter(ImageFilter.GaussianBlur(180)))
    return img.convert("RGBA")


def framed(window, dark):
    canvas = desktop(dark)
    if window.width > SIZE[0] - 120 or window.height > SIZE[1] - 120:
        scale = min((SIZE[0] - 120) / window.width, (SIZE[1] - 120) / window.height)
        window = window.resize((round(window.width * scale), round(window.height * scale)), Image.LANCZOS)
    at = ((SIZE[0] - window.width) // 2, (SIZE[1] - window.height) // 2)
    shadow = Image.new("L", SIZE, 0)
    shadow.paste(window.getchannel("A").point(lambda a: a * (130 if dark else 70) // 255), (at[0], at[1] + 14))
    canvas.paste((0, 0, 0, 255) if dark else (20, 30, 50, 255), mask=shadow.filter(ImageFilter.GaussianBlur(26)))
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
