/** 只用成功读到的额度窗口更新状态。空值不代表已恢复。 */
export class QuotaDissolve {
  private fiveHourEmpty = false;
  private weeklyEmpty = false;
  private recalled = false;
  private preview = false;
  private lastTick = 0;
  private hiddenAt = 0;
  private progress = 0;
  active = false;

  private get exhausted() {
    return this.fiveHourEmpty || this.weeklyEmpty;
  }

  get spirit() {
    return this.recalled && this.exhausted;
  }

  update(fiveHour: number | null, weekly: number | null) {
    if (fiveHour !== null) this.fiveHourEmpty = fiveHour === 0;
    if (weekly !== null) this.weeklyEmpty = weekly === 0;
    if (!this.exhausted) this.recalled = false;
  }

  rehearse() {
    if (!this.active) this.preview = true;
  }

  recall() {
    this.recalled = this.exhausted;
    this.preview = false;
  }

  // 正放和倒放共用一个进度，消散中途被唤回也能从当前帧往回播。
  tick(now: number, duration: number, canStart: boolean): number | null {
    const hide = this.exhausted && !this.recalled;
    if (!this.active) {
      if (!canStart || (!hide && !this.preview)) return null;
      this.active = true;
      this.lastTick = now;
      this.hiddenAt = 0;
    }
    const delta = Math.min(100, Math.max(0, now - this.lastTick)) / duration;
    this.lastTick = now;
    if (this.preview && this.hiddenAt && now - this.hiddenAt >= 500) this.preview = false;
    if (hide || this.preview) {
      this.progress = Math.min(1, this.progress + delta);
      if (this.progress === 1 && !this.hiddenAt) this.hiddenAt = now;
    } else {
      this.progress = Math.max(0, this.progress - delta);
      if (this.progress === 0) {
        this.active = false;
        return null;
      }
    }
    return this.progress;
  }
}
