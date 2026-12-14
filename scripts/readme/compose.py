"""把 capture.mjs 截下来的原始图拼成 GitHub 首页用的图。

    python3 scripts/readme/compose.py zh|en   → docs/images/<语言>/{hero.gif, manager.png, card.png, lookup.png}

弹幕是从真的弹幕窗口里一条条裁下来的（透明底），再放到画出来的「桌面」上让它们飘；不截真屏幕。
要 Pillow 和 ffmpeg。
"""

import json
import math
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

LANG = "en" if len(sys.argv) > 1 and sys.argv[1] == "en" else "zh"
HERE = Path(__file__).resolve().parent
RAW = HERE / "raw" / LANG
OUT = HERE.parent.parent / "docs" / "images" / LANG
OUT.mkdir(parents=True, exist_ok=True)
random.seed(7)

# ───────────── 背景：柔和的渐变壁纸 ─────────────


def wallpaper(w, h, top=(64, 76, 140), bottom=(146, 104, 160)):
    img = Image.new("RGB", (w, h))
    px = img.load()
    for y in range(h):
        for x in range(w):
            t = (y / h) * 0.75 + (x / w) * 0.25
            px[x, y] = tuple(int(a + (b - a) * t) for a, b in zip(top, bottom))
    # 一点光晕，不那么平
    glow = Image.new("L", (w, h), 0)
    ImageDraw.Draw(glow).ellipse((int(w * 0.55), int(-h * 0.4), int(w * 1.3), int(h * 0.6)), fill=70)
    glow = glow.filter(ImageFilter.GaussianBlur(h // 4))
    return Image.composite(Image.new("RGB", (w, h), (235, 225, 255)), img, glow)


def rounded(img, radius):
    mask = Image.new("L", img.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, img.size[0] - 1, img.size[1] - 1), radius, fill=255)
    out = img.convert("RGBA")
    out.putalpha(mask)
    return out


def shadowed(base, item, x, y, blur=22, alpha=110):
    """把带透明的 item 贴到 base 上，底下垫一层柔和的阴影"""
    a = item.split()[-1]
    sh = Image.new("RGBA", item.size, (0, 0, 0, 0))
    sh.putalpha(a.point(lambda v: v * alpha // 255))
    pad = blur * 3
    canvas = Image.new("RGBA", (item.size[0] + pad * 2, item.size[1] + pad * 2), (0, 0, 0, 0))
    canvas.paste(sh, (pad, pad))
    canvas = canvas.filter(ImageFilter.GaussianBlur(blur))
    base.alpha_composite(canvas, (x - pad, y - pad + blur // 2))
    base.alpha_composite(item, (x, y))


def fake_window(w, h):
    """画一个「正在干活」的文档窗口：浅色、几行灰条，不是哪个真应用"""
    win = Image.new("RGBA", (w, h), (250, 250, 252, 255))
    d = ImageDraw.Draw(win)
    d.rectangle((0, 0, w, 34), fill=(236, 236, 240, 255))
    for i, c in enumerate([(255, 95, 87), (254, 188, 46), (40, 200, 64)]):
        d.ellipse((14 + i * 20, 11, 26 + i * 20, 23), fill=c)
    y = 64
    rnd = random.Random(3)
    while y < h - 30:
        if rnd.random() < 0.14:
            y += 18
            continue
        width = int(w * rnd.uniform(0.45, 0.86))
        d.rounded_rectangle((40, y, 40 + width, y + 9), 4, fill=(218, 220, 228, 255))
        y += 24
    return rounded(win, 12)


# ───────────── 弹幕：从截图里裁下来 ─────────────


def load_pills():
    shots = json.loads((RAW / "pills.json").read_text())
    pills, seen = [], set()
    for shot in shots:
        img = Image.open(RAW / shot["shot"]).convert("RGBA")
        scale = img.size[0] / shot["win"]["w"]
        for r in shot["rects"]:
            key = r["text"][:24]
            if key in seen:
                continue
            seen.add(key)
            box = tuple(int(round(v * scale)) for v in (r["x"] - 2, r["y"] - 2, r["x"] + r["w"] + 2, r["y"] + r["h"] + 2))
            pills.append(img.crop(box))
    return pills


def hero(pills, w=880, h=460, seconds=8, fps=15):
    """弹幕从右往左飘过一个「桌面」，首尾接得上，循环播放"""
    bg = wallpaper(w, h).convert("RGBA")
    win = fake_window(int(w * 0.56), int(h * 0.62))
    shadowed(bg, win, int(w * 0.22), int(h * 0.2), blur=18, alpha=90)
    # 缩到合适的大小（截图是 2 倍屏、26 号字）
    # 一个缩放比例：单行的弹幕缩到 target 高，带例句的两行跟着一样比例
    target = 38
    k = target / min(p.size[1] for p in pills)
    pills = [p.resize((int(p.size[0] * k), int(p.size[1] * k)), Image.LANCZOS) for p in pills]
    pills = [p for p in pills if p.size[0] < w * 0.9]
    random.shuffle(pills)
    tallest = max(p.size[1] for p in pills)
    lanes = max(3, int((h - 30) // (tallest + 6)))
    lane_h = (h - 30) / lanes
    tracks = []
    for i in range(lanes):
        mine = pills[i::lanes] or pills[:1]
        gap = random.randint(360, 620)
        length = sum(p.size[0] + gap for p in mine)
        length = max(length, w + max(p.size[0] for p in mine) + gap)
        # 一圈正好 seconds 秒（有的车道跑两圈），首尾接得上
        laps = 1 if length > w * 1.3 else 2
        offset = random.uniform(0, length)
        tracks.append((int(15 + i * lane_h + (lane_h - max(p.size[1] for p in mine)) / 2), mine, gap, length, laps, offset))
    frames = []
    total = seconds * fps
    for f in range(total):
        frame = bg.copy()
        t = f / total
        for top, mine, gap, length, laps, offset in tracks:
            shift = (offset + t * length * laps) % length
            x = -shift
            for p in mine:
                for copy in (x, x + length):
                    if -p.size[0] < copy < w:
                        frame.alpha_composite(p, (int(copy), top))
                x += p.size[0] + gap
        frames.append(frame.convert("RGB"))
    tmp = Path(tempfile.mkdtemp())
    for i, fr in enumerate(frames):
        fr.save(tmp / f"{i:04d}.png")
    out = OUT / "hero.gif"
    pal = tmp / "pal.png"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-framerate", str(fps), "-i", str(tmp / "%04d.png"), "-vf", "palettegen=max_colors=128:stats_mode=full", str(pal)], check=True)
    subprocess.run(
        ["ffmpeg", "-loglevel", "error", "-y", "-framerate", str(fps), "-i", str(tmp / "%04d.png"), "-i", str(pal), "-lavfi", "paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle", "-loop", "0", str(out)],
        check=True,
    )
    shutil.rmtree(tmp)
    return out


# ───────────── 单张：窗口放在渐变背景上 ─────────────


def framed(name, width, pad=56, extra=None):
    win = Image.open(RAW / f"{name}.png").convert("RGBA")
    if win.getpixel((0, 0))[3] == 255:  # 小窗截出来是方角的：自己修圆
        win = rounded(win, 24)
    scale = (width - pad * 2) / win.size[0]
    if scale < 1:
        win = win.resize((int(win.size[0] * scale), int(win.size[1] * scale)), Image.LANCZOS)
    h = win.size[1] + pad * 2
    bg = wallpaper(width, h).convert("RGBA")
    if extra:
        extra(bg, win)
    shadowed(bg, win, (width - win.size[0]) // 2, pad)
    out = OUT / f"{name}.png"
    rounded(bg, 18).save(out, optimize=True)
    return out


pills = load_pills()
print("弹幕", len(pills), "条")
print(hero(pills))
print(framed("manager", 1000))
print(framed("card", 640, pad=48))
print(framed("lookup", 760, pad=48))
for p in sorted(OUT.iterdir()):
    print(p.name, p.stat().st_size // 1024, "KB")
