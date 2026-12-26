import { invoke } from "@tauri-apps/api/core";
import { TailHitMap } from "./tailHitMap";

export type PetState =
  | "idle"
  | "humming"
  | "curious"
  | "head-tilt"
  | "sit"
  | "fly"
  | "pat"
  | "tail-touch"
  | "dissolve"
  | "tumble"
  | "happy"
  | "angry"
  | "snack"
  | "thinking"
  | "working"
  | "defensive"
  | "sleep"
  | "dragging"
  | "walk";

export interface SpriteSheetMeta {
  frameWidth: number;
  frameHeight: number;
  frameCount: number;
  cols: number;
  fps: number;
  loop?: boolean;
  frameOrder?: number[];
  drawX?: number;
}

export interface SpriteSheetConfig extends SpriteSheetMeta {
  image: HTMLImageElement;
}

/**
 * 三级高清渲染引擎：
 * 1. 若存在 Veo 视频转出的 <state>.webp 精灵图集 -> 播放丝滑逐帧视频动画；
 * 2. 若某状态暂未制作视频 -> 使用你的 GPT 白龙娘高清抠像定妆立绘 (anchor.webp) + Q弹物理形变与魔法粒子特效；
 * 3. 支持运行时免编译一键热重载新转出的 WebP 动画素材！
 */
export class DragonGirlRenderer {
  readonly tail = new TailHitMap();
  private ctx: CanvasRenderingContext2D;
  private anchorImage: HTMLImageElement | null = null;
  private sprites: Partial<Record<PetState, SpriteSheetConfig>> = {};
  private lastState: PetState | null = null;
  private stateStartSec = 0;
  private dissolveFrame = -1;

  public restartAnimation() {
    this.lastState = null;
  }

  public cycleMs(state: PetState, fallbackMs: number) {
    const sprite = this.sprites[state];
    if (!sprite) return fallbackMs;
    return 1000 * (sprite.frameOrder?.length || sprite.frameCount) / sprite.fps;
  }

  // 独立绘制消散图集，不叠加普通动作的脚底投影、爱心和火焰。
  public renderDissolve(progress: number) {
    const sprite = this.sprites.dissolve;
    if (!sprite) return;
    const frame = Math.floor(progress * sprite.frameCount);
    if (this.dissolveFrame === frame) return;
    this.dissolveFrame = frame;
    const ctx = this.ctx;
    const { width, height } = ctx.canvas;
    ctx.clearRect(0, 0, width, height);
    if (progress >= 1) return;
    const { image, cols, frameWidth, frameHeight } = sprite;
    ctx.drawImage(image, (frame % cols) * frameWidth, Math.floor(frame / cols) * frameHeight,
      frameWidth, frameHeight, 0, 0, width, height);
  }

  public startDissolve() {
    this.dissolveFrame = -1;
    this.tail.clear();
    this.floatingHearts.length = 0;
    this.firePuffs.length = 0;
    this.restartAnimation();
  }
  private floatingHearts: Array<{ x: number; y: number; alpha: number; vy: number }> = [];
  private firePuffs: Array<{ x: number; y: number; r: number; alpha: number; vx: number; vy: number }> = [];

  constructor(canvas: HTMLCanvasElement) {
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas 2D context unavailable");
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "high";
    this.ctx = ctx;
  }

  private async loadImageFromDiskOrUrl(filename: string): Promise<HTMLImageElement | null> {
    try {
      const bytes = await invoke<number[] | null>("load_sprite_bytes", { name: filename });
      if (bytes && bytes.length > 0) {
        const blob = new Blob([new Uint8Array(bytes)], { type: "image/webp" });
        const blobUrl = URL.createObjectURL(blob);
        return await new Promise((resolve) => {
          const img = new Image();
          img.onload = () => resolve(img);
          img.onerror = () => {
            URL.revokeObjectURL(blobUrl);
            resolve(null);
          };
          img.src = blobUrl;
        });
      }
    } catch {
      // Fallback to static URL
    }

    return new Promise((resolve) => {
      const img = new Image();
      img.onload = () => resolve(img);
      img.onerror = () => resolve(null);
      img.src = `/sprites/${filename}?t=${Date.now()}`;
    });
  }

  private async loadMetaFromDiskOrUrl(state: PetState): Promise<SpriteSheetMeta> {
    const fallback: SpriteSheetMeta = {
      frameWidth: 512,
      frameHeight: 512,
      frameCount: 36,
      cols: 6,
      fps: 15,
    };
    try {
      const bytes = await invoke<number[] | null>("load_sprite_bytes", { name: `${state}.json` });
      if (bytes && bytes.length > 0) {
        const txt = new TextDecoder().decode(new Uint8Array(bytes));
        return { ...fallback, ...JSON.parse(txt) };
      }
    } catch {
      // ignore
    }
    try {
      const resp = await fetch(`/sprites/${state}.json?t=${Date.now()}`);
      if (resp.ok) {
        return { ...fallback, ...(await resp.json()) };
      }
    } catch {
      // ignore
    }
    return fallback;
  }

  /** 加载高清抠像定妆立绘 + 所有已转换的 Veo 动作精灵图集 */
  public async reloadAllAssets(states: PetState[]): Promise<number> {
    const anchor = await this.loadImageFromDiskOrUrl("anchor.webp");
    if (anchor) {
      this.anchorImage = anchor;
    }

    let loadedVideos = 0;
    this.sprites = {};
    this.tail.clear();
    for (const st of states) {
      const img = await this.loadImageFromDiskOrUrl(`${st}.webp`);
      if (img) {
        const meta = await this.loadMetaFromDiskOrUrl(st);
        this.sprites[st] = { image: img, ...meta };
        loadedVideos++;
      }
    }
    return loadedVideos;
  }

  public spawnHeart(x = 160, y = 96) {
    for (let i = 0; i < 3; i++) {
      this.floatingHearts.push({
        x: x + (Math.random() - 0.5) * 48,
        y: y + (Math.random() - 0.5) * 18,
        alpha: 1,
        vy: 0.7 + Math.random() * 0.6,
      });
    }
  }

  public spawnPurpleFlame() {
    for (let i = 0; i < 9; i++) {
      this.firePuffs.push({
        x: 132,
        y: 158,
        r: 5 + Math.random() * 7,
        alpha: 0.95,
        vx: -1.3 - Math.random() * 1.8,
        vy: -0.4 + (Math.random() - 0.5) * 1.1,
      });
    }
  }

  public render(state: PetState, tSec: number, cpuLoad: number, facingRight: boolean) {
    const ctx = this.ctx;
    const CW = ctx.canvas.width; // 640
    const CH = ctx.canvas.height; // 640
    ctx.clearRect(0, 0, CW, CH);

    ctx.save();
    // 统一在 320x320 逻辑坐标系下进行 2x 超采样绘制
    ctx.scale(CW / 320, CH / 320);

    // 1. 极柔和的半透明渐变脚底接触阴影（彻底移除手绘水晶金币堆，保持画面纯粹干净）
    if (state === "sit") {
      const grad = ctx.createRadialGradient(158, 204, 4, 158, 204, 44);
      grad.addColorStop(0, "rgba(46, 16, 101, 0.15)");
      grad.addColorStop(1, "rgba(46, 16, 101, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.ellipse(158, 204, 44, 5, 0, 0, Math.PI * 2);
      ctx.fill();
    } else if (state !== "fly" && state !== "dragging" && state !== "walk") {
      const shadowScale = state === "happy" ? 0.78 : 1.0;
      const grad = ctx.createRadialGradient(160, 260, 6, 160, 260, 56 * shadowScale);
      grad.addColorStop(0, "rgba(46, 16, 101, 0.16)");
      grad.addColorStop(1, "rgba(46, 16, 101, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.ellipse(160, 260, 56 * shadowScale, 8.5 * shadowScale, 0, 0, Math.PI * 2);
      ctx.fill();
    }

    // 3. 渲染角色主体（优先播放对应状态真动画；若某新状态图集尚未放入，优先优雅回退到已有真动画，告别生硬静态拉伸）
    const sprite =
      this.sprites[state] ||
      (state === "head-tilt" ? this.sprites.curious || this.sprites.idle : undefined) ||
      (state === "defensive" ? this.sprites["working"] || this.sprites["idle"] : undefined) ||
      (state === "humming" ? this.sprites["idle"] : undefined) ||
      (state === "walk" || state === "dragging" ? this.sprites["fly"] : undefined) ||
      (state === "pat" || state === "happy" ? this.sprites["curious"] || this.sprites["idle"] : undefined) ||
      (state === "tumble" || state === "angry" || state === "snack" || state === "tail-touch" ? this.sprites["idle"] : undefined);
    if (state !== this.lastState) {
      this.lastState = state;
      this.stateStartSec = tSec;
    }

    if (sprite) {
      const elapsed = Math.max(0, tSec - this.stateStartSec);
      const rawFrame = Math.floor(elapsed * sprite.fps);
      const length = sprite.frameOrder?.length || sprite.frameCount;
      const step =
        sprite.loop === false
          ? Math.min(length - 1, rawFrame)
          : rawFrame % length;
      const frameIdx = sprite.frameOrder?.[step] ?? step;
      const col = frameIdx % sprite.cols;
      const row = Math.floor(frameIdx / sprite.cols);
      this.tail.update(state, sprite, frameIdx, facingRight);
      ctx.save();
      if (facingRight) {
        ctx.translate(320, 0);
        ctx.scale(-1, 1);
      }
      ctx.drawImage(
        sprite.image,
        col * sprite.frameWidth,
        row * sprite.frameHeight,
        sprite.frameWidth,
        sprite.frameHeight,
        sprite.drawX ?? 18,
        12,
        284,
        284
      );
      ctx.restore();
    } else {
      this.tail.clear();
      if (this.anchorImage) this.renderAnimatedAnchor(ctx, this.anchorImage, state, tSec, facingRight);
    }

    // 4. 状态叠加魔法特效（思考六边形法阵、工作悬浮全息键盘、偷吃Token金币、睡眠泡泡）
    if (!sprite) {
      this.drawStateOverlays(ctx, state, tSec);
    }

    // 5. 粒子特效（摸头爱心 & 傲娇紫色龙炎）
    this.updateAndDrawParticles(ctx);

    ctx.restore();
  }

  /** 对高清抠像定妆立绘施加 Q 弹呼吸、跳跃、摇摆与拖拽悬挂物理形变 */
  private renderAnimatedAnchor(
    ctx: CanvasRenderingContext2D,
    img: HTMLImageElement,
    state: PetState,
    t: number,
    facingRight: boolean
  ) {
    ctx.save();
    if (facingRight) {
      ctx.translate(320, 0);
      ctx.scale(-1, 1);
    }

    if (state === "dragging") {
      // 以衣领/头顶为悬挂点做钟摆晃动
      const pivotX = 160;
      const pivotY = 82;
      const swing = Math.sin(t * 7.5) * 0.11;
      ctx.translate(pivotX, pivotY);
      ctx.rotate(swing);
      ctx.scale(0.97, 1.03);
      ctx.drawImage(img, 18 - pivotX, 6 - pivotY, 284, 284);
      ctx.restore();
      return;
    }

    // 以脚底中心 (158, 258) 为支点做 Squash & Stretch Q弹呼吸与跳跃
    const footX = 158;
    const footY = 258;
    let scaleX = 1.0;
    let scaleY = 1.0;
    let offsetY = 0;
    let offsetX = 0;
    let tilt = 0;

    switch (state) {
      case "idle":
        scaleY = 1.0 + Math.sin(t * 2.5) * 0.015;
        scaleX = 1.0 - Math.sin(t * 2.5) * 0.009;
        tilt = Math.sin(t * 1.4) * 0.014;
        break;
      case "happy": {
        const jumpPhase = Math.abs(Math.sin(t * 6.5));
        offsetY = -jumpPhase * 13;
        scaleY = 0.96 + jumpPhase * 0.06;
        scaleX = 1.03 - jumpPhase * 0.04;
        tilt = Math.sin(t * 6.5) * 0.035;
        break;
      }
      case "angry":
        offsetX = Math.sin(t * 36) * 2.2;
        scaleX = 1.02 + Math.sin(t * 10) * 0.015;
        scaleY = 0.985;
        break;
      case "thinking":
        tilt = -0.038 + Math.sin(t * 1.8) * 0.012;
        scaleY = 1.0 + Math.sin(t * 2.2) * 0.012;
        break;
      case "working":
        offsetY = -Math.abs(Math.sin(t * 14)) * 2.5;
        scaleY = 1.0 + Math.sin(t * 14) * 0.012;
        break;
      case "snack":
        scaleY = 1.0 + Math.sin(t * 9) * 0.018;
        scaleX = 1.0 - Math.sin(t * 9) * 0.014;
        tilt = Math.sin(t * 4.5) * 0.025;
        break;
      case "sleep":
        scaleY = 0.98 + Math.sin(t * 1.3) * 0.02;
        scaleX = 1.015 - Math.sin(t * 1.3) * 0.012;
        tilt = 0.03;
        break;
      case "walk": {
        const step = Math.abs(Math.sin(t * 8.5));
        offsetY = -step * 8;
        tilt = Math.sin(t * 8.5) * 0.045;
        break;
      }
    }

    ctx.translate(footX + offsetX, footY + offsetY);
    ctx.rotate(tilt);
    ctx.scale(scaleX, scaleY);
    ctx.drawImage(img, 18 - footX, 14 - footY, 284, 284);
    ctx.restore();
  }

  private drawStateOverlays(ctx: CanvasRenderingContext2D, state: PetState, t: number) {
    if (state === "thinking") {
      // 龙角旁旋转的淡紫六边形算力魔法阵 + 星芒微粒
      ctx.save();
      ctx.translate(226, 78);
      ctx.rotate(t * 1.6);
      ctx.strokeStyle = "rgba(168, 85, 247, 0.9)";
      ctx.shadowColor = "#c084fc";
      ctx.shadowBlur = 8;
      ctx.lineWidth = 2;
      ctx.beginPath();
      for (let i = 0; i < 6; i++) {
        const a = (i * Math.PI) / 3;
        const px = Math.cos(a) * 14;
        const py = Math.sin(a) * 14;
        if (i === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }
      ctx.closePath();
      ctx.stroke();
      ctx.restore();
    } else if (state === "working") {
      // 身前悬浮半透明全息紫色键盘 + 跳动代码光点
      ctx.save();
      const hoverY = 204 + Math.sin(t * 5) * 2;
      ctx.fillStyle = "rgba(139, 92, 246, 0.32)";
      ctx.strokeStyle = "rgba(216, 180, 254, 0.95)";
      ctx.shadowColor = "#a855f7";
      ctx.shadowBlur = 10;
      ctx.lineWidth = 1.6;
      ctx.beginPath();
      if (typeof ctx.roundRect === "function") ctx.roundRect(114, hoverY, 86, 16, 5);
      else ctx.rect(114, hoverY, 86, 16);
      ctx.fill();
      ctx.stroke();

      // 闪烁按键高光
      for (let i = 0; i < 5; i++) {
        const active = Math.floor(t * 16) % 5 === i;
        ctx.fillStyle = active ? "#fae8ff" : "rgba(233, 213, 255, 0.45)";
        ctx.fillRect(122 + i * 15, hoverY + 5, 9, 6);
      }
      ctx.restore();
    } else if (state === "snack") {
      // 身前悬浮发光金色 TOKEN 硬币
      ctx.save();
      const cy = 188 + Math.sin(t * 8) * 2.5;
      ctx.shadowColor = "#fbbf24";
      ctx.shadowBlur = 8;
      ctx.fillStyle = "#fbbf24";
      ctx.strokeStyle = "#92400e";
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(154, cy, 13, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();

      ctx.shadowBlur = 0;
      ctx.fillStyle = "#78350f";
      ctx.font = "bold 7.5px sans-serif";
      ctx.textAlign = "center";
      ctx.fillText("TOKEN", 154, cy + 2.5);
      ctx.restore();
    } else if (state === "sleep") {
      // 淡紫色呼吸睡眠泡泡与 zZZ
      ctx.save();
      const r = 5.5 + Math.sin(t * 2.2) * 2.8;
      ctx.fillStyle = "rgba(216, 180, 254, 0.52)";
      ctx.strokeStyle = "#8b5cf6";
      ctx.lineWidth = 1.4;
      ctx.beginPath();
      ctx.arc(136, 148, r, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();

      ctx.fillStyle = "#7e22ce";
      ctx.font = "bold 12px sans-serif";
      ctx.fillText("zZ", 206, 96 + Math.sin(t * 2) * 4);
      ctx.restore();
    }
  }

  private drawDragonTreasury(
    ctx: CanvasRenderingContext2D,
    x: number,
    y: number,
    t: number,
    cpuLoad: number
  ) {
    const glow = 0.55 + 0.35 * Math.sin(t * 3.5);
    const gemCount = cpuLoad > 60 ? 4 : cpuLoad > 25 ? 3 : 2;

    for (let i = 0; i < 4; i++) {
      ctx.fillStyle = i % 2 === 0 ? "#fbbf24" : "#f59e0b";
      ctx.strokeStyle = "#78350f";
      ctx.lineWidth = 1.4;
      ctx.beginPath();
      ctx.ellipse(x + (i - 1.5) * 8, y + 4 - (i % 2) * 2.5, 7, 4, 0, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }

    const offsets = [
      { dx: -5, dy: -5, h: 15, rot: -0.24 },
      { dx: 3, dy: -7, h: 19, rot: 0.08 },
      { dx: 10, dy: -4, h: 13, rot: 0.3 },
      { dx: -12, dy: -2, h: 11, rot: -0.42 },
    ];
    for (let i = 0; i < gemCount; i++) {
      const g = offsets[i];
      ctx.save();
      ctx.translate(x + g.dx, y + g.dy);
      ctx.rotate(g.rot);
      const grad = ctx.createLinearGradient(0, -g.h, 0, 4);
      grad.addColorStop(0, `rgba(243, 232, 255, ${0.9 + glow * 0.1})`);
      grad.addColorStop(0.5, "#a855f7");
      grad.addColorStop(1, "#581c87");
      ctx.fillStyle = grad;
      ctx.strokeStyle = "#3b0764";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(0, -g.h);
      ctx.lineTo(5.2, -g.h + 5.5);
      ctx.lineTo(4.4, 4);
      ctx.lineTo(-4.4, 4);
      ctx.lineTo(-5.2, -g.h + 5.5);
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }
  }

  private updateAndDrawParticles(ctx: CanvasRenderingContext2D) {
    for (let i = this.floatingHearts.length - 1; i >= 0; i--) {
      const h = this.floatingHearts[i];
      h.y -= h.vy;
      h.alpha -= 0.016;
      if (h.alpha <= 0) {
        this.floatingHearts.splice(i, 1);
        continue;
      }
      ctx.save();
      ctx.globalAlpha = h.alpha;
      ctx.fillStyle = "#ec4899";
      ctx.font = "15px sans-serif";
      ctx.fillText("♥", h.x, h.y);
      ctx.restore();
    }

    for (let i = this.firePuffs.length - 1; i >= 0; i--) {
      const p = this.firePuffs[i];
      p.x += p.vx;
      p.y += p.vy;
      p.r *= 0.97;
      p.alpha -= 0.025;
      if (p.alpha <= 0) {
        this.firePuffs.splice(i, 1);
        continue;
      }
      ctx.save();
      ctx.globalAlpha = p.alpha;
      const g = ctx.createRadialGradient(p.x, p.y, 1, p.x, p.y, p.r);
      g.addColorStop(0, "#fae8ff");
      g.addColorStop(0.5, "#c084fc");
      g.addColorStop(1, "rgba(107, 33, 168, 0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(p.x, p.y, p.r, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
  }
}
