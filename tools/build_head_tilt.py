"""拼接歪头和待机原片，单独输出 head-tilt，不覆盖 curious。"""
import json
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

from build_idle import sync_head, sync_wings, transition
from veo_to_sprite import BASE_DIR, OUT_DIR, RAW_DIR, center_crop_square, chroma_key_frame

FPS = 24
COUNT = 116
SIDE = 372
COLS = 11


def read_clip(name, start, stop):
    video = cv2.VideoCapture(str(Path(RAW_DIR) / f"{name}_1080p_raw.mp4"))
    if [video.get(p) for p in (cv2.CAP_PROP_FRAME_WIDTH, cv2.CAP_PROP_FRAME_HEIGHT,
                               cv2.CAP_PROP_FPS)] != [1920, 1080, FPS]:
        raise ValueError(f"需要原版 1920×1080、24 fps 的 {name} 视频")
    for i in range(stop):
        ok, bgr = video.read()
        if not ok:
            raise ValueError(f"{name} 原片缺少第 {i} 帧")
        if i >= start:
            yield i, cv2.cvtColor(center_crop_square(bgr), cv2.COLOR_BGR2RGB)
    video.release()


def idle_cycle():
    # 和 build_idle 的普通待机段保持同相位，第一帧对应 idle 图集的第 16 格。
    frames = dict(read_clip("idle", 93, 166))
    swing = [*range(103, 156), 157, 159, 161, 163, 165]
    for i, n in enumerate(swing[-5:], 1):
        frames[n] = transition(frames[n], frames[n - 64], i / 6)
    clips = [frames[n] for n in swing]
    sync_wings(clips, frames)
    sync_head(clips, frames)
    return clips[16:] + clips[:16]


def ease(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def tail_bottom(rgb):
    strip = rgb[800:900, 700:716]
    return np.median(899 - (strip[::-1, :, 0] > 105).argmax(axis=0))


def join_tail(body, idle):
    # 沿着发梢、右翅和尾尖之间的绿幕走，避开袖子和裙摆。
    # 两段的尾根随身体升降幅度不同，在第一片鳞甲处对齐下缘。
    y, x = np.mgrid[430:1080, 690:1080].astype(np.float32)
    base = tail_bottom(body)
    delta = base - tail_bottom(idle)
    source_y = y - delta * ease((825 - x) / 105)
    tail = cv2.remap(idle, x, source_y.astype(np.float32), cv2.INTER_LINEAR,
                     borderMode=cv2.BORDER_REPLICATE)
    cut = np.interp(x, [690, 728, 760, 831, 834], [base - 103, base - 108, 720, 664, 420])
    weight = (ease((x - 693) / 37) * ease((y - cut) / 5))[:, :, None]
    patch = body[430:, 690:]
    patch[:] = np.rint(patch * (1 - weight) + tail * weight)


def match_pose(a, b, t):
    # 绿幕在红通道里接近黑色，便于跟踪白色的发丝、角和翼缘。
    y, x = np.indices(a.shape[:2], dtype=np.float32)
    grid = np.stack((x, y), axis=-1)
    tracker = cv2.DISOpticalFlow_create(cv2.DISOpticalFlow_PRESET_MEDIUM)
    tracker.setFinestScale(0)

    def align(src, dst, fraction):
        flow = tracker.calc(src[:, :, 0].copy(), dst[:, :, 0].copy(), None)
        flow = cv2.GaussianBlur(flow, (0, 0), 6)
        coords = grid - flow * fraction
        for _ in range(3):
            coords = grid - fraction * cv2.remap(flow, coords, None, cv2.INTER_LINEAR)
        return cv2.remap(src, coords, None, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)

    return cv2.addWeighted(align(a, b, t), 1 - t, align(b, a, 1 - t), t, 0)


def render():
    cycle = idle_cycle()
    # 先停一拍，保留原片真正的侧身、歪头和眨眼，微笑回正时接回待机。
    # 压缩歪头后几乎静止的两秒和闭眼微笑段，保留睁眼、转头的连续帧。
    motion = [rgb for n, rgb in read_clip("curious", 0, 143)
              if n % 2 == 0 or not (30 <= n < 80 or 110 <= n < 132)]
    for i in range(COUNT):
        idle = cycle[i % len(cycle)]
        n = i - 4
        if 0 <= n < len(motion):
            rgb = motion[n]
            join_tail(rgb, idle)
            t = ease(min((n + 1) / 7, (len(motion) - n) / 9))
            if t < 1:
                rgb = match_pose(idle, rgb, float(t))
        else:
            rgb = idle
        yield Image.fromarray(chroma_key_frame(rgb))


def build():
    out = Path(OUT_DIR) / "head-tilt"
    grid = Image.new("RGBA", (COLS * SIDE, COLS * SIDE))
    animation = []
    for i, frame in enumerate(render()):
        if not frame.getchannel("A").crop((868, 450, 1080, 950)).getbbox():
            raise ValueError(f"第 {i} 帧尾尖缺失")
        tile = frame.resize((SIDE, SIDE), Image.Resampling.LANCZOS)
        grid.paste(tile, (i % COLS * SIDE, i // COLS * SIDE))
        animation.append(frame.resize((768, 768), Image.Resampling.LANCZOS))
    grid.save(out.with_suffix(".webp"), quality=94, method=4)
    meta = dict(frameWidth=SIDE, frameHeight=SIDE, frameCount=COUNT, cols=COLS, fps=FPS, loop=True)
    out.with_suffix(".json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
    duration = np.diff(np.rint(np.arange(COUNT + 1) * 1000 / FPS)).astype(int).tolist()
    animation[0].save(Path(BASE_DIR) / "head-tilt.webp", save_all=True, loop=0,
                      append_images=animation[1:], duration=duration, quality=93, method=4)


if __name__ == "__main__":
    build()
