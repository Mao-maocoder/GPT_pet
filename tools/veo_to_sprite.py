import argparse
import json
import math
import os
import cv2
import numpy as np
from PIL import Image

BASE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RAW_DIR = os.path.join(BASE_DIR, "raw_videos")
OUT_DIR = os.path.join(BASE_DIR, "public", "sprites")

FRAME_SIZE = 512
MAX_FRAMES = 48  # 8x6 grid -> 4096x3072 WebP (100% within 4096px GPU hardware texture limit)
TARGET_FPS = 14


def chroma_key_frame(rgb_uint8: np.ndarray) -> np.ndarray:
    """高精度绿幕线性解混 + 去绿溢色 (针对白紫配色龙娘优化)"""
    h, w, _ = rgb_uint8.shape
    rgb = rgb_uint8.astype(np.float32)

    border = np.concatenate([
        rgb[0:10, :, :].reshape(-1, 3),
        rgb[h - 10:h, :, :].reshape(-1, 3),
        rgb[:, 0:10, :].reshape(-1, 3),
        rgb[:, w - 10:w, :].reshape(-1, 3),
    ], axis=0)
    bg = np.median(border, axis=0)
    ge_bg = float(bg[1] - max(bg[0], bg[2]))
    if ge_bg < 60.0:
        ge_bg = 210.0

    r, g, b = rgb[:, :, 0], rgb[:, :, 1], rgb[:, :, 2]
    ge = g - np.maximum(r, b)

    low_thresh = 8.0
    high_thresh = ge_bg * 0.80
    alpha = 1.0 - np.clip((ge - low_thresh) / max(high_thresh - low_thresh, 1.0), 0.0, 1.0)
    alpha = np.where(alpha < 0.04, 0.0, alpha)
    alpha = np.where(alpha > 0.985, 1.0, alpha)

    fg_mask = (alpha > 0.06).astype(np.uint8)
    num_labels, labels, stats, _ = cv2.connectedComponentsWithStats(fg_mask, connectivity=8)
    clean_mask = np.zeros_like(fg_mask)
    for lbl in range(1, num_labels):
        if stats[lbl, cv2.CC_STAT_AREA] >= 35:
            clean_mask[labels == lbl] = 1
    clean_mask = cv2.dilate(clean_mask, np.ones((3, 3), np.uint8), iterations=1)
    alpha = alpha * clean_mask.astype(np.float32)

    a_safe = np.maximum(alpha[:, :, None], 0.12)
    unmixed = (rgb - (1.0 - alpha[:, :, None]) * bg[None, None, :]) / a_safe
    fg_rgb = np.where(alpha[:, :, None] < 0.99, unmixed, rgb)
    fg_rgb = np.clip(fg_rgb, 0.0, 255.0)

    spill_zone = ge > 2.0
    clamped_g = np.minimum(fg_rgb[:, :, 1], np.maximum(fg_rgb[:, :, 0], fg_rgb[:, :, 2]))
    fg_rgb[:, :, 1] = np.where(spill_zone, clamped_g, fg_rgb[:, :, 1])

    rgba = np.zeros((h, w, 4), dtype=np.uint8)
    rgba[:, :, :3] = np.round(fg_rgb).astype(np.uint8)
    rgba[:, :, 3] = np.round(alpha * 255.0).astype(np.uint8)
    return rgba


def center_crop_square(rgb: np.ndarray) -> np.ndarray:
    h, w, _ = rgb.shape
    side = min(h, w)
    y0 = (h - side) // 2
    x0 = (w - side) // 2
    return rgb[y0:y0 + side, x0:x0 + side, :]


def convert_video(video_path: str, start_sec=None, end_sec=None, pingpong=False, state_override=None):
    state_name = (state_override or os.path.splitext(os.path.basename(video_path))[0]).lower()
    print(f"\n>>> 正在处理动作视频: {os.path.basename(video_path)} -> 状态 [{state_name}]")

    cap = cv2.VideoCapture(video_path)
    if not cap.isOpened():
        print(f"  [错误] 无法打开视频文件: {video_path}")
        return

    src_fps = cap.get(cv2.CAP_PROP_FPS) or 24.0
    raw_frames = []
    while True:
        ok, bgr = cap.read()
        if not ok:
            break
        rgb = cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB)
        raw_frames.append(center_crop_square(rgb))
    cap.release()

    total = len(raw_frames)
    if total == 0:
        return

    s_idx = max(0, int(round((start_sec or 0.0) * src_fps)))
    e_idx = min(total - 1, int(round(end_sec * src_fps)) if end_sec is not None else total - 1)
    raw_frames = raw_frames[s_idx:e_idx + 1]
    sub_total = len(raw_frames)

    if pingpong and sub_total >= 4:
        fwd_count = min(sub_total, MAX_FRAMES // 2 + 1)
        fwd = np.linspace(0, sub_total - 1, fwd_count, dtype=int).tolist()
        indices = fwd + fwd[-2:0:-1]
    else:
        sample_count = min(sub_total, MAX_FRAMES)
        indices = np.linspace(0, sub_total - 1, sample_count, dtype=int).tolist()

    actual_count = len(indices)
    cols = min(8, actual_count)
    rows = math.ceil(actual_count / cols)
    sheet = Image.new("RGBA", (cols * FRAME_SIZE, rows * FRAME_SIZE), (0, 0, 0, 0))

    cache = {}
    for idx_pos, frame_idx in enumerate(indices):
        if frame_idx not in cache:
            rgba = chroma_key_frame(raw_frames[frame_idx])
            cache[frame_idx] = Image.fromarray(rgba, mode="RGBA").resize(
                (FRAME_SIZE, FRAME_SIZE), Image.Resampling.LANCZOS
            )
        col = idx_pos % cols
        row = idx_pos // cols
        sheet.paste(cache[frame_idx], (col * FRAME_SIZE, row * FRAME_SIZE))

    os.makedirs(OUT_DIR, exist_ok=True)
    out_webp = os.path.join(OUT_DIR, f"{state_name}.webp")
    out_json = os.path.join(OUT_DIR, f"{state_name}.json")

    sheet.save(out_webp, format="WEBP", quality=90, method=4)
    meta = {
        "frameWidth": FRAME_SIZE,
        "frameHeight": FRAME_SIZE,
        "frameCount": actual_count,
        "cols": cols,
        "fps": TARGET_FPS,
    }
    with open(out_json, "w", encoding="utf-8") as f:
        json.dump(meta, f, indent=2)

    size_kb = os.path.getsize(out_webp) / 1024.0
    print(f"  [完成] 已导出 {actual_count} 帧透明图集 -> {out_webp} ({size_kb:.1f} KB)")


def main():
    parser = argparse.ArgumentParser(description="Google Veo 绿幕视频转桌宠 WebP 精灵图集")
    parser.add_argument("files", nargs="*", help="指定视频路径(留空则批量扫描 raw_videos 目录)")
    parser.add_argument("--start", type=float, default=None, help="截取起始秒数 (例如 2.5)")
    parser.add_argument("--end", type=float, default=None, help="截取结束秒数 (例如 7.3)")
    parser.add_argument("--pingpong", action="store_true", help="开启正放+倒放乒乓无缝循环")
    parser.add_argument("--state", type=str, default=None, help="强制指定输出状态名 (例如 idle)")
    args = parser.parse_args()

    os.makedirs(RAW_DIR, exist_ok=True)
    targets = args.files
    if not targets:
        valid_exts = (".mp4", ".webm", ".mov", ".avi")
        targets = [
            os.path.join(RAW_DIR, fn)
            for fn in sorted(os.listdir(RAW_DIR))
            if fn.lower().endswith(valid_exts) and not fn.lower().endswith("_raw.mp4")
        ]

    if not targets:
        print(f"未在 {RAW_DIR} 中发现待转换视频。")
        return

    for vp in targets:
        convert_video(vp, start_sec=args.start, end_sec=args.end, pingpong=args.pingpong, state_override=args.state)

    print("\n全部视频转换完毕！右键桌面上的龙娘 -> 点击【🔄 热重载视频素材】即可立即生效！")


if __name__ == "__main__":
    main()
