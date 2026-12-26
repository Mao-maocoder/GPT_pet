import type { PetState, SpriteSheetConfig } from "./dragonRenderer";

const LEFT = 196;
const TOP = 132;
const WIDTH = 108;
const HEIGHT = 144;
type Rect = { x: number; y: number; w: number; h: number };
type HitMap = { mask: Uint8Array; regions: Rect[] };

// 320 × 320 画布里的尾巴活动范围。靠近身体时避开手、裙摆和翼尖。
function inTailArea(state: PetState, x: number, y: number) {
  if (state === "sit") return (x >= 237 && y >= 161) || (x >= 216 && y >= 200);
  if (state === "fly" || state === "walk") {
    return (x >= 246 && y >= 155) || (x >= 222 && y >= 201);
  }
  if (state === "defensive") return y < 217 && ((x >= 238 && y >= 174) || (x >= 220 && y >= 197));
  if (state === "tumble") return x >= 234 && y >= 206;
  return x >= 238 || (x >= 220 && y >= 190) || (x >= 200 && y >= 211);
}

export class TailHitMap {
  private readonly ctx: CanvasRenderingContext2D;
  private readonly cache = new Map<string, HitMap>();
  private current?: HitMap;
  private mirrored = false;

  constructor() {
    const canvas = document.createElement("canvas");
    canvas.width = WIDTH;
    canvas.height = HEIGHT;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("无法创建尾巴点击检测画布");
    this.ctx = ctx;
  }

  clear() {
    this.current = undefined;
    this.cache.clear();
  }

  get regions() {
    return this.current?.regions;
  }

  contains(x: number, y: number) {
    const col = Math.floor(this.mirrored ? 320 - x : x) - LEFT;
    const row = Math.floor(y) - TOP;
    return col >= 0 && col < WIDTH && row >= 0 && row < HEIGHT &&
      this.current?.mask[row * WIDTH + col] === 1;
  }

  update(state: PetState, sprite: SpriteSheetConfig, frame: number, mirrored: boolean) {
    if (state === "tail-touch" || state === "dragging") {
      this.current = undefined;
      return;
    }
    this.mirrored = mirrored;
    const key = state + ":" + frame + ":" + mirrored;
    this.current = this.cache.get(key);
    if (this.current) return;

    // 只在每个姿势首次显示时采样图集，不读主画布上的阴影和粒子。
    const { image, cols, frameWidth, frameHeight } = sprite;
    const ctx = this.ctx;
    ctx.clearRect(0, 0, WIDTH, HEIGHT);
    ctx.drawImage(image, (frame % cols) * frameWidth, Math.floor(frame / cols) * frameHeight,
      frameWidth, frameHeight, (sprite.drawX ?? 18) - LEFT, 12 - TOP, 284, 284);
    const pixels = ctx.getImageData(0, 0, WIDTH, HEIGHT).data;
    const mask = new Uint8Array(WIDTH * HEIGHT);
    const regions: Rect[] = [];
    // 每四行合并一个窄条给原生鼠标穿透检测。实际点击仍按当前帧逐像素判断。
    for (let row = 0; row < HEIGHT; row += 4) {
      let min = WIDTH;
      let max = -1;
      for (let y = row; y < row + 4; y++) {
        for (let x = 0; x < WIDTH; x++) {
          const i = y * WIDTH + x;
          const p = i * 4;
          if (pixels[p + 3] < 96 || !inTailArea(state, LEFT + x, TOP + y)) continue;
          // 环绕的蓝色护盾也会穿过尾巴区域。
          if (state === "defensive" && (pixels[p] < 165 || pixels[p + 1] > pixels[p] + 8)) continue;
          mask[i] = 1;
          min = Math.min(min, x);
          max = Math.max(max, x);
        }
      }
      if (max >= min) {
        const x = mirrored ? 320 - LEFT - max - 1 : LEFT + min;
        regions.push({ x: x - 1, y: TOP + row - 1, w: max - min + 3, h: 6 });
      }
    }
    this.current = { mask, regions };
    this.cache.set(key, this.current);
  }
}
