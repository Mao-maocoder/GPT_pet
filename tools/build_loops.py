"""重建这四段 24 fps 原片的正向循环。切点按原始帧号记录。"""
import json
import sys
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

from build_idle import transition
from veo_to_sprite import FRAME_SIZE, OUT_DIR, RAW_DIR, center_crop_square, chroma_key_frame

# 匹配的两帧、图集帧数、播放帧率、接点两侧的过渡长度（图集帧）。
LOOPS = {
    "defensive": (47, 127, 64, 24, 5),
    "dragging": (14, 61, 47, 36, 3),
    "pat": (7, 124, 64, 19, 0),
    "humming": (18, 166, 64, 9, 2),
}


def build(name):
    start, end, count, fps, overlap = LOOPS[name]
    period = end - start
    times = np.rint(np.arange(count) * period / count).astype(int)
    # 在相同运动方向、相近姿势处接合，不让护盾、音符和手脚突然倒放。
    indices = start + times
    pairs = {}
    if name == "pat":
        # 7 帧前与 124 帧后尾尖缺失，使用这两个完整姿势衔接。
        indices = np.rint(np.linspace(start, end, count - 3)).astype(int).tolist() + [end] * 3
        for j in range(3):
            pairs[count - 3 + j] = (end, start, (j + 1) / 4)
    else:
        for i in range(-overlap, overlap + 1):
            early = start + round(i * period / count)
            pairs[i % count] = (early + period, early, (i + overlap + 1) / (2 * overlap + 2))
    if name == "humming":
        # 原片 125~131 帧短暂丢失尾尖。
        for i, n in enumerate(indices):
            if 124 < n < 132:
                pairs[i] = (124, 132, (int(n) - 124) / 8)

    needed = set(indices)
    for late, early, _ in pairs.values():
        needed.update([late, early])
    cap = cv2.VideoCapture(str(Path(RAW_DIR) / f"{name}_1080p_raw.mp4"))
    if (cap.get(cv2.CAP_PROP_FPS), cap.get(cv2.CAP_PROP_FRAME_HEIGHT)) != (24, 1080):
        raise ValueError(f"需要原版 24 fps 1080p 视频：{name}")
    frames = {}
    for n in range(max(needed) + 1):
        ok, bgr = cap.read()
        if not ok:
            raise ValueError(f"{name} 缺少第 {n} 帧")
        if n in needed:
            frames[n] = cv2.cvtColor(center_crop_square(bgr), cv2.COLOR_BGR2RGB)
    cap.release()

    sheet = Image.new("RGBA", (8 * FRAME_SIZE, ((count + 7) // 8) * FRAME_SIZE))
    for i, n in enumerate(indices):
        if i in pairs:
            late, early, t = pairs[i]
            rgb = transition(frames[late], frames[early], t)
        else:
            rgb = frames[n]
        tile = Image.fromarray(chroma_key_frame(rgb)).resize(
            (FRAME_SIZE, FRAME_SIZE), Image.Resampling.LANCZOS)
        sheet.paste(tile, (i % 8 * FRAME_SIZE, i // 8 * FRAME_SIZE))
    out = Path(OUT_DIR) / name
    sheet.save(out.with_suffix(".webp"), quality=90, method=4)
    meta = dict(frameWidth=FRAME_SIZE, frameHeight=FRAME_SIZE, frameCount=count,
                cols=8, fps=fps, loop=True)
    out.with_suffix(".json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
    print(f"{name}: {count} frames @ {fps} fps", flush=True)


if __name__ == "__main__":
    for state in sys.argv[1:] or LOOPS:
        build(state)
