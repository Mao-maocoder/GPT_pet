"""本地生成额度耗尽动画。透明图集正放消散，倒放聚合。"""
import json
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

from veo_to_sprite import BASE_DIR, OUT_DIR, chroma_key_frame


SIZE = 1080
FPS = 30
COUNT = 144
TILE = 340
COLS = 12
ROOT = Path(BASE_DIR)


def ramp(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def cutout():
    # 与桌宠原有 320 像素画布、284 像素角色区和脚底位置对齐。
    src = np.asarray(Image.open(ROOT / "assets/veo_dissolve_16x9.png").convert("RGB"))
    keyed = Image.fromarray(chroma_key_frame(src[:, 420:1500]))
    rgba = np.zeros((SIZE, SIZE, 4), np.uint8)
    rgba[40:1000, 60:1020] = keyed.resize((960, 960), Image.Resampling.LANCZOS)
    return rgba


def erosion(rng):
    # 造型坐标以 640 方形母版为基准，沿指尖、左角和尾尖同时向内侵蚀。
    y, x = np.indices((SIZE, SIZE), np.float32)
    x = (x - 60) / 1.5
    y = (y - 40) / 1.5

    def noise(n):
        grid = rng.standard_normal((n, n), dtype=np.float32)
        return cv2.resize(grid, (SIZE, SIZE), interpolation=cv2.INTER_CUBIC)

    def distance(cx, cy, sx, sy):
        return np.hypot((x - cx) / sx, (y - cy) / sy)

    fingers = np.minimum.reduce([distance(cx, cy, 88, 76) for cx, cy in
                                [(263, 322), (280, 314), (297, 320),
                                 (331, 322), (349, 318), (365, 323)]])
    horn = np.minimum(distance(236, 101, 105, 104), distance(223, 151, 98, 88) + 0.34)
    tail = np.minimum(distance(539, 421, 113, 95), distance(520, 471, 100, 88) + 0.36)
    # 让脸上的惊讶表情保留到后半段，最后从裙摆落到鞋尖。
    fingers = 0.79 * fingers + 0.68 * ramp(fingers / 0.47)
    # 先分开沿两只袖子蔓延，留住胸前、领口和脸，不在颈部横切。
    fingers += 1.17 * np.exp(-distance(317, 323, 22, 108) ** 2)
    fingers += 0.48 * np.exp(-distance(357, 303, 38, 45) ** 2) * ramp(fingers / 0.65)
    front = np.minimum.reduce((fingers, horn * 1.22 + 0.06, tail * 1.13))
    front += 0.58 * np.exp(-distance(318, 267, 83, 46) ** 2)
    front -= 0.44 * ramp((y - 375) / 122) * ramp((360 - x) / 135)
    grains = 0.108 * noise(13) + 0.078 * noise(37) + 0.047 * noise(101) + 0.034 * noise(256)
    timing = 0.36 + front + grains * ramp(front * 2.6 + 0.25)
    return np.clip(timing, 0.24, 3.32)


class Ash:
    """从即将脱落的纹理上取色。碎片在同一股风中翻滚，细尘比大片飘得更远。"""
    def __init__(self, rgba, timing, rng, count, fine):
        self.fine = fine
        y, x = np.where(rgba[:, :, 3] > 160)
        pick = rng.choice(len(x), count, replace=False)
        y, x = y[pick], x[pick]
        self.x, self.y = x, y
        self.start = timing[y, x] + rng.uniform(-0.07, 0.055, count)
        self.life = rng.uniform(0.56, 1.42, count) * (1.12 if fine else 1)
        self.size = rng.uniform(0.7, 1.9, count) if fine else rng.uniform(2, 8, count)
        self.angle = rng.uniform(0, 6.28, count)
        self.spin = rng.uniform(-9, 9, count)
        self.phase = x / 65 + y / 124 + rng.normal(0, 0.63, count)
        self.vx = np.clip((x - 528) * 0.45, -136, 86) + rng.normal(0, 52, count)
        self.vy = rng.uniform(55, 178, count) * (1.35 if fine else 1)
        self.light = rng.random(count)
        color = rgba[y, x, :3].astype(np.float32)
        shade = rng.uniform(0.34, 1.06, (count, 1))
        self.color = (color * 0.57 + np.array([166, 123, 207]) * 0.43) * shade
        self.color[self.light > 0.84] = [249, 237, 255]
        self.color[self.light > 0.974] = [255, 220, 148]

    def draw(self, layer, glints, t):
        k = (t > self.start) & (t < self.start + self.life)
        if not np.any(k):
            return
        a = t - self.start[k]
        u = a / self.life[k]
        phase = self.phase[k]
        angle = self.angle[k] + self.spin[k] * a
        # 先剥离，再被上升气流带走。局部涡流让相邻碎片卷成细束。
        dx = 38 * (np.sin(phase + 4 * a) - np.sin(phase))
        dy = 22 * (np.cos(phase + 3 * a) - np.cos(phase))
        x = self.x[k] + a * (self.vx[k] + 162 * a) + dx
        y = self.y[k] - a * self.vy[k] - 55 * a * a + dy
        fade = ramp(a / 0.09) * ramp((1 - u) / 0.57)
        fade *= ramp(np.minimum.reduce([x, SIZE - x, y, SIZE - y]) / 80)
        size = self.size[k] * (1 - 0.62 * u)
        bright = self.light[k] > 0.92
        rgb = self.color[k] * (1.04 - 0.23 * u[:, None])
        flicker = 0.55 + 0.45 * np.cos(2 * angle)
        if self.fine:
            fade *= np.minimum(1, size) * (0.6 + 0.4 * flicker)
            valid = fade > 0.02
            layer[y[valid].astype(int), x[valid].astype(int)] = np.column_stack((
                np.minimum(255, rgb[valid]), 255 * fade[valid]))
        else:
            c, s = np.cos(angle), np.sin(angle)
            vx, vy = size * c, size * s
            width = 0.25 + 0.54 * np.abs(np.sin(phase + angle * 0.8))
            wx, wy = -vy * width, vx * width
            points = np.stack([x + vx, y + vy, x + wx, y + wy,
                               x - 0.8 * vx, y - 0.8 * vy, x - 0.55 * wx, y - 0.55 * wy],
                              axis=1).reshape(-1, 4, 2)
            colors = np.column_stack((np.minimum(255, rgb), 255 * fade))
            valid = fade > 0.04
            for poly, color in zip(np.rint(points[valid]).astype(np.int32), colors[valid].tolist()):
                cv2.fillConvexPoly(layer, poly, color)
        sparks = bright & (fade * flicker > 0.22)
        glints[(y[sparks] / 3).astype(int), (x[sparks] / 3).astype(int)] = 255 * (fade * flicker)[sparks]


def render_frames():
    rng = np.random.default_rng(815)
    rgba = cutout()
    timing = erosion(rng)
    dust = [Ash(rgba, timing, rng, 10600, False), Ash(rgba, timing, rng, 63000, True)]
    y, x = np.where(rgba[:, :, 3] > 0)
    pigment = rgba[y, x, :3].astype(np.float32)
    opacity = rgba[y, x, 3].astype(np.float32) / 255
    start = timing[y, x]
    for i in range(COUNT):
        t = i / FPS
        layer = np.zeros_like(rgba)
        lights = np.zeros((SIZE // 3, SIZE // 3), np.uint8)
        for cloud in dust:
            cloud.draw(layer, lights, t)
        # 脱落处有一圈极窄的紫色灼边，少量星尘有柔光，外侧保持透明。
        dt = start - t
        body = opacity * ramp((dt + 0.04) / 0.09)
        rim = 1 - ramp(np.abs(dt - 0.025) / 0.155)
        color = pigment * (1 - 0.78 * rim[:, None]) + rim[:, None] * [123, 73, 159]
        color += ramp((0.05 - dt) / 0.055)[:, None] * [112, 104, 103]
        part = layer[y, x, 3].astype(np.float32) / 255
        back = body * (1 - part)
        alpha = part + back
        layer[y, x, :3] = np.clip((layer[y, x, :3] * part[:, None] + color * back[:, None])
                                   / np.maximum(0.001, alpha[:, None]), 0, 255)
        layer[y, x, 3] = alpha * 255
        glow = cv2.GaussianBlur(lights, (13, 13), 2).astype(np.float32) * 4.8
        glow = cv2.resize(glow, (SIZE, SIZE))
        sy, sx = np.where(glow > 2)
        strength = np.minimum(glow[sy, sx], 100) / 255
        prev = layer[sy, sx, 3].astype(np.float32) / 255
        total = prev + strength * (1 - prev)
        mix = (strength / total)[:, None]
        layer[sy, sx, :3] = layer[sy, sx, :3] * (1 - mix) + mix * [222, 184, 255]
        layer[sy, sx, 3] = total * 255
        layer[:, :, 3] = np.rint(layer[:, :, 3] * ramp((4.68 - t) / 0.42))
        yield Image.fromarray(layer)


def build():
    out = Path(OUT_DIR) / "dissolve"
    sheet = Image.new("RGBA", (TILE * COLS, TILE * COLS))
    for i, frame in enumerate(render_frames()):
        tile = frame.resize((TILE, TILE), Image.Resampling.LANCZOS)
        sheet.paste(tile, (i % COLS * TILE, i // COLS * TILE))
    sheet.save(out.with_suffix(".webp"), quality=91, method=4)
    meta = dict(frameWidth=TILE, frameHeight=TILE, frameCount=COUNT,
                cols=COLS, fps=FPS, loop=False)
    out.with_suffix(".json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    build()
