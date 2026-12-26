"""将 48 fps 的摸尾巴原片转换成单次播放的透明图集。"""
import json
import math
from pathlib import Path

import cv2
from PIL import Image

from veo_to_sprite import OUT_DIR, RAW_DIR, chroma_key_frame


def build():
    video = cv2.VideoCapture(str(Path(RAW_DIR) / "tail-touch_1080p_raw.mp4"))
    if (video.get(cv2.CAP_PROP_FRAME_WIDTH), video.get(cv2.CAP_PROP_FRAME_HEIGHT),
            video.get(cv2.CAP_PROP_FPS), video.get(cv2.CAP_PROP_FRAME_COUNT)) != (1920, 1080, 48, 232):
        raise ValueError("需要原版 1920×1080、48 fps、232 帧的摸尾巴视频")

    # 每两帧采样一次，按 32 fps 加速播放。抱住尾巴后基本静止，复用相邻帧。
    side = 408
    sheet = Image.new("RGBA", (10 * side, 10 * side))
    order = []
    count = 0
    for n in range(232):
        ok, bgr = video.read()
        if not ok:
            raise ValueError(f"摸尾巴原片缺少第 {n} 帧")
        if n % 2:
            continue
        if n >= 164 and n % 4:
            order.append(count - 1)
            continue

        # 尾尖最远到原片 x=1615。取景向右扩展，甩出时平滑跟随约 17 个逻辑像素。
        phase = min(1, abs(n - 82) / 40)
        left = 552 + round(32 * (1 + math.cos(math.pi * phase)))
        rgb = cv2.cvtColor(bgr[:, left:left + 1080], cv2.COLOR_BGR2RGB)
        tile = Image.fromarray(chroma_key_frame(rgb)).resize(
            (side, side), Image.Resampling.LANCZOS)
        sheet.paste(tile, (count % 10 * side, count // 10 * side))
        order.append(count)
        count += 1
    video.release()

    out = Path(OUT_DIR) / "tail-touch"
    sheet.save(out.with_suffix(".webp"), quality=92, method=4)
    meta = dict(frameWidth=side, frameHeight=side, frameCount=count, cols=10,
                fps=32, loop=False, frameOrder=order, drawX=18 + (552 - 420) * 284 / 1080)
    out.with_suffix(".json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    build()
