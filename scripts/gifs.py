"""Draws the two moving README pictures, main.gif and glance.gif, one --screenshot for each letter typed.

They list a drive X: of invented files, made for the occasion with `subst` and taken away again, so no personal file is
ever shown. Needs Pillow and a build, like pictures.py, whose wallpaper it uses.

    python scripts/gifs.py
"""
import concurrent.futures
import datetime
import os
import pathlib
import shutil
import subprocess
import time

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

from pictures import DOCS, EXE, TMP, desktop

DRIVE = "X:"
MAIN = "<report|budget> !draft size:>1mb dm:2026"
GLANCE = "doc: <plan|budget> dm:2026 !draft"
# Glance's width, and its height with nothing typed and with nothing found (popup.rs).
GLANCE_WIDTH, GLANCE_HEAD, GLANCE_NOTHING = 640, 60, 96
# Path, size in KB, date.
FILES = """
Work/Reports/annual report 2025.pdf|8401|2026-01-14 09:23
Work/Reports/quarterly report Q1.docx|2301|2026-04-03 10:09
Work/Reports/quarterly report Q2.docx|2601|2026-07-02 10:32
Work/Reports/quarterly report Q3.docx|2901|2026-10-05 10:55
Work/Reports/quarterly report draft.docx|1901|2026-10-01 16:40
Work/Reports/sales report.xlsx|5201|2026-09-18 11:41
Work/Finance/budget 2024.xlsx|2101|2024-01-19 12:05
Work/Finance/budget 2026.xlsx|3401|2026-01-22 12:50
Work/Finance/budget forecast.xlsx|4101|2026-08-27 13:13
Work/Finance/budget notes.txt|4|2026-02-11 15:20
Work/Finance/invoice 1041.pdf|210|2026-05-06 08:47
Work/Projects/Harbour Cafe/cafe budget.xlsx|2401|2026-04-11 15:54
Work/Projects/Harbour Cafe/cafe site report.pdf|9701|2026-06-24 16:17
Work/Projects/Harbour Cafe/cafe floor plan.pdf|3301|2026-05-19 14:02
Work/Projects/Harbour Cafe/cafe front.jpg|4801|2026-05-20 10:11
Work/Projects/Bakery/bakery plan.docx|601|2026-03-09 09:35
Work/Projects/Bakery/bakery plan draft.docx|560|2026-03-02 17:28
Work/Projects/Bakery/bakery budget.pdf|480|2026-03-16 11:06
Home/Garden/garden plan.docx|720|2026-03-21 18:14
Home/Garden/garden budget.xlsx|96|2026-03-28 19:02
Home/Garden/planting calendar.pdf|1301|2025-02-15 20:31
Home/House/kitchen plan.pdf|2201|2026-07-12 12:26
Home/House/moving plan.docx|88|2023-08-30 21:09
Home/House/paint colours.png|1501|2026-07-15 13:37
Travel/Scotland/lake map.pdf|5601|2025-06-08 07:55
Travel/Scotland/packing list.txt|2|2025-06-10 22:18
Travel/Scotland/loch at dawn.jpg|6101|2025-06-17 05:42
Travel/Scotland/ferry.mp4|88001|2025-06-19 14:33
Music/evening piano.mp3|7301|2024-11-23 20:00
Music/morning walk.flac|31001|2024-12-01 09:10
"""


def invented_drive():
    if os.path.exists(DRIVE + "\\"):
        raise SystemExit(f"{DRIVE} is in use; free it first")
    root = TMP / "drive"
    for line in FILES.strip().splitlines():
        name, kb, date = line.split("|")
        p = root / name
        p.parent.mkdir(parents=True, exist_ok=True)
        with open(p, "wb") as f:
            f.truncate(int(kb) * 1024)
        t = datetime.datetime.fromisoformat(date).timestamp()
        os.utime(p, (t, t))
    subprocess.run(["subst", DRIVE, str(root)], check=True)


def shoot(path, *args):
    """One picture. The program is stopped once the picture is whole, as it can be slow to close behind others."""
    p = subprocess.Popen([str(EXE), "--screenshot", str(path), "--root", DRIVE + "\\", *args])
    try:
        for _ in range(600):
            time.sleep(0.1)
            try:
                with Image.open(path) as img:
                    img.load()
                    return img.convert("RGB")
            except (OSError, SyntaxError):
                if p.poll() is not None and not path.exists():
                    break
        raise SystemExit(f"no picture for {args}")
    finally:
        p.kill()
        p.wait()


def glance(path, text):
    """Glance with `text` typed. It asks only once, at times before the files are listed, so finding nothing is
    believed only when it happens again and again."""
    for _ in range(5):
        path.unlink(missing_ok=True)
        img = shoot(path, "--quick", text, "--dark")
        if not text:
            return img.crop((0, 0, GLANCE_WIDTH, GLANCE_HEAD))  # the window is not made smaller for it
        if img.height != GLANCE_NOTHING:
            break
    return img


def typed(text, one):
    """The window after each letter of `text`, the empty one first."""
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        return list(pool.map(one, (text[:n] for n in range(len(text) + 1))))


def save(name, frames, times):
    """One palette for all frames, so that colours do not flicker."""
    few = [frames[0], frames[len(frames) // 2], frames[-1]]
    sheet = Image.new("RGB", (few[0].width, few[0].height * 3))
    for k, f in enumerate(few):
        sheet.paste(f, (0, k * f.height))
    # Half for the large soft areas, half for the small bright things, such as icons, that the first half passes over.
    colours = sheet.quantize(128, method=Image.Quantize.MEDIANCUT).getpalette()[: 128 * 3]
    colours += sheet.quantize(127, method=Image.Quantize.MAXCOVERAGE).getpalette()[: 127 * 3]
    palette = Image.new("P", (1, 1))
    palette.putpalette(colours)
    out = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in frames]
    out[0].save(DOCS / name, save_all=True, append_images=out[1:], duration=times, loop=0, optimize=False)
    print("wrote", name, (DOCS / name).stat().st_size // 1024, "KB")


def pace(text):
    return [180 if c == " " else 90 for c in text]


def main_gif():
    frames = typed(MAIN, lambda t: shoot(TMP / f"main{len(t)}.png", "--search", t))
    save("main.gif", frames, [900, *pace(MAIN)[:-1], 3000])


def keys(back, down):
    """The hotkey, its first `down` keys pressed."""
    img = back.copy()
    d = ImageDraw.Draw(img)
    font = ImageFont.truetype("seguisb.ttf", 22)
    x, y = 134, 280
    for k, (label, w) in enumerate((("Ctrl", 92), ("Alt", 80), ("Space", 190))):
        if k:
            d.text((x + 22, y + 28), "+", font=font, fill="white", anchor="mm")
            x += 44
        dy = 4 if k < down else 0
        d.rounded_rectangle((x, y + 6, x + w, y + 62), 10, fill=(150, 150, 165))
        d.rounded_rectangle((x, y + dy, x + w, y + 56 + dy), 10, fill=(205, 228, 250) if k < down else "white")
        d.text((x + w / 2, y + 28 + dy), label, font=font, fill=(30, 30, 36), anchor="mm")
        x += w
    return img


def glance_gif():
    size = (720, 616)
    back = desktop(False, size).convert("RGB")
    blurred = back.filter(ImageFilter.GaussianBlur(30))
    # Fine grain, the same in every frame, hides the steps between the few colours of a GIF.
    grain = Image.effect_noise(size, 5).convert("RGB")
    back = ImageChops.add(back, grain, 1, -128)

    def place(window):
        at = ((size[0] - window.width) // 2, 40)
        big = Image.new("L", (window.width * 4, window.height * 4), 0)
        ImageDraw.Draw(big).rounded_rectangle((0, 0, big.width - 1, big.height - 1), 32, fill=255)
        mask = big.resize(window.size, Image.LANCZOS)
        shadow = Image.new("L", size, 0)
        shadow.paste(mask.point(lambda a: a * 150 // 255), (at[0], at[1] + 10))
        img = back.copy()
        img.paste((0, 0, 0), mask=shadow.filter(ImageFilter.GaussianBlur(16)))
        # The glass, which a picture of the window alone leaves out: a little of what is behind shines through.
        behind = blurred.crop((*at, at[0] + window.width, at[1] + window.height)).point(lambda v: v * 16 // 100)
        img.paste(ImageChops.add(window, behind), at, mask)
        return img

    frames = [place(w) for w in typed(GLANCE, lambda t: glance(TMP / f"glance{len(t)}.png", t))]
    lead = [back, keys(back, 0), keys(back, 1), keys(back, 2), keys(back, 3)]
    save("glance.gif", lead + frames, [400, 600, 160, 160, 600, 800, *pace(GLANCE)[:-1], 3000])


def main():
    invented_drive()
    try:
        main_gif()
        glance_gif()
    finally:
        subprocess.run(["subst", DRIVE, "/D"])
        shutil.rmtree(TMP, ignore_errors=True)


if __name__ == "__main__":
    main()
