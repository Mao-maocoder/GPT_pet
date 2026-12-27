import { labels as t, chooseLanguage, languages, selection, parsePack, describeError, type Messages } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { currentMonitor, getCurrentWindow, PhysicalPosition } from "@tauri-apps/api/window";
import { DragonGirlRenderer, PetState } from "./dragonRenderer";
import { QuotaDissolve } from "./quotaDissolve";

interface HitRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface TelemetryPayload {
  cpu: number;
  ram: number;
}

interface AgentStatePayload {
  state?: PetState;
  text?: string;
  quota?: string;
  duration_ms?: number;
}

interface QuotaWindowInfo {
  remaining_percent: number;
  resets_at_unix?: number | null;
}

interface CodexQuotaSnapshot {
  ok: boolean;
  five_hour?: QuotaWindowInfo | null;
  weekly?: QuotaWindowInfo | null;
  updated_at_unix: number;
  error?: string | null;
}

interface CodexActivityPayload {
  phase: "idle" | "thinking" | "working" | "defensive" | "waiting" | "done";
  count: number;
  linked: boolean;
  port_error: boolean;
}

interface PerchTarget {
  hwnd: number;
  title: string;
  left: number;
  top: number;
  right: number;
  bottom: number;
  perch_center_x: number;
}

type PerchMode = "ground" | "flying_to_window" | "perched" | "flying_home";

/** 龙娘坐姿手掌与裙摆落座线在 340x430 逻辑窗口中的精确 Y 坐标 (canvas top 76 + 204) */
const SEAT_LOGICAL_Y = 280;
const HALF_PET_LOGICAL_W = 170;

const appWindow = getCurrentWindow();
const canvas = document.getElementById("pet-canvas") as HTMLCanvasElement;
const bubbleEl = document.getElementById("speech-bubble") as HTMLDivElement;
const bubbleTextEl = document.getElementById("bubble-text") as HTMLDivElement;
const cloudSvgEl = document.getElementById("cloud-svg") as unknown as SVGSVGElement;
const cloudShadowGroupEl = document.getElementById("cloud-shadow-group") as unknown as SVGGElement;
const cloudPathEl = document.getElementById("cloud-path") as unknown as SVGPathElement;
const cloudDot1El = document.getElementById("cloud-dot-1") as unknown as SVGCircleElement;
const cloudDot2El = document.getElementById("cloud-dot-2") as unknown as SVGCircleElement;
const statusPillEl = document.getElementById("status-pill") as HTMLDivElement;
const telemetryTextEl = document.getElementById("telemetry-text") as HTMLSpanElement;
const quotaBarEl = document.getElementById("quota-bar") as HTMLDivElement;
const menuQuotaTextEl = document.getElementById("menu-quota-text") as HTMLSpanElement;
const affectionValEl = document.getElementById("affection-val") as HTMLElement;
const contextMenuEl = document.getElementById("context-menu") as HTMLDivElement;
let menuId = 0;
let menuAnchor: [number, number] | null = null;
const codexPanel = document.getElementById("codex-panel")!;
const codexDetail = document.getElementById("codex-detail")!;
const codexStatus = document.getElementById("codex-status")!;
const installBtn = document.getElementById("codex-install") as HTMLButtonElement;
const perchBtnEl = contextMenuEl.querySelector('button[data-action="perch"]') as HTMLButtonElement;
const roamBtnEl = contextMenuEl.querySelector('button[data-action="roam"]') as HTMLButtonElement;

const renderer = new DragonGirlRenderer(canvas);
const dissolve = new QuotaDissolve();

const ALL_STATES: PetState[] = [
  "idle",
  "defensive",
  "dissolve",
  "tail-touch",
  "humming",
  "curious",
  "head-tilt",
  "sit",
  "fly",
  "pat",
  "tumble",
  "happy",
  "angry",
  "snack",
  "thinking",
  "working",
  "sleep",
  "dragging",
  "walk",
];
renderer.reloadAllAssets(ALL_STATES);

let currentState: PetState = "idle";
let stateLockUntil = 0;
let stateRecoverTimer: number | null = null;
let affection = Number(localStorage.getItem("dragon_affection") || "15");
let cpuLoad = 12;
let ramLoad = 40;
let facingRight = false;
let isDragging = false;
let bubbleTimer: number | null = null;
let pomodoroRemainingSec = 0;

// ===== 头顶悬停摸头状态 =====
let isHeadHovered = false;
let headPatLeaveTimer: number | null = null;
let lastPatHeartMs = 0;
let lastHighLoadBubbleMs = 0;
let pillTimer: number | null = null;
let transientPillText: string | null = null;

// ===== GPT / Codex 实时额度缓存与智能播报基准 =====
let latestQuota: CodexQuotaSnapshot | null = null;
let hasAnnouncedInitialQuota = false;
let lastAnnounced5h: number | null = null;
let lastAnnouncedWeek: number | null = null;
let lastLowQuotaAlertMs = 0;
let manualQuotaPending = false;
let isCodexExecuting = false;
let codex: CodexActivityPayload = { phase: "idle", count: 0, linked: false, port_error: false };
function codexLabel(phase: CodexActivityPayload["phase"]) {
  return {
    thinking: "💭 Codex · " + t.thinkStatus, working: "⌨️ Codex · " + t.editStatus,
    defensive: "🛡️ Codex · " + t.runStatus, waiting: "💬 Codex · " + t.headTilt, idle: "", done: "",
  }[phase];
}
function defaultPose(): PetState {
  if (codex.phase === "waiting") return "head-tilt";
  if (codex.phase === "done") return "idle";
  return codex.phase;
}
// 日常待机安静间隔：绝大多数时间安静站着眨眼，每隔 2.5 ~ 5 分钟才随机触发一次小动作
let nextIdleActionAtMs = performance.now() + 150000 + Math.random() * 150000;

function scheduleNextIdleAction() {
  nextIdleActionAtMs = performance.now() + 150000 + Math.random() * 150000;
}

// ===== 50Hz 全屏二维随机航点丝滑飞行漫游状态 =====
let roamEnabled = false;
let roamDir = -1;
let roamFloatX = 0;
let roamFloatY = 0;
let roamScale = 1;
let roamMinX = 20;
let roamMaxX = 1400;
let roamMinY = 30;
let roamMaxY = 650;
let roamWpX = 400;
let roamWpY = 300;
let roamSpeed = 100;
let roamWaveSeed = 0;
let lastRoamStepMs = 0;
let roamPauseUntilMs = 0;
let roamDecisionBusy = false;

// ===== 飞行与窗口顶边落座状态 =====
let perchMode: PerchMode = "ground";
let homePos: { x: number; y: number } | null = null;
let perchedHwnd: number | null = null;
let perchedRelLeft = 0;
let perchedUntilMs = 0;
let lastTrackedWinPos = { x: 0, y: 0 };

interface FlightPlan {
  startX: number;
  startY: number;
  endX: number;
  endY: number;
  startMs: number;
  durationMs: number;
  onArrive: () => void;
}
let activeFlight: FlightPlan | null = null;

affectionValEl.textContent = String(affection);

/** 严格互斥：云朵气泡显示期间隐藏下方状态条，待气泡消失后再自动显现状态条 */
function syncStatusPill() {
  if (dissolve.active || !bubbleEl.classList.contains("hidden")) {
    statusPillEl.classList.add("hidden");
    return;
  }

  let activeText: string | null = null;
  if (codex.phase === "waiting") {
    activeText = codexLabel("waiting");
  } else if (transientPillText) {
    activeText = transientPillText;
  } else if (pomodoroRemainingSec > 0) {
    const m = String(Math.floor(pomodoroRemainingSec / 60)).padStart(2, "0");
    const s = String(pomodoroRemainingSec % 60).padStart(2, "0");
    activeText = `🍅 ${t.focus} ${m}:${s}`;
  } else if (isCodexExecuting) {
    activeText = codexLabel(codex.phase) + (codex.count > 1 ? " × " + codex.count : "");
  }

  if (activeText) {
    statusPillEl.textContent = activeText;
    statusPillEl.classList.remove("hidden");
  } else {
    statusPillEl.classList.add("hidden");
  }
}

function flashStatusPill(text: string, durationMs = 2800) {
  transientPillText = text;
  syncStatusPill();
  syncHitRegions();
  if (pillTimer) window.clearTimeout(pillTimer);
  pillTimer = window.setTimeout(() => {
    transientPillText = null;
    syncStatusPill();
    syncHitRegions();
  }, durationMs);
}

function updateMenuLabels() {
  if (perchBtnEl) {
    perchBtnEl.textContent =
      perchMode === "perched" || perchMode === "flying_to_window"
        ? "🛬 " + t.home
        : "🪟 " + t.perch;
  }
  if (roamBtnEl) {
    roamBtnEl.textContent = roamEnabled ? "🛑 " + t.stopRoam : "🪽 " + t.roam;
  }
}

/** 动态生成圆润蓬松的 10 瓣卡通椭圆云朵 SVG 路径 + 两个漫画小圆泡尾巴 */
function updateCloudBubbleSvg() {
  const w = Math.max(128, bubbleEl.offsetWidth);
  const h = Math.max(48, bubbleEl.offsetHeight);
  cloudSvgEl.setAttribute("viewBox", `0 0 ${w} ${h}`);

  const cx = w / 2;
  const cy = h / 2;
  const rx = Math.max(46, w / 2 - 11);
  const ry = Math.max(18, h / 2 - 9);
  const N = 10;

  const pts: Array<{ x: number; y: number }> = [];
  for (let i = 0; i < N; i++) {
    const th = (2 * Math.PI * (i + 0.5)) / N;
    const ct = Math.cos(th);
    const st = Math.sin(th);
    const x = cx + rx * Math.sign(ct) * Math.pow(Math.abs(ct), 0.78);
    const y = cy + ry * Math.sign(st) * Math.pow(Math.abs(st), 0.78);
    pts.push({ x, y });
  }

  let d = `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`;
  for (let i = 0; i < N; i++) {
    const p1 = pts[i];
    const p2 = pts[(i + 1) % N];
    const chord = Math.hypot(p2.x - p1.x, p2.y - p1.y);
    const rArc = (chord * 0.58).toFixed(1);
    d += ` A ${rArc} ${rArc} 0 0 1 ${p2.x.toFixed(1)} ${p2.y.toFixed(1)}`;
  }
  d += " Z";

  cloudPathEl.setAttribute("d", d);

  const isLow = bubbleEl.classList.contains("bubble-low");
  const d1x = cx - 8;
  const d1y = isLow ? -6 : h + 5;
  const d2x = cx + 2;
  const d2y = isLow ? -16 : h + 15;

  cloudDot1El.setAttribute("cx", String(d1x));
  cloudDot1El.setAttribute("cy", String(d1y));
  cloudDot1El.setAttribute("r", "5.5");

  cloudDot2El.setAttribute("cx", String(d2x));
  cloudDot2El.setAttribute("cy", String(d2y));
  cloudDot2El.setAttribute("r", "3.6");

  cloudShadowGroupEl.innerHTML = `
    <path d="${d}" transform="translate(0, 4)" fill="rgba(70, 50, 93, 0.16)" stroke="none" />
    <circle cx="${d1x}" cy="${d1y + 3}" r="5.5" fill="rgba(70, 50, 93, 0.16)" />
    <circle cx="${d2x}" cy="${d2y + 3}" r="3.6" fill="rgba(70, 50, 93, 0.16)" />
  `;
}

function hideBubble() {
  if (bubbleTimer) {
    window.clearTimeout(bubbleTimer);
    bubbleTimer = null;
  }
  bubbleEl.classList.add("hidden");
  syncStatusPill();
  syncHitRegions();
}

function showBubble(text: string, durationMs = 5000, manual = false) {
  if (dissolve.active && !manual) return;
  bubbleTextEl.textContent = text;
  bubbleEl.classList.remove("hidden");
  syncStatusPill();
  requestAnimationFrame(() => {
    updateCloudBubbleSvg();
    syncHitRegions();
  });
  if (bubbleTimer) window.clearTimeout(bubbleTimer);
  if (durationMs > 0) {
    bubbleTimer = window.setTimeout(() => {
      bubbleTimer = null;
      bubbleEl.classList.add("hidden");
      syncStatusPill();
      syncHitRegions();
    }, durationMs);
  } else {
    bubbleTimer = null;
  }
}

function setPetState(next: PetState, lockMs = 0) {
  if (stateRecoverTimer !== null) {
    window.clearTimeout(stateRecoverTimer);
    stateRecoverTimer = null;
  }
  if (currentState !== next || next === "tumble" || next === "angry") {
    renderer.restartAnimation();
  }
  currentState = next;
  stateLockUntil = performance.now() + lockMs;
  if (lockMs > 0) {
    if (next !== "idle" && next !== "fly" && next !== "sit" && next !== "dragging") {
      stateRecoverTimer = window.setTimeout(() => {
        stateRecoverTimer = null;
        if (isDragging || currentState !== next) return;
        if (next === "tail-touch" && perchMode === "perched") {
          currentState = "sit";
        } else if (perchMode === "ground" && !roamEnabled) {
          currentState = defaultPose();
        }
      }, lockMs);
    }
  }
}

function addAffection(delta: number) {
  affection = Math.max(0, affection + delta);
  affectionValEl.textContent = String(affection);
  localStorage.setItem("dragon_affection", String(affection));
}

let syncedTailRegions: HitRect[] | undefined;
function syncHitRegions() {
  if (dissolve.active) {
    syncedTailRegions = undefined;
    invoke("update_hit_regions", { regions: [], dragging: false, menu: null })
      .catch((err) => console.error("设置消散期间鼠标穿透失败", err));
    return;
  }
  const rects: HitRect[] =
    perchMode === "perched"
      ? [{ x: 96, y: 122, w: 148, h: 248 }]
      : [
          { x: 92, y: 126, w: 156, h: 246 },
          { x: 75, y: 270, w: 173, h: 98 },
        ];

  syncedTailRegions = renderer.tail.regions;
  if (syncedTailRegions) {
    const { left, top } = canvas.getBoundingClientRect();
    for (const r of syncedTailRegions) {
      rects.push({ ...r, x: left + r.x, y: top + r.y });
    }
  }

  let menu = null;
  for (const el of [bubbleEl, contextMenuEl, codexPanel, languagePanel, statusPillEl]) {
    if (!el.classList.contains("hidden")) {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) {
        const bounds = { x: r.left, y: r.top, w: r.width, h: r.height };
        rects.push(bounds);
        if (el === contextMenuEl) menu = { id: menuId, bounds, anchor: menuAnchor };
      }
    }
  }

  // 按住尾巴到松手期间，即使尾巴已经摆走，也要接住这次 mouseup。
  invoke("update_hit_regions", { regions: rects, dragging: isDragging || !!mouseDownPos, menu })
    .catch((err) => console.error("同步桌宠点击区域失败", err));
}

function updateRoamBounds(mon: Awaited<ReturnType<typeof currentMonitor>>, scale: number) {
  roamScale = scale;
  const area = mon?.workArea;
  roamMinX = area ? area.position.x + Math.round(16 * scale) : 20;
  roamMaxX = area ? Math.max(roamMinX, area.position.x + area.size.width - Math.round(356 * scale)) : 1350;
  roamMinY = area ? area.position.y + Math.round(20 * scale) : 24;
  roamMaxY = area ? Math.max(roamMinY, area.position.y + area.size.height - Math.round(450 * scale)) : 640;
}

function pickNextRoamWaypoint(fromX: number, fromY: number) {
  const spanX = roamMaxX - roamMinX;
  const spanY = roamMaxY - roamMinY;
  let nx = roamMinX + Math.random() * spanX;
  let ny = roamMinY + Math.random() * spanY;
  // 保证下一航点有足够飞行距离，涵盖斜飞、高空掠过、俯冲滑翔等丰富随机路线
  for (let tries = 0; tries < 6; tries++) {
    if (Math.hypot(nx - fromX, ny - fromY) >= 200 * roamScale) break;
    nx = roamMinX + Math.random() * spanX;
    ny = roamMinY + Math.random() * spanY;
  }
  roamWpX = nx;
  roamWpY = ny;
  roamSpeed = (84 + Math.random() * 46) * roamScale; // 随机巡航速度 84~130 px/s
  roamWaveSeed = Math.random() * Math.PI * 2;
  if (Math.abs(roamWpX - fromX) > 18) {
    roamDir = roamWpX > fromX ? 1 : -1;
    facingRight = roamDir > 0;
  }
}

// ===== 启停全屏随机路线扑翼飞行漫游 =====
async function toggleFlyingRoam(enable?: boolean) {
  const next = enable !== undefined ? enable : !roamEnabled;
  if (next) {
    const pos = await appWindow.outerPosition();
    const mon = await currentMonitor();
    const scale = await appWindow.scaleFactor();
    updateRoamBounds(mon, scale);

    roamFloatX = Math.max(roamMinX, Math.min(roamMaxX, pos.x));
    roamFloatY = Math.max(roamMinY, Math.min(roamMaxY, pos.y));
    roamPauseUntilMs = 0;
    roamEnabled = true;
    pickNextRoamWaypoint(roamFloatX, roamFloatY);

    if (perchMode !== "ground") {
      await flyBackHome();
    } else {
      currentState = "fly";
      lastRoamStepMs = performance.now();
    }
    updateMenuLabels();
  } else {
    roamEnabled = false;
    roamPauseUntilMs = 0;
    facingRight = false;
    if (perchMode === "ground") {
      currentState = defaultPose();
    }
    updateMenuLabels();
  }
}

// ===== 飞向窗口顶边 & 飞回桌面核心方法 =====
async function computePerchLanding(target: PerchTarget) {
  const scale = await appWindow.scaleFactor();
  const seatOffsetPx = Math.round(SEAT_LOGICAL_Y * scale);
  const halfPetW = Math.round(HALF_PET_LOGICAL_W * scale);
  const centerX = target.perch_center_x;
  const winX = centerX - halfPetW;
  const winY = target.top - seatOffsetPx;
  return { winX, winY, relCenterX: centerX - target.left };
}

async function tryFlyToWindow(manualTrigger = false, keepRoaming = false): Promise<boolean> {
  if (isDragging || perchMode !== "ground") return false;
  const target = await invoke<PerchTarget | null>("find_perch_window").catch(() => null);
  if (!target) {
    if (manualTrigger) {
      flashStatusPill(t.noSpace, 2800);
    }
    return false;
  }

  const curPos = await appWindow.outerPosition();
  if (!roamEnabled) {
    homePos = { x: curPos.x, y: curPos.y };
  }
  const { winX, winY, relCenterX } = await computePerchLanding(target);
  if (dissolve.active || isDragging || perchMode !== "ground" || (isCodexExecuting && !manualTrigger)) return false;

  if (!keepRoaming && manualTrigger) {
    roamEnabled = false;
  }
  roamPauseUntilMs = 0;
  perchMode = "flying_to_window";
  updateMenuLabels();
  currentState = "fly";
  facingRight = winX > curPos.x;
  syncHitRegions();

  const dist = Math.hypot(winX - curPos.x, winY - curPos.y);
  const durationMs = Math.min(1850, Math.max(850, dist * 1.45));

  activeFlight = {
    startX: curPos.x,
    startY: curPos.y,
    endX: winX,
    endY: winY,
    startMs: performance.now(),
    durationMs,
    onArrive: () => {
      perchMode = "perched";
      perchedHwnd = target.hwnd;
      perchedRelLeft = relCenterX;
      // 若处于飞行漫游模式，在窗口上悠闲晃腿 15~22 秒后自动起飞继续漫游！
      perchedUntilMs =
        performance.now() + (roamEnabled ? 15000 + Math.random() * 7000 : 42000);
      lastTrackedWinPos = { x: winX, y: winY };
      facingRight = false;
      currentState = "sit";
      bubbleEl.classList.toggle("bubble-low", winY < 8);
      if (!bubbleEl.classList.contains("hidden")) updateCloudBubbleSvg();
      updateMenuLabels();
      syncHitRegions();
    },
  };
  return true;
}

async function flyBackHome() {
  if (perchMode === "ground" || perchMode === "flying_home") return;
  perchedHwnd = null;
  const curPos = await appWindow.outerPosition();
  const mon = await currentMonitor();
  const scale = await appWindow.scaleFactor();

  let dest: { x: number; y: number };
  if (roamEnabled) {
    // 漫游模式下：从窗口起飞直接飞向屏幕上的下一个随机二维航点！
    updateRoamBounds(mon, scale);
    pickNextRoamWaypoint(curPos.x, curPos.y);
    dest = { x: Math.round(roamWpX), y: Math.round(roamWpY) };
  } else if (homePos) {
    dest = homePos;
  } else {
    dest = mon
      ? {
          x: mon.workArea.position.x + mon.workArea.size.width - Math.round(380 * scale),
          y: mon.workArea.position.y + mon.workArea.size.height - Math.round(450 * scale),
        }
      : { x: curPos.x, y: curPos.y + 200 };
  }

  perchMode = "flying_home";
  updateMenuLabels();
  currentState = "fly";
  facingRight = dest.x > curPos.x;

  const dist = Math.hypot(dest.x - curPos.x, dest.y - curPos.y);
  const durationMs = Math.min(1750, Math.max(800, dist * 1.4));

  activeFlight = {
    startX: curPos.x,
    startY: curPos.y,
    endX: dest.x,
    endY: dest.y,
    startMs: performance.now(),
    durationMs,
    onArrive: () => {
      perchMode = "ground";
      bubbleEl.classList.remove("bubble-low");
      if (!bubbleEl.classList.contains("hidden")) updateCloudBubbleSvg();
      if (roamEnabled) {
        // 到达该航点后立即抽取下一个随机二维目标点无缝继续自由飞行！
        roamFloatX = dest.x;
        roamFloatY = dest.y;
        pickNextRoamWaypoint(roamFloatX, roamFloatY);
        lastRoamStepMs = performance.now();
        currentState = "fly";
      } else {
        facingRight = false;
        currentState = defaultPose();
      }
      updateMenuLabels();
      syncHitRegions();
    },
  };
}

let trackingPerch = false;
window.setInterval(async () => {
  if (trackingPerch || dissolve.active || perchMode !== "perched" || perchedHwnd === null || isDragging) return;
  const hwnd = perchedHwnd;
  trackingPerch = true;
  const info = await invoke<PerchTarget | null>("inspect_perch_window", {
    hwnd, relCenterX: perchedRelLeft,
  }).catch((error) => {
    console.error("检查落座窗口失败", error);
    return null;
  }).finally(() => { trackingPerch = false; });
  if (hwnd !== perchedHwnd || isDragging || dissolve.active) return;

  if (!info) {
    flyBackHome();
    return;
  }

  const scale = await appWindow.scaleFactor();
  const seatOffsetPx = Math.round(SEAT_LOGICAL_Y * scale);
  const halfPetW = Math.round(HALF_PET_LOGICAL_W * scale);
  if (hwnd !== perchedHwnd || isDragging || dissolve.active) return;
  const nextX = info.perch_center_x - halfPetW;
  const nextY = info.top - seatOffsetPx;
  const wasLow = bubbleEl.classList.contains("bubble-low");
  const nowLow = nextY < 8;
  if (wasLow !== nowLow) {
    bubbleEl.classList.toggle("bubble-low", nowLow);
    if (!bubbleEl.classList.contains("hidden")) updateCloudBubbleSvg();
  }

  if (Math.abs(nextX - lastTrackedWinPos.x) >= 1 || Math.abs(nextY - lastTrackedWinPos.y) >= 1) {
    lastTrackedWinPos = { x: nextX, y: nextY };
    await appWindow.setPosition(new PhysicalPosition(nextX, nextY)).catch(() => {});
  }
}, 45);

// ===== 鼠标交互：头顶悬停自动摸头 (pat) + 点击身子推倒跌坐 (tumble) + 按住拖拽起飞 =====
let mouseDownPos: { x: number; y: number; tail: boolean } | null = null;
let longPressGrabTimer: number | null = null;

function clearLongPressTimer() {
  if (longPressGrabTimer !== null) {
    window.clearTimeout(longPressGrabTimer);
    longPressGrabTimer = null;
  }
}

async function beginGrabDrag() {
  if (isDragging) return;
  clearLongPressTimer();
  mouseDownPos = null;
  isDragging = true;
  isHeadHovered = false;
  activeFlight = null;
  perchedHwnd = null;
  roamEnabled = false;
  perchMode = "ground";
  bubbleEl.classList.remove("bubble-low");
  updateMenuLabels();
  // 长按与拖拽全过程：持续播放被揪起悬空扑腾 (dragging)！
  setPetState("dragging", 120000);
  syncHitRegions();
  try {
    const landed = await invoke<[number, number] | null>("run_pet_drag");
    if (landed) {
      homePos = { x: landed[0], y: landed[1] };
    } else {
      const pos = await appWindow.outerPosition();
      homePos = { x: pos.x, y: pos.y };
    }
  } finally {
    isDragging = false;
    isHeadHovered = false;
    mouseDownPos = null;
    // 只有物理松开鼠标左键放下来的那一刻：才触发双手叉腰气鼓鼓跺脚 (angry)！
    setPetState("angry", 1900);
    syncHitRegions();
  }
}

function isInsideHeadZone(localX: number, localY: number): boolean {
  // 画布 320x320 内：龙角与脑袋区域 y ∈ [42, 152], x ∈ [88, 232]
  return localX >= 88 && localX <= 232 && localY >= 42 && localY < 152;
}

function isInsideBodyZone(localX: number, localY: number): boolean {
  // 画布 320x320 内：脖子以下的身子区域 y ∈ [152, 276], x ∈ [82, 245]
  return localX >= 82 && localX <= 245 && localY >= 152 && localY <= 276;
}

canvas.addEventListener("mousedown", (e) => {
  if (dissolve.active || e.button !== 0 || (e.ctrlKey && navigator.platform.startsWith("Mac"))) return;
  codexPanel.classList.add("hidden");
  languagePanel.classList.add("hidden");
  contextMenuEl.classList.add("hidden");
  const rect = canvas.getBoundingClientRect();
  const tail = !activeFlight && renderer.tail.contains(e.clientX - rect.left, e.clientY - rect.top);
  mouseDownPos = { x: e.clientX, y: e.clientY, tail };
  syncHitRegions();
  clearLongPressTimer();
  // 原地长按满 170ms（即便还没移动鼠标）也立即把她抓起来悬空扑腾！
  longPressGrabTimer = window.setTimeout(() => {
    longPressGrabTimer = null;
    if (mouseDownPos && !isDragging) {
      beginGrabDrag();
    }
  }, 170);
});

canvas.addEventListener("mouseleave", () => {
  if (isHeadHovered) {
    isHeadHovered = false;
    canvas.style.cursor = "grab";
    if (headPatLeaveTimer) window.clearTimeout(headPatLeaveTimer);
    headPatLeaveTimer = window.setTimeout(() => {
      if (!isDragging && perchMode === "ground" && !roamEnabled && currentState === "pat") {
        currentState = defaultPose();
      }
    }, 550);
  }
});

window.addEventListener("mousemove", async (e) => {
  if (dissolve.active) return;
  // 1. 按住左键移动超过 5px -> 立即进入拎起悬空拖拽 (dragging)
  if (mouseDownPos && !isDragging) {
    const dist = Math.hypot(e.clientX - mouseDownPos.x, e.clientY - mouseDownPos.y);
    if (dist > 5) {
      beginGrabDrag();
      return;
    }
  }

  // 2. 鼠标放在脑袋位置 -> 自动触发温柔摸头 (pat)！
  if (!isDragging && !mouseDownPos && perchMode === "ground" && !roamEnabled) {
    const rect = canvas.getBoundingClientRect();
    const lx = e.clientX - rect.left;
    const ly = e.clientY - rect.top;

    if (isInsideHeadZone(lx, ly)) {
      // 推倒跌坐、落地叉腰跺脚、专注思考/敲码及 Codex 防御式编程执行期间不触发摸头与冒爱心
      if (
        currentState === "tumble" ||
        currentState === "tail-touch" ||
        currentState === "angry" ||
        currentState === "working" ||
        currentState === "defensive" ||
        currentState === "thinking" ||
        currentState === "head-tilt" ||
        !codexPanel.classList.contains("hidden") ||
        !contextMenuEl.classList.contains("hidden") ||
        !languagePanel.classList.contains("hidden") ||
        isCodexExecuting
      ) {
        return;
      }
      canvas.style.cursor = "pointer";
      if (headPatLeaveTimer) {
        window.clearTimeout(headPatLeaveTimer);
        headPatLeaveTimer = null;
      }
      const now = performance.now();
      currentState = "pat";
      if (!isHeadHovered) {
        isHeadHovered = true;
        addAffection(1);
      }
      if (now - lastPatHeartMs > 650) {
        lastPatHeartMs = now;
        renderer.spawnHeart(158, 76);
      }
    } else {
      canvas.style.cursor = "grab";
      if (isHeadHovered) {
        isHeadHovered = false;
        headPatLeaveTimer = window.setTimeout(() => {
          if (!isDragging && perchMode === "ground" && !roamEnabled && currentState === "pat") {
            currentState = defaultPose();
          }
        }, 550);
      }
    }
  }
});

window.addEventListener("mouseup", (e) => {
  if (e.button === 0) {
    clearLongPressTimer();
    if (mouseDownPos) {
      mouseDownPos = null;
      syncHitRegions();
    }
  }
});

canvas.addEventListener("mouseup", (e) => {
  if (e.button !== 0) return;
  clearLongPressTimer();
  const down = mouseDownPos;
  mouseDownPos = null;
  if (down) syncHitRegions();
  if (!down || isDragging || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 5) return;
  if (currentState === "tail-touch") return;

  if (down.tail && !activeFlight) {
    isHeadHovered = false;
    const duration = renderer.cycleMs("tail-touch", 3625);
    if (roamEnabled && perchMode === "ground") roamPauseUntilMs = performance.now() + duration;
    setPetState("tail-touch", duration);
    return;
  }

  if (perchMode === "perched") {
    renderer.spawnHeart(158, 84);
    addAffection(1);
    return;
  }

  const rect = canvas.getBoundingClientRect();
  const lx = e.clientX - rect.left;
  const ly = e.clientY - rect.top;

  if (isInsideBodyZone(lx, ly)) {
    // 点击脑袋以下的身子 -> 触发推倒跌坐地上 (> <) 动作（纯动作表现，不弹气泡）
    if (roamEnabled) {
      toggleFlyingRoam(false);
    }
    isHeadHovered = false;
    setPetState("tumble", renderer.cycleMs("tumble", 2000));
  } else if (isInsideHeadZone(lx, ly)) {
    setPetState("pat", 2800);
    renderer.spawnHeart(158, 74);
    addAffection(1);
  }
});

function openMenu(anchor: [number, number] | null) {
  menuId++;
  menuAnchor = anchor;
  codexPanel.classList.add("hidden");
  languagePanel.classList.add("hidden");
  updateMenuLabels();
  contextMenuEl.classList.remove("hidden");
  syncHitRegions();
}

// 透明区域可能不再向 WebView 派发鼠标事件，由原生穿透检测通知离开。
listen<number>("dismiss-menu", ({ payload }) => {
  if (payload !== menuId || contextMenuEl.classList.contains("hidden")) return;
  contextMenuEl.classList.add("hidden");
  syncHitRegions();
}).catch(error => console.error("监听菜单移出失败", error));

window.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (dissolve.active) return;
  if (contextMenuEl.classList.contains("hidden")) {
    openMenu([e.clientX, e.clientY]);
    return;
  }
  contextMenuEl.classList.add("hidden");
  syncHitRegions();
});

contextMenuEl.addEventListener("click", (e) => {
  const btn = (e.target as HTMLElement).closest("button");
  if (!btn) return;
  const action = btn.dataset.action;
  contextMenuEl.classList.add("hidden");
  syncHitRegions();

  switch (action) {
    case "language":
      languageError.classList.add("hidden");
      languagePanel.classList.remove("hidden");
      syncHitRegions();
      break;
    case "codex":
      codexPanel.classList.remove("hidden");
      void checkPlugin();
      syncHitRegions();
      break;
    case "head-tilt":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      isHeadHovered = false;
      setPetState("head-tilt", renderer.cycleMs("head-tilt", 4833));
      showBubble(t.waitMessage, 4300);
      break;
    case "dissolve":
      if (renderer.cycleMs("dissolve", 0)) dissolve.rehearse();
      else flashStatusPill(t.notLoaded, 2000);
      break;
    case "quota":
      triggerManualQuotaCheck();
      break;
    case "perch":
      if (perchMode === "perched" || perchMode === "flying_to_window") {
        flyBackHome();
      } else {
        tryFlyToWindow(true);
      }
      break;
    case "pet":
      renderer.spawnHeart(158, 78);
      addAffection(2);
      if (perchMode === "ground" && !roamEnabled) setPetState("pat", 3200);
      break;
    case "humming":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("humming", renderer.cycleMs("humming", 7200));
      break;
    case "curious":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("curious", renderer.cycleMs("curious", 4000));
      break;
    case "angry":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("angry", 1900);
      break;
    case "feed":
      if (perchMode === "ground" && !roamEnabled) setPetState("snack", 4200);
      renderer.spawnHeart(158, 105);
      addAffection(5);
      break;
    case "thinking":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("thinking", 6500);
      break;
    case "working":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("working", 2 * renderer.cycleMs("working", 3250));
      break;
    case "defensive":
      if (perchMode !== "ground") flyBackHome();
      if (roamEnabled) toggleFlyingRoam(false);
      setPetState("defensive", 7500);
      break;
    case "pomodoro":
      if (pomodoroRemainingSec > 0) {
        pomodoroRemainingSec = 0;
        if (perchMode === "ground" && !roamEnabled) setPetState(defaultPose(), 1000);
        hideBubble();
        syncStatusPill();
      } else {
        pomodoroRemainingSec = 25 * 60;
        if (perchMode === "ground" && !roamEnabled) setPetState("thinking", 4000);
        showBubble("🍅 " + t.started, 3500);
        syncStatusPill();
      }
      syncHitRegions();
      break;
    case "roam":
      toggleFlyingRoam();
      break;
    case "reload":
      renderer.reloadAllAssets(ALL_STATES).then((count) => {
        flashStatusPill(`${t.reloaded} · ${count}`, 2800);
      });
      break;
  }
});

// ===== 自然克制的日常待机行为链（95%+ 时间安静眨眼待机，每 2.5~5 分钟才偶尔做一次小动作） =====
window.setInterval(async () => {
  const now = performance.now();
  if (dissolve.active || isDragging || activeFlight || isHeadHovered || now < stateLockUntil) return;

  // 互动结束后回到当前任务的动作，不重置同一动作的播放进度。
  if (isCodexExecuting) {
    if (perchMode !== "ground") {
      flyBackHome();
    } else {
      facingRight = false;
      currentState = defaultPose();
    }
    return;
  }

  // 1. 当前正坐在某扇窗口顶边晃小腿时：时间到了就起飞（若开着漫游则接着飞，否则飞回角落安静待机）
  if (perchMode === "perched") {
    currentState = "sit";
    if (now > perchedUntilMs) {
      scheduleNextIdleAction();
      flyBackHome();
    }
    return;
  }

  // 2. 飞行漫游模式下的周期性随机决策（仅当用户手动开启飞行漫游时生效）
  if (roamEnabled) {
    if (now < roamPauseUntilMs) return;
    if (Math.random() < 0.36) {
      const perched = await tryFlyToWindow(false, true);
      if (perched) return;
    }
    currentState = "fly";
    return;
  }

  // 3. 常规驻留模式下：绝大部分时间安安静静站着眨眼摇尾巴 (idle)，每隔 2.5 ~ 5 分钟偶尔做一次小动作，演完立刻回到 idle
  if (now < nextIdleActionAtMs) {
    currentState = "idle";
    return;
  }

  scheduleNextIdleAction();
  const roll = Math.random();
  if (roll < 0.34) {
    setPetState("humming", renderer.cycleMs("humming", 7200));
  } else if (roll < 0.58) {
    setPetState("curious", renderer.cycleMs("curious", 4000));
  } else if (roll < 0.76) {
    setPetState("thinking", 6500);
  } else if (roll < 0.88) {
    setPetState("sleep", 12500);
  } else if (pomodoroRemainingSec === 0) {
    const perched = await tryFlyToWindow(false, false);
    if (!perched && !isCodexExecuting) setPetState("humming", renderer.cycleMs("humming", 7200));
  } else {
    setPetState("humming", renderer.cycleMs("humming", 7200));
  }
}, 5000);

// 番茄钟秒表
window.setInterval(() => {
  if (pomodoroRemainingSec > 0) {
    pomodoroRemainingSec--;
    if (pomodoroRemainingSec === 0) {
      if (perchMode === "ground" && !roamEnabled && !isCodexExecuting) {
        setPetState("curious", renderer.cycleMs("curious", 4000));
      }
      renderer.spawnHeart(158, 78);
      addAffection(10);
      showBubble("🍅 " + t.finished, 5000);
    }
    syncStatusPill();
  }
}, 1000);

listen<TelemetryPayload>("system-telemetry", (event) => {
  cpuLoad = event.payload.cpu;
  ramLoad = event.payload.ram;
  telemetryTextEl.textContent = `CPU ${cpuLoad.toFixed(0)}% · RAM ${ramLoad.toFixed(0)}%`;
  const now = performance.now();
  if (cpuLoad > 88 && now - lastHighLoadBubbleMs > 60000 && bubbleEl.classList.contains("hidden")) {
    lastHighLoadBubbleMs = now;
    showBubble(`⚡ ${t.load} · CPU ${cpuLoad.toFixed(0)}% / RAM ${ramLoad.toFixed(0)}%`, 4500);
  }
});

function formatResetClock(unixSec?: number | null): string {
  if (!unixSec) return "";
  const date = new Date(unixSec * 1000);
  const now = new Date();
  if (date <= now) return t.pending;
  const today = date.toDateString() === now.toDateString();
  const time = date.toLocaleString(t.locale, {
    ...(today ? {} : { month: "short", day: "numeric" }),
    hour: "numeric", minute: "2-digit",
  });
  return t.resets.replace("{time}", time.replace(/\s/g, "\u00a0"));
}

function percent(n: number) {
  return (n / 100).toLocaleString(t.locale, { style: "percent" });
}

function formatQuotaBubbleText(snap: CodexQuotaSnapshot, urgent = false): string {
  const lines: string[] = [];
  function add(period: string, win: QuotaWindowInfo) {
    const reset = formatResetClock(win.resets_at_unix);
    const left = t.remaining.replace("{period}", period).replace("{pct}", percent(win.remaining_percent));
    lines.push(reset ? left + " · " + reset : left);
  }
  if (snap.five_hour) add(t.hours, snap.five_hour);
  if (snap.weekly) add(t.week, snap.weekly);
  return (urgent ? "⚠️ " : "💎 ") + lines.join("\n");
}

function updateQuotaMenuBar(snap: CodexQuotaSnapshot) {
  quotaBarEl.classList.remove("quota-good", "quota-warn", "quota-low");
  if (!snap.ok) {
    menuQuotaTextEl.textContent = `💎 ${describeError(snap.error, "quotaError")}`;
    return;
  }
  const segs: string[] = [];
  let minPct = 100;
  if (snap.five_hour) {
    segs.push(`${t.hours} ${percent(snap.five_hour.remaining_percent)}`);
    minPct = Math.min(minPct, snap.five_hour.remaining_percent);
  }
  if (snap.weekly) {
    segs.push(`${t.week} ${percent(snap.weekly.remaining_percent)}`);
    minPct = Math.min(minPct, snap.weekly.remaining_percent);
  }
  menuQuotaTextEl.textContent = `💎 ${segs.join(" · ")}`;
  if (minPct <= 20) {
    quotaBarEl.classList.add("quota-low");
  } else if (minPct <= 50) {
    quotaBarEl.classList.add("quota-warn");
  } else {
    quotaBarEl.classList.add("quota-good");
  }
}

function handleQuotaSnapshot(snap: CodexQuotaSnapshot, fromManual = false) {
  // 网络错误的时间不是额度观测时间，不能挡住稍晚写入的本机记录。
  if (latestQuota?.ok && snap.updated_at_unix < latestQuota.updated_at_unix) return;
  latestQuota = snap;
  updateQuotaMenuBar(snap);

  if (!snap.ok) {
    if (fromManual || manualQuotaPending) {
      manualQuotaPending = false;
      showBubble(`💎 ${describeError(snap.error, "quotaError")}`, 4500, true);
    }
    return;
  }

  const fh = snap.five_hour?.remaining_percent ?? null;
  const wk = snap.weekly?.remaining_percent ?? null;
  // 短暂查询失败时，后端可能返回带 error 的旧缓存。
  if (!snap.error) {
    dissolve.update(fh, wk);
    canvas.classList.toggle("spirit", dissolve.spirit);
  }
  const minPct = Math.min(fh ?? 100, wk ?? 100);
  const isLow = minPct <= 20;

  // 1. 手动点击查看
  if (fromManual || manualQuotaPending) {
    manualQuotaPending = false;
    if (fh !== null) lastAnnounced5h = fh;
    if (wk !== null) lastAnnouncedWeek = wk;
    hasAnnouncedInitialQuota = true;
    showBubble(formatQuotaBubbleText(snap, isLow), 6500, true);
    return;
  }

  // 2. 启动首次播报
  if (!hasAnnouncedInitialQuota) {
    hasAnnouncedInitialQuota = true;
    lastAnnounced5h = fh;
    lastAnnouncedWeek = wk;
    if (isLow) lastLowQuotaAlertMs = performance.now();
    showBubble(formatQuotaBubbleText(snap, isLow), 6500);
    return;
  }

  // 若额度已重置回升，同步抬高播报基准线
  if (fh !== null && (lastAnnounced5h === null || fh > lastAnnounced5h)) {
    lastAnnounced5h = fh;
  }
  if (wk !== null && (lastAnnouncedWeek === null || wk > lastAnnouncedWeek)) {
    lastAnnouncedWeek = wk;
  }

  const dropped5h = fh !== null && lastAnnounced5h !== null && lastAnnounced5h - fh >= 5;
  const droppedWk = wk !== null && lastAnnouncedWeek !== null && lastAnnouncedWeek - wk >= 5;
  const crossedIntoLow =
    isLow &&
    ((fh !== null && fh <= 20 && (lastAnnounced5h ?? 100) > 20) ||
      (wk !== null && wk <= 20 && (lastAnnouncedWeek ?? 100) > 20));
  const now = performance.now();

  // 3. 额度消耗下降 ≥ 5% 或低额度 (≤ 20%) 智能提醒
  if (dropped5h || droppedWk || crossedIntoLow || (isLow && now - lastLowQuotaAlertMs > 300000)) {
    if (fh !== null) lastAnnounced5h = fh;
    if (wk !== null) lastAnnouncedWeek = wk;
    if (isLow) lastLowQuotaAlertMs = now;
    showBubble(formatQuotaBubbleText(snap, isLow), isLow ? 7000 : 6000);
  }
}

function triggerManualQuotaCheck() {
  contextMenuEl.classList.add("hidden");
  syncHitRegions();
  if (latestQuota && latestQuota.ok) {
    const minPct = Math.min(
      latestQuota.five_hour?.remaining_percent ?? 100,
      latestQuota.weekly?.remaining_percent ?? 100
    );
    showBubble(formatQuotaBubbleText(latestQuota, minPct <= 20), 6500, true);
    // 若缓存已超过 20 秒，后台顺手静默拉取一次最新值实时刷新气泡
    const ageSec = Math.floor(Date.now() / 1000) - latestQuota.updated_at_unix;
    if (ageSec > 20) {
      manualQuotaPending = true;
      invoke<CodexQuotaSnapshot>("refresh_codex_quota")
        .then((snap) => handleQuotaSnapshot(snap, true))
        .catch(() => {
          manualQuotaPending = false;
        });
    }
  } else {
    manualQuotaPending = true;
    showBubble("💎 " + t.checkingQuota, 10000, true);
    invoke<CodexQuotaSnapshot>("refresh_codex_quota")
      .then((snap) => handleQuotaSnapshot(snap, true))
      .catch(() => {
        manualQuotaPending = false;
        showBubble("💎 " + t.quotaError, 4500, true);
      });
  }
}

quotaBarEl.addEventListener("click", (e) => {
  e.stopPropagation();
  triggerManualQuotaCheck();
});

let installNote: keyof Messages | null = null;
let setupHint: keyof Messages = "installHint";
let pluginFailure: unknown;
const setupNote = document.getElementById("codex-setup")!;
const refreshBtn = document.getElementById("codex-refresh") as HTMLButtonElement;
function updateCodexPanel() {
  codexStatus.textContent = codex.port_error ? "⚠ " + t.port :
    "🔌 Codex · " + (codex.linked ? t.linked : t.basic);
  const note = installNote === "ready" && codex.linked ? "received" : installNote;
  codexDetail.textContent = codex.port_error ? t.portDetail :
    note ? t[note] : codex.linked ? t.received : t.noEvents;
  setupNote.textContent = t[setupHint];
  if (note === "installFailed" || note === "checkFailed") {
    const explanation = describeError(pluginFailure, note);
    if (explanation !== t[note]) codexDetail.textContent += " · " + explanation;
  }
}

async function checkPlugin() {
  if (refreshBtn.disabled) return;
  refreshBtn.disabled = true;
  installBtn.disabled = true;
  installNote = "checking";
  updateCodexPanel();
  try {
    const status = await invoke<"missing" | "disabled" | "review" | "ready">("codex_plugin_status");
    installBtn.classList.toggle("hidden", status !== "missing");
    installNote = status;
    setupHint = status === "missing" ? "installHint" : status === "ready" ? "testHint" : "reviewHint";
  } catch (err) {
    console.error("Plugin check failed", err);
    pluginFailure = err;
    installNote = "checkFailed";
    setupHint = "installHint";
    installBtn.classList.remove("hidden");
  } finally {
    refreshBtn.disabled = false;
    installBtn.disabled = false;
    updateCodexPanel();
    syncHitRegions();
  }
}
refreshBtn.addEventListener("click", checkPlugin);

installBtn.addEventListener("click", async () => {
  installBtn.disabled = true;
  refreshBtn.disabled = true;
  installNote = "installing";
  updateCodexPanel();
  try {
    await invoke("install_codex_plugin");
    installBtn.classList.add("hidden");
    setupHint = "reviewHint";
    installNote = "review";
  } catch (err) {
    console.error("Installation failed", err);
    pluginFailure = err;
    installNote = "installFailed";
  } finally {
    installBtn.disabled = false;
    refreshBtn.disabled = false;
    updateCodexPanel();
    syncHitRegions();
  }
});
const languagePanel = document.getElementById("language-panel")!;
const languageOptions = document.getElementById("language-options")!;
const languageFile = document.getElementById("language-file") as HTMLInputElement;
const languageError = document.getElementById("language-error")!;

function renderLanguage() {
  document.documentElement.lang = t.locale;
  document.documentElement.dir = /^(ar|he|fa|ur)(-|$)/i.test(t.locale) ? "rtl" : "ltr";
  document.title = t.title;
  document.querySelectorAll<HTMLElement>("[data-label]").forEach(el => {
    el.textContent = t[el.dataset.label as keyof Messages];
  });
  document.getElementById("language-title")!.textContent = t.language;
  document.getElementById("language-current")!.textContent = t.name;
  const choices = [["auto", t.auto], ...Array.from(languages, ([id, pack]) => [id, pack.name])];
  languageOptions.replaceChildren(...choices.map(([id, name]) => {
    const option = document.createElement("button");
    option.textContent = name;
    option.dataset.locale = id;
    option.lang = languages.get(id)?.locale ?? t.locale;
    option.dir = "auto";
    option.setAttribute("aria-pressed", String(id === selection));
    return option;
  }));
  const actions: Record<string, string> = {
    quota: "💎 " + t.quota, pet: "🤚 " + t.pet, pomodoro: "🍅 " + t.pomodoro, reload: "🔄 " + t.reload,
    "head-tilt": "💬 " + t.preview + " · " + t.headTilt,
    humming: "🎵 " + t.preview + " · " + t.humming,
    curious: "🧐 " + t.preview + " · " + t.curious,
    angry: "💢 " + t.preview + " · " + t.angry,
    thinking: "🔮 " + t.preview + " · " + t.thinking,
    working: "⌨️ " + t.preview + " · " + t.working,
    defensive: "🛡️ " + t.preview + " · " + t.defensive,
    dissolve: "✨ " + t.preview + " · " + t.dissolve,
  };
  for (const [action, label] of Object.entries(actions)) {
    contextMenuEl.querySelector<HTMLElement>('[data-action="' + action + '"]')!.textContent = label;
  }
  quotaBarEl.title = t.quota;
  document.getElementById("treasury-bar")!.title = t.hardware;
  if (latestQuota) updateQuotaMenuBar(latestQuota);
  else menuQuotaTextEl.textContent = "💎 " + t.checkingQuota;
  updateCodexPanel();
  updateMenuLabels();
  syncStatusPill();
  syncHitRegions();
  void invoke("localize_tray", {
    title: t.title, labels: [t.show, t.quota, t.togglePerch, t.reset, t.toggleRoam, t.quit],
  }).catch(error => console.error("Cannot update tray language", error));
}

function backToMenu() {
  openMenu(null);
}

function switchLanguage(id: string, pack?: Messages) {
  const waiting = bubbleTextEl.textContent === t.waitMessage;
  chooseLanguage(id, pack);
  if (waiting) bubbleTextEl.textContent = t.waitMessage;
  else hideBubble();
  transientPillText = null;
  renderLanguage();
  if (waiting) updateCloudBubbleSvg();
}

languageOptions.addEventListener("click", event => {
  const id = (event.target as HTMLElement).closest("button")?.dataset.locale;
  if (!id) return;
  switchLanguage(id);
  backToMenu();
});
document.getElementById("language-back")!.addEventListener("click", backToMenu);
document.getElementById("language-import")!.addEventListener("click", () => languageFile.click());
languageFile.addEventListener("change", async () => {
  const file = languageFile.files?.[0];
  if (!file) return;
  languageFile.value = "";
  // Invalid translations must leave the last working language available.
  let pack: Messages;
  try {
    if (file.size > 128 * 1024) throw Error("Translation exceeds 128 KiB");
    pack = parsePack(await file.text());
  } catch (error) {
    console.error("Translation import failed", error);
    languageError.textContent = t.invalid;
    languageError.classList.remove("hidden");
    syncHitRegions();
    return;
  }
  switchLanguage("custom", pack);
  backToMenu();
});
window.addEventListener("languagechange", () => {
  if (selection === "auto") switchLanguage("auto");
});

document.getElementById("codex-back")!.addEventListener("click", backToMenu);
renderLanguage();

function applyCodexExecutionState(next: CodexActivityPayload, announce: boolean) {
  const previous = codex;
  if (previous.phase === next.phase && previous.count === next.count &&
      previous.linked === next.linked && previous.port_error === next.port_error) return;
  codex = next;
  isCodexExecuting = next.count > 0;
  if (next.linked && !previous.linked && !codexPanel.classList.contains("hidden")) void checkPlugin();
  updateCodexPanel();
  if (dissolve.active) return;

  if (previous.phase === "waiting" && next.phase !== "waiting" &&
      bubbleTextEl.textContent === t.waitMessage) hideBubble();

  const interacting = isDragging || currentState === "tail-touch" ||
    (performance.now() < stateLockUntil && ["angry", "tumble", "pat"].includes(currentState));
  if (isCodexExecuting) {
    isHeadHovered = false;
    if (roamEnabled) {
      roamEnabled = false;
      roamPauseUntilMs = 0;
      updateMenuLabels();
    }
    if (perchMode !== "ground") {
      if (perchMode !== "flying_home") flyBackHome();
    } else if (!interacting) {
      facingRight = false;
      setPetState(defaultPose());
    }
    if (next.phase === "waiting" && previous.phase !== "waiting") {
      showBubble(t.waitMessage, 4800);
    }
  } else if (previous.count || next.phase === "done") {
    scheduleNextIdleAction();
    if (!interacting && perchMode === "ground" && !roamEnabled) {
      if (next.phase === "done" && announce) {
        setPetState("humming", renderer.cycleMs("humming", 7200));
      } else {
        setPetState("idle", 800);
      }
    }
  }
  syncStatusPill();
  syncHitRegions();
}

let activityRevision = 0;
async function syncCodexActivity() {
  const revision = activityRevision;
  const state = await invoke<CodexActivityPayload>("get_codex_activity");
  if (revision === activityRevision) applyCodexExecutionState(state, false);
}

listen<CodexActivityPayload>("codex-activity", (event) => {
  activityRevision++;
  applyCodexExecutionState(event.payload, true);
}).then(syncCodexActivity).catch((err) => console.error("订阅 Codex 任务状态失败", err));

window.setInterval(() => {
  syncCodexActivity().catch((err) => console.error("同步 Codex 任务状态失败", err));
}, 3000);

listen<CodexQuotaSnapshot>("codex-quota", (event) => {
  handleQuotaSnapshot(event.payload, false);
}).then(async () => {
  // 先订阅再取缓存，以免启动扫描恰好在两者之间发现额度耗尽。
  const snap = await invoke<CodexQuotaSnapshot | null>("get_cached_quota");
  if (snap) handleQuotaSnapshot(snap);
}).catch((err) => console.error("初始化额度监听失败", err));

// 云朵气泡仅用于显示额度 (quota) 或 AI 实际干活状态 (agent-state)
listen<AgentStatePayload>("agent-state", (event) => {
  const { state, text, quota, duration_ms } = event.payload;
  if (dissolve.active) return;
  if (state === "dissolve") {
    dissolve.rehearse();
    return;
  }
  if (state && ALL_STATES.includes(state) && !(isCodexExecuting && state === "idle")) {
    if (perchMode !== "ground" && state !== "sit") flyBackHome();
    if (roamEnabled) toggleFlyingRoam(false);
    setPetState(state, state === "idle" ? 1000 : 15000);
    if (state === "idle") {
      transientPillText = null;
      syncStatusPill();
    } else {
      const action = {
        "head-tilt": t.headTilt, "tail-touch": t.tailTouch, sit: t.perch, fly: t.roam,
        walk: t.roam, pat: t.pet, humming: t.humming, curious: t.curious, tumble: t.tumble,
        happy: t.happy, angry: t.angry, snack: t.snack, thinking: t.thinkStatus,
        working: t.editStatus, defensive: t.runStatus, sleep: t.sleep, dragging: t.dragging,
      }[state];
      flashStatusPill(`⚡ AI · ${action}`, duration_ms ?? 12000);
    }
  }

  const lines = [text?.trim(), quota?.trim()].filter(Boolean);
  if (lines.length > 0) {
    showBubble(lines.join("\n"), duration_ms ?? 6500);
  } else if (state === "idle") {
    hideBubble();
  }
});

listen<string>("tray-command", (event) => {
  if (event.payload === "recall" || event.payload === "force-ground") {
    dissolve.recall();
    canvas.classList.toggle("spirit", dissolve.spirit);
  }
  if (dissolve.active && event.payload !== "show-quota" && event.payload !== "force-ground") return;
  if (event.payload === "show-quota") {
    triggerManualQuotaCheck();
  } else if (event.payload === "toggle-roam") {
    toggleFlyingRoam();
  } else if (event.payload === "toggle-perch") {
    if (perchMode === "perched" || perchMode === "flying_to_window") {
      flyBackHome();
    } else {
      tryFlyToWindow(true);
    }
  } else if (event.payload === "force-ground") {
    activeFlight = null;
    perchedHwnd = null;
    homePos = null;
    roamEnabled = false;
    perchMode = "ground";
    currentState = defaultPose();
    bubbleEl.classList.remove("bubble-low");
    updateMenuLabels();
    syncHitRegions();
  }
});

// ===== 60 FPS 主渲染 + 抛物线定点飞行 + 50Hz 丝滑扑翼巡航漫游 =====
let lastWinMoveMs = 0;
function animate(nowMs: number) {
  const wasDissolving = dissolve.active;
  const duration = renderer.cycleMs("dissolve", 0);
  const progress = dissolve.tick(nowMs, duration, duration > 0 && !activeFlight && !isDragging && !mouseDownPos);
  if (progress !== null) {
    if (!wasDissolving) {
      isHeadHovered = false;
      contextMenuEl.classList.add("hidden");
      codexPanel.classList.add("hidden");
      languagePanel.classList.add("hidden");
      renderer.startDissolve();
      hideBubble();
    }
    renderer.renderDissolve(progress);
    requestAnimationFrame(animate);
    return;
  }
  if (wasDissolving) {
    if (isCodexExecuting) {
      roamEnabled = false;
      if (perchMode !== "ground") flyBackHome();
    }
    facingRight = false;
    setPetState(perchMode === "perched" ? "sit" : defaultPose());
    scheduleNextIdleAction();
    updateMenuLabels();
    syncStatusPill();
    syncHitRegions();
  }
  if (activeFlight && nowMs - lastWinMoveMs >= 16) {
    lastWinMoveMs = nowMs;
    const rawT = (nowMs - activeFlight.startMs) / activeFlight.durationMs;
    if (rawT >= 1) {
      const doneFlight = activeFlight;
      activeFlight = null;
      appWindow.setPosition(new PhysicalPosition(doneFlight.endX, doneFlight.endY)).catch(() => {});
      doneFlight.onArrive();
    } else {
      const ease = rawT < 0.5 ? 4 * rawT * rawT * rawT : 1 - Math.pow(-2 * rawT + 2, 3) / 2;
      const arcLift = Math.sin(Math.PI * ease) * -38;
      const curX = Math.round(activeFlight.startX + (activeFlight.endX - activeFlight.startX) * ease);
      const curY = Math.round(
        activeFlight.startY + (activeFlight.endY - activeFlight.startY) * ease + arcLift
      );
      appWindow.setPosition(new PhysicalPosition(curX, curY)).catch(() => {});
    }
  } else if (roamEnabled && perchMode === "ground" && !isDragging && nowMs - lastWinMoveMs >= 20) {
    if (nowMs < roamPauseUntilMs) {
      lastRoamStepMs = nowMs;
      lastWinMoveMs = nowMs;
    } else {
      const dtSec = Math.min(0.08, (nowMs - lastRoamStepMs) / 1000);
      lastRoamStepMs = nowMs;
      lastWinMoveMs = nowMs;

      currentState = "fly";
      const dx = roamWpX - roamFloatX;
      const dy = roamWpY - roamFloatY;
      const dist = Math.hypot(dx, dy);

      if (dist <= 16 && !roamDecisionBusy) {
        // 抵达随机空中航点！决定是：顺路飞去坐窗口 / 原地悬停演一段精品动作 / 还是立刻折向新随机航点
        roamDecisionBusy = true;
        const rPick = Math.random();
        if (rPick < 0.38) {
          tryFlyToWindow(false, true).then((ok) => {
            if (!ok) pickNextRoamWaypoint(roamFloatX, roamFloatY);
            roamDecisionBusy = false;
          });
        } else if (rPick < 0.78) {
          facingRight = false;
          const actRoll = Math.random();
          if (actRoll < 0.25) {
            currentState = "humming";
            roamPauseUntilMs = nowMs + renderer.cycleMs("humming", 5800);
          } else if (actRoll < 0.48) {
            currentState = "curious";
            roamPauseUntilMs = nowMs + renderer.cycleMs("curious", 4000);
          } else if (actRoll < 0.72) {
            currentState = "thinking";
            roamPauseUntilMs = nowMs + 6200;
          } else if (actRoll < 0.90) {
            currentState = "working";
            roamPauseUntilMs = nowMs + 6200;
          } else {
            currentState = "idle";
            roamPauseUntilMs = nowMs + 4500;
          }
          pickNextRoamWaypoint(roamFloatX, roamFloatY);
          roamDecisionBusy = false;
        } else {
          pickNextRoamWaypoint(roamFloatX, roamFloatY);
          roamDecisionBusy = false;
        }
      } else if (dist > 1) {
        // 靠近航点时柔和减速，叠加自然微风曲线偏移，让轨迹呈灵动的弧线滑翔而非死板直线
        const slowFactor = Math.min(1, Math.max(0.42, dist / 110));
        const step = roamSpeed * slowFactor * dtSec;
        const ux = dx / dist;
        const uy = dy / dist;
        // 垂直于飞行方向的柔和微风摆动弧度
        const breeze = Math.sin(nowMs / 520 + roamWaveSeed) * 26 * dtSec;
        roamFloatX = Math.max(roamMinX, Math.min(roamMaxX, roamFloatX + ux * step - uy * breeze));
        roamFloatY = Math.max(roamMinY, Math.min(roamMaxY, roamFloatY + uy * step + ux * breeze));

        if (Math.abs(dx) > 14) {
          roamDir = dx > 0 ? 1 : -1;
          facingRight = roamDir > 0;
        }
        const flutterY = Math.round(Math.sin(nowMs / 360 + roamWaveSeed) * 8);
        appWindow
          .setPosition(
            new PhysicalPosition(Math.round(roamFloatX), Math.round(roamFloatY) + flutterY)
          )
          .catch(() => {});
      }
    }
  }

  renderer.render(currentState, nowMs / 1000, cpuLoad, facingRight);
  if (syncedTailRegions !== renderer.tail.regions) syncHitRegions();
  requestAnimationFrame(animate);
}

window.addEventListener("DOMContentLoaded", () => {
  updateMenuLabels();
  syncHitRegions();
  requestAnimationFrame(animate);
});
