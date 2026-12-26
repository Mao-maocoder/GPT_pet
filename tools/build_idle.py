"""从项目自带的 24 fps 待机母片重新生成 idle 图集。帧号从 0 开始。"""
import json
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

from veo_to_sprite import FRAME_SIZE, OUT_DIR, RAW_DIR, center_crop_square, chroma_key_frame


def transition(a, b, t):
    """只在尾巴最高点对齐前后两段，避免翅膀在切点跳动或出现双影。"""
    gray_a = cv2.cvtColor(a, cv2.COLOR_RGB2GRAY)
    gray_b = cv2.cvtColor(b, cv2.COLOR_RGB2GRAY)
    y, x = np.indices(gray_a.shape, dtype=np.float32)
    grid = np.stack((x, y), axis=-1)

    def align(frame, src, dst, weight):
        flow = cv2.calcOpticalFlowFarneback(src, dst, None, 0.5, 4, 35, 4, 7, 1.5, 0)
        return cv2.remap(frame, grid - weight * flow, None, cv2.INTER_LINEAR,
                         borderMode=cv2.BORDER_REPLICATE)

    return cv2.addWeighted(align(a, gray_a, gray_b, t), 1 - t,
                           align(b, gray_b, gray_a, 1 - t), t, 0)


def sync_wings(clips, frames):
    # 原片的摆尾和扑翼周期不同。取翼尖从最低点到下一次最低点的完整
    # 一拍，按当前摆尾周期重采样。只覆盖两翼，右侧止于翼尖和尾尖的间隙。
    y, x = np.mgrid[450:702, 220:833]
    vertical = np.minimum((y - 450) / 52, (701 - y) / 43)
    outside = np.maximum((430 - x) / 40, (x - 638) / 38)
    mask = np.clip(np.minimum(vertical, outside), 0, 1).astype(np.float32)[:, :, None]
    region = np.s_[450:702, 220:833]
    for i, rgb in enumerate(clips):
        phase = 95 + i * 45 / len(clips)
        n = int(phase)
        t = phase - n
        wings = cv2.addWeighted(frames[n][region], 1 - t, frames[n + 1][region], t, 0)
        clip = rgb.copy()
        clip[region] = np.rint(wings * mask + rgb[region] * (1 - mask))
        clips[i] = clip


def sync_head(clips, frames):
    # 原片 127~151 帧是一次连贯的侧摆。两端已经自然减速，
    # 往返时各用一次端点，避开原片的停顿和按尾巴节奏拼接的五帧。
    half = len(clips) // 2
    feather = np.linspace(1, 0, 56, dtype=np.float32)[:, None, None]
    for i, clip in enumerate(clips):
        distance = abs((i - 20 + half) % len(clips) - half)
        phase = 127 + (151 - 127) * distance / half
        # 用相邻原帧做亚帧采样，消除整数取帧造成的重复。
        n = round(phase)
        sources = np.arange(n - 2, n + 3)
        weights = np.exp(-0.5 * ((sources - phase) / 0.85) ** 2)
        head = np.zeros_like(clip[:512], dtype=np.float32)
        for source, weight in zip(sources, weights / weights.sum()):
            head += frames[source][:512] * np.float32(weight)
        clip[:456] = np.rint(head[:456])
        clip[456:512] = np.rint(head[456:] * feather + clip[456:512] * (1 - feather))


def build():
    video = cv2.VideoCapture(str(Path(RAW_DIR) / "idle_1080p_raw.mp4"))
    if (video.get(cv2.CAP_PROP_FPS), video.get(cv2.CAP_PROP_FRAME_WIDTH),
            video.get(cv2.CAP_PROP_FRAME_HEIGHT)) != (24, 1920, 1080):
        raise ValueError("需要原版 1920×1080、24 fps 的 idle_1080p_raw.mp4")

    # 最低点在 135 帧。快速摆动部分全部正放，只有最高点附近隔帧采样。
    swing = list(range(103, 156)) + [157, 159, 161, 163, 165]
    blink = [20, 21, 22, 84, 87, 89]
    needed = set(swing + blink + [n - 64 for n in swing[-5:]]) | set(range(95, 141))
    frames = {}
    for n in range(max(needed) + 1):
        ok, bgr = video.read()
        if not ok:
            raise ValueError(f"待机母片缺少第 {n} 帧")
        if n in needed:
            frames[n] = cv2.cvtColor(center_crop_square(bgr), cv2.COLOR_BGR2RGB)
    video.release()

    for i, n in enumerate(swing[-5:], 1):
        frames[n] = transition(frames[n], frames[n - 64], i / 6)

    # 两轮共用摆尾序列，只额外存放一次眨眼的六帧，仍能装进 4096² 图集。
    clips = [frames[n] for n in swing]
    sync_wings(clips, frames)
    sync_head(clips, frames)
    regular = list(range(len(swing)))
    blinking = regular.copy()
    eyes = np.s_[382:478, 404:648]
    mask = np.zeros(clips[0][eyes].shape[:2], np.float32)
    mask[9:-9, 9:-9] = 1
    mask = cv2.GaussianBlur(mask, (19, 19), 4)[:, :, None]
    for step, source in enumerate(blink, start=swing.index(133)):
        frame = clips[step].copy()
        frame[eyes] = np.rint(frames[source][eyes] * mask + frame[eyes] * (1 - mask))
        blinking[step] = len(clips)
        clips.append(frame)

    sheet = Image.new("RGBA", (8 * FRAME_SIZE, 8 * FRAME_SIZE))
    for i, rgb in enumerate(clips):
        tile = Image.fromarray(chroma_key_frame(rgb)).resize(
            (FRAME_SIZE, FRAME_SIZE), Image.Resampling.LANCZOS)
        sheet.paste(tile, (i % 8 * FRAME_SIZE, i // 8 * FRAME_SIZE))

    out = Path(OUT_DIR)
    sheet.save(out / "idle.webp", quality=90, method=4)
    # 歪头、跌坐起身和跺脚的收尾更接近尾巴平伸时的姿势，循环本身保持不变。
    order = regular[16:] + blinking + regular[:16]
    meta = dict(frameWidth=FRAME_SIZE, frameHeight=FRAME_SIZE, frameCount=len(clips),
                cols=8, fps=24, loop=True, frameOrder=order)
    (out / "idle.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    build()
