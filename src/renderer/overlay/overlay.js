// 弹幕覆盖层：把主进程交来的条目排进轨道、从右往左飘过去，并判断鼠标是否停在了某条弹幕上。
// 设置成「弹来弹去」时不排轨道：屏幕上只有一条，像老 DVD 的待机画面那样斜着走、碰边反弹，每碰一次换一个词。
//
// 这个窗口永远是鼠标穿透的，收不到任何 DOM 鼠标事件。光标位置由主进程轮询后发过来
// （只在光标移动时发），这里自己做命中判断。悬停时展开的详情卡片是另一个独立的小窗口，
// 由主进程负责显示和摆放，这里只告诉它「停在了哪条弹幕上、弹幕在哪」。
// 朗读也不在这里做：主进程收到「飘出来了」「停在这条上了」的通知后，自己安排去读。

import { DECK_COLORS } from '../../shared/defaults.js';
import { fillWord } from '../../shared/pitch.js';
import { createBookLane } from './book-lane.js';

const api = window.overlayApi;
const stage = document.getElementById('stage');

const MARGIN = 10; // 轨道离屏幕上下边缘的距离
const HIT_PAD = 6; // 命中判断时给弹幕四周留的余量
const HOVER_DELAY_MS = 160; // 光标在弹幕上停这么久才算悬停，路过不算
const STALE_MS = 30_000; // 悬停后光标一直没动，过这么久自动放行
const FRONT_MAX_CHARS = 80;
const READING_MAX_CHARS = 40;
const EXAMPLE_MAX_CHARS = 90;
/** 弹来弹去、「稍后揭晓」时，换上新词后过这么久再露出背面和例句 */
const BOUNCE_REVEAL_MS = 1800;
/** 弹来弹去时一个词至少停留这么久：空间很窄、来回碰得很快时不要一秒换好几个词 */
const BOUNCE_MIN_WORD_MS = 1500;

let settings = null;
/** @type {Array<{ top: number, tail: object | null }>} */
let lanes = [];
let laneHeight = 0;
const items = new Set();
/** 当前被悬停的弹幕；悬停期间所有弹幕一起定住 */
let hover = null;
/** 光标刚碰到一条弹幕，还在等它停稳 */
let pending = null;
/** 「悬停暂停」关着、只开了「悬停时朗读」时：光标底下刚读过的那一条，光标没离开就不重复读 */
let spoken = null;
let lastPoint = null;

// ───────────────────────── 布局 ─────────────────────────

function layout() {
  if (!settings) return;
  const height = stage.clientHeight;
  // 读音标在词上面，开着读音时一条轨道要高一些
  const ruby = settings.showReading === false ? 0 : 0.45;
  laneHeight = Math.round(settings.fontSize * ((settings.style === 'pill' ? 2.2 : 1.7) + ruby));

  let top = MARGIN;
  let bottom = height - MARGIN;
  if (settings.region === 'top-quarter') bottom = height * 0.25;
  else if (settings.region === 'top-half') bottom = height * 0.5;
  else if (settings.region === 'bottom-half') top = height * 0.5;
  else if (settings.region === 'bottom-quarter') top = height * 0.75;

  const count = Math.max(1, Math.floor((bottom - top) / laneHeight));
  const slack = Math.max(0, bottom - top - count * laneHeight);
  lanes = Array.from({ length: count }, (_, i) => ({ top: top + slack / 2 + i * laneHeight, tail: null }));

  // 轨道是新排的，但屏幕上的弹幕还在原地飘：让它们按所在的高度重新占住轨道，
  // 否则下一条会以为轨道都空着，直接叠到正在进场的那条上面。
  for (const item of items) {
    if (item.bounce) continue;
    item.lanes = lanes.filter((lane) => lane.top < item.top + item.height && lane.top + laneHeight > item.top);
    const right = itemX(item) + item.width;
    for (const lane of item.lanes) {
      // 一条轨道上记的是最靠右（最后进场）的那条
      if (!lane.tail || right > itemX(lane.tail) + lane.tail.width) lane.tail = item;
    }
  }
}

function applySettings(next) {
  settings = next;
  const root = document.documentElement.style;
  root.setProperty('--dm-size', `${next.fontSize}px`);
  root.setProperty('--dm-opacity', String(next.opacity));
  // 让还在屏幕上的弹幕也立刻换成新外观，调设置时能马上看到效果
  for (const item of items) {
    item.el.classList.toggle('pill', next.style === 'pill');
    item.el.classList.toggle('outline', next.style === 'outline');
    if (item.bounce) fitBounce(item.el);
    item.width = item.el.offsetWidth;
    item.height = item.el.offsetHeight;
  }
  // 弹幕的新尺寸量好之后再排轨道（排的时候要看它们各占多大地方）
  layout();
  // 弹来弹去的那条：换回横着飘就让它淡出；否则按新的速度、大小、区域接着弹
  for (const item of [...items]) {
    if (!item.bounce || item.leaving) continue;
    if (next.motion !== 'bounce') leave(item);
    else restartLeg(item);
  }
  bookLane.applySettings(next);
  if (!next.hover) endHover();
  if (!next.hover && !next.speakOnHover) {
    cancelPending();
    spoken = null;
  }
}

// ───────────────────────── 弹幕 ─────────────────────────

function clip(text, max) {
  const chars = [...String(text || '').replace(/\s+/g, ' ').trim()];
  return chars.length > max ? `${chars.slice(0, max - 1).join('')}…` : chars.join('');
}

function node(tag, className, text) {
  const el = document.createElement(tag);
  el.className = className;
  if (text != null) el.textContent = text;
  return el;
}

function colorFor(data) {
  if (settings.colorMode === 'random') return DECK_COLORS[Math.floor(Math.random() * DECK_COLORS.length)];
  if (settings.colorMode === 'deck' && /^#[0-9a-f]{6}$/i.test(data.color)) return data.color;
  return '#ffffff';
}

/** 一个节点里的文字在弹幕里的横向位置：左边缘离弹幕左边缘多远、有多宽。 */
function textSpan(node, container) {
  const range = document.createRange();
  range.selectNodeContents(node);
  const rect = range.getBoundingClientRect();
  return { left: rect.left - container.getBoundingClientRect().left, width: rect.width };
}

/** 当前横坐标（左边缘）。动画跑在合成线程上，这里按时间算，不去读布局。 */
function itemX(item) {
  const t = Number(item.anim.currentTime) || 0;
  if (item.bounce) return item.leg.x0 + (item.leg.x1 - item.leg.x0) * Math.min(1, t / item.leg.duration);
  return item.startX - item.travel * Math.min(1, t / item.duration);
}

function itemY(item) {
  if (!item.bounce) return item.top;
  const t = Number(item.anim.currentTime) || 0;
  return item.leg.y0 + (item.leg.y1 - item.leg.y0) * Math.min(1, t / item.leg.duration);
}

function rectOf(item) {
  const left = itemX(item);
  const top = itemY(item);
  return { left, top, right: left + item.width, bottom: top + item.height };
}

/**
 * 挑一组相邻的、放得下的轨道（带例句的弹幕有两行，要占两条轨道）。
 * 「放得下」：轨道上的前一条已经完全进场并留出间距，而且新来的在它飘出去之前追不上它。
 */
function pickLanes(stageWidth, speed, span) {
  const minGap = settings.fontSize * 2;
  // 正在读书的话，阅读带占着的那几条轨道不用
  const band = bookLane.rect();
  const isFree = ({ top, tail }) => {
    if (band && top < band.bottom && top + laneHeight > band.top) return false;
    if (!tail) return true;
    const right = itemX(tail) + tail.width;
    const gap = stageWidth - right;
    if (gap < minGap) return false;
    if (speed <= tail.speed) return true;
    return (gap - minGap) / (speed - tail.speed) >= right / tail.speed;
  };
  const starts = [];
  for (let i = 0; i + span <= lanes.length; i++) {
    if (lanes.slice(i, i + span).every(isFree)) starts.push(i);
  }
  if (!starts.length) return null;
  const start = starts[Math.floor(Math.random() * starts.length)];
  return lanes.slice(start, start + span);
}

/** 做一条弹幕的 DOM（还没放进页面）。hidden：「稍后揭晓」时晚一点才露出来的部分 */
function build(data) {
  const el = node('div', `dm ${settings.style}`);
  el.style.setProperty('--c', colorFor(data));
  if (settings.colorMode === 'white') el.classList.add('no-dot');
  // 标上语言：日语里的汉字要用日文字形，而不是中文字形
  const lang = typeof data.lang === 'string' ? data.lang : '';
  const main = node('div', 'dm-main');
  let backEl = null;
  let exampleEl = null;
  // 读音标在词的上面（振假名、音标），不另占一段长度
  const reading = settings.showReading !== false && data.reading ? clip(data.reading, READING_MAX_CHARS) : '';
  const frontEl = fillWord(node('span', 'dm-front'), clip(data.front, FRONT_MAX_CHARS), reading, data.accent, lang);
  frontEl.lang = lang;
  main.append(node('span', 'dm-dot'), frontEl);
  // 「先正面后揭晓」时，稍后才露出来的部分
  const hidden = [];
  if (settings.content !== 'front' && data.back) {
    backEl = node('span', 'dm-back', clip(data.back, settings.maxChars));
    main.append(backEl);
    hidden.push(backEl);
  }
  el.append(main);
  if (settings.showExample !== false && data.example) {
    exampleEl = node('div', 'dm-example', clip(data.example, EXAMPLE_MAX_CHARS));
    exampleEl.lang = lang;
    el.append(exampleEl);
    el.classList.add('has-example');
    hidden.push(exampleEl);
  }
  return { el, frontEl, backEl, exampleEl, hidden };
}

function spawn(data) {
  if (!settings || hover) return;
  if (settings.motion === 'bounce') {
    spawnBounce(data);
    return;
  }

  const { el, frontEl, backEl, exampleEl, hidden } = build(data);
  stage.append(el);

  const stageWidth = stage.clientWidth;
  const width = el.offsetWidth;
  const height = el.offsetHeight;
  // 速度略有参差，看起来更像弹幕而不是队列
  const speed = settings.speed * (0.9 + Math.random() * 0.2);
  const span = Math.min(lanes.length, Math.max(1, Math.ceil(height / laneHeight)));
  const taken = pickLanes(stageWidth, speed, span);
  if (!taken) {
    // 屏幕上太挤了，这条不飘（也就不算曝光）
    el.remove();
    return;
  }

  const top = Math.round(taken[0].top + (span * laneHeight - height) / 2);
  el.style.top = `${top}px`;
  const travel = stageWidth + width;
  const duration = (travel / speed) * 1000;
  const anim = el.animate(
    [{ transform: `translate3d(${stageWidth}px, 0, 0)` }, { transform: `translate3d(${-width}px, 0, 0)` }],
    { duration, easing: 'linear', fill: 'both' },
  );
  const item = { data, el, lanes: taken, top, width, height, speed, startX: stageWidth, travel, duration, anim, extras: [] };

  if (settings.content === 'reveal') {
    // 先只露正面，飘到大约三分之一处再把背面和例句淡入：给自己一点回想的时间
    for (const part of hidden) {
      item.extras.push(
        part.animate(
          [
            { opacity: 0, offset: 0 },
            { opacity: 0, offset: 0.34 },
            { opacity: 1, offset: 0.42 },
            { opacity: 1, offset: 1 },
          ],
          { duration, easing: 'linear', fill: 'both' },
        ),
      );
    }
  }

  // 自动朗读要等看得见了再读：单词、释义、例句各自完全飘进屏幕时（太长的话，占满屏幕时）各报一次。
  // 用一个不产生任何效果的动画来计时：悬停时它和弹幕一起停住，弹幕提前消失时一起取消。
  const visibleCap = stageWidth * 0.9;
  const announce = (part, span, notBefore = 0) => {
    const ms = Math.max(notBefore, ((span.left + Math.min(span.width, visibleCap)) / speed) * 1000);
    const marker = el.animate(null, { duration: Math.max(1, ms) });
    marker.onfinish = () => {
      if (items.has(item)) api.part(data.id, part);
    };
    item.extras.push(marker);
  };
  announce('word', textSpan(frontEl, el));
  // 「稍后揭晓」时释义和例句要等露出来之后才算出现
  const revealAt = settings.content === 'reveal' ? duration * 0.42 : 0;
  if (backEl) announce('back', textSpan(backEl, el), revealAt);
  if (exampleEl) announce('example', textSpan(exampleEl, el), revealAt);

  anim.onfinish = () => remove(item);
  for (const lane of taken) lane.tail = item;
  items.add(item);
  api.shown(data.id);
}

function remove(item) {
  if (!items.delete(item)) return;
  for (const lane of item.lanes) if (lane.tail === item) lane.tail = null;
  if (pending?.item === item) cancelPending();
  if (hover?.item === item) endHover();
  if (spoken === item) spoken = null;
  for (const extra of item.extras) extra.cancel();
  if (item.bounce) item.anim.cancel();
  item.el.remove();
  api.gone(item.data.id);
}

// ───────────────────────── 弹来弹去 ─────────────────────────

/** 弹来弹去的范围：永远是整块屏幕，不管「显示区域」设的是什么 */
function bounceBounds() {
  return { left: MARGIN, top: MARGIN, right: stage.clientWidth - MARGIN, bottom: stage.clientHeight - MARGIN };
}

function clamp(value, min, max) {
  return max < min ? min : Math.min(max, Math.max(min, value));
}

/** 弹来弹去走不出屏幕，所以比屏幕还宽（高）的那条（长释义配大字号）要整条缩小字号，缩到放得下。 */
function fitBounce(el) {
  const b = bounceBounds();
  el.style.removeProperty('--dm-size');
  let size = settings.fontSize;
  // 内边距之类不跟着字号缩，所以缩一次可能还差一点
  for (let i = 0; i < 4; i++) {
    const ratio = Math.min((b.right - b.left) / el.offsetWidth, (b.bottom - b.top) / el.offsetHeight);
    if (ratio >= 1) return;
    size *= ratio * 0.98;
    el.style.setProperty('--dm-size', `${size}px`);
  }
}

/**
 * 从 (x, y) 沿着 item 现在的方向走到碰上某一边为止，算一「段」，用一个直线动画跑完；
 * 跑完了反弹、要下一个词、接着跑下一段。按段跑而不是每帧挪：悬停时暂停、按时间算位置都和横着飘的一样。
 */
function startLeg(item, x, y) {
  const b = bounceBounds();
  const maxX = b.right - item.width;
  const maxY = b.bottom - item.height;
  x = clamp(x, b.left, maxX);
  y = clamp(y, b.top, maxY);
  const speed = settings.speed;
  const eps = 0.5;
  // 方向只看正负；放不下的那个方向不动。贴着墙、方向又朝着墙的（刚换了个更长的词），先掉头，不算一次反弹
  let dx = maxX - b.left > eps ? Math.sign(item.dx) || 1 : 0;
  let dy = maxY - b.top > eps ? Math.sign(item.dy) || 1 : 0;
  if ((dx > 0 && x >= maxX - eps) || (dx < 0 && x <= b.left + eps)) dx = -dx;
  if ((dy > 0 && y >= maxY - eps) || (dy < 0 && y <= b.top + eps)) dy = -dy;
  item.dx = dx || item.dx;
  item.dy = dy || item.dy;
  const vx = dx * speed * item.cos;
  const vy = dy * speed * item.sin;
  const tx = vx > 0 ? (maxX - x) / vx : vx < 0 ? (x - b.left) / -vx : Infinity;
  const ty = vy > 0 ? (maxY - y) / vy : vy < 0 ? (y - b.top) / -vy : Infinity;
  const t = Math.min(tx, ty);
  item.anim?.cancel();
  if (!Number.isFinite(t)) {
    // 哪个方向都放不下：就停在那儿
    item.leg = { x0: x, y0: y, x1: x, y1: y, duration: 1 };
    item.anim = item.el.animate([{ transform: `translate3d(${x}px, ${y}px, 0)` }], { duration: 1, fill: 'both' });
    return;
  }
  const x1 = x + vx * t;
  const y1 = y + vy * t;
  const duration = Math.max(1, t * 1000);
  item.leg = { x0: x, y0: y, x1, y1, duration };
  item.anim = item.el.animate(
    [{ transform: `translate3d(${x}px, ${y}px, 0)` }, { transform: `translate3d(${x1}px, ${y1}px, 0)` }],
    { duration, easing: 'linear', fill: 'both' },
  );
  item.anim.onfinish = () => {
    if (!items.has(item)) return;
    // 碰到了哪边就把那个方向反过来（正好撞进角里两个都反，也只算一次）
    if (Math.abs(tx - t) < 1e-6) item.dx = -item.dx;
    if (Math.abs(ty - t) < 1e-6) item.dy = -item.dy;
    startLeg(item, x1, y1);
    // 每碰一次边换一个词：向主进程要下一个，到了在 swapBounce 里换上（这个词刚换上不久的话这次不换）
    if (!item.leaving && performance.now() - item.since >= BOUNCE_MIN_WORD_MS) api.bounce();
  };
}

/** 在当前位置按现在的设置重新起一段（速度、区域、字号变了，窗口大小变了） */
function restartLeg(item) {
  if (!items.has(item)) return;
  const x = itemX(item);
  const y = itemY(item);
  startLeg(item, x, y);
  // 鼠标正停在某条弹幕上（所有弹幕都定住了）：新的这段也先停着
  if (hover) item.anim.pause();
}

/** 换上一个词之后：单词马上算露出来了（自动朗读等的就是这个），「稍后揭晓」的背面和例句过一会儿再淡入 */
function announceBounce(item, parts) {
  const { el, backEl, exampleEl, hidden } = parts;
  const reveal = settings.content === 'reveal';
  if (reveal) {
    for (const part of hidden) {
      item.extras.push(
        part.animate([{ opacity: 0 }, { opacity: 0, offset: 0.85 }, { opacity: 1 }], {
          duration: BOUNCE_REVEAL_MS + 300,
          easing: 'linear',
          fill: 'both',
        }),
      );
    }
  }
  // 用不产生效果的动画计时：悬停时和弹幕一起停住
  const at = (part, ms) => {
    const marker = el.animate(null, { duration: Math.max(1, ms) });
    marker.onfinish = () => {
      if (items.has(item) && item.el === el) api.part(item.data.id, part);
    };
    item.extras.push(marker);
  };
  at('word', 1);
  const later = reveal ? BOUNCE_REVEAL_MS + 300 : 1;
  if (backEl) at('back', later);
  if (exampleEl) at('example', later);
}

function spawnBounce(data) {
  const existing = [...items].find((item) => item.bounce && !item.leaving);
  if (existing) {
    swapBounce(existing, data);
    return;
  }
  const parts = build(data);
  stage.append(parts.el);
  fitBounce(parts.el);
  const b = bounceBounds();
  const width = parts.el.offsetWidth;
  const height = parts.el.offsetHeight;
  // 斜着走，角度在 45° 上下略有不同，免得每次都沿同一条路线
  const angle = ((35 + Math.random() * 20) * Math.PI) / 180;
  const item = {
    bounce: true,
    data,
    el: parts.el,
    lanes: [],
    top: 0,
    width,
    height,
    speed: settings.speed,
    cos: Math.cos(angle),
    sin: Math.sin(angle),
    dx: Math.random() < 0.5 ? -1 : 1,
    dy: Math.random() < 0.5 ? -1 : 1,
    anim: null,
    leg: null,
    extras: [],
    since: performance.now(),
  };
  items.add(item);
  const x = b.left + Math.random() * Math.max(0, b.right - b.left - width);
  const y = b.top + Math.random() * Math.max(0, b.bottom - b.top - height);
  startLeg(item, x, y);
  api.shown(data.id);
  announceBounce(item, parts);
}

/** 弹着的那条换成新词：位置、方向不变，只换里面的字（大小可能变了，所以从当前位置重新起一段） */
function swapBounce(item, data) {
  if (hover?.item === item) return;
  const x = itemX(item);
  const y = itemY(item);
  const old = item.data;
  for (const extra of item.extras) extra.cancel();
  item.extras = [];
  if (pending?.item === item) cancelPending();
  if (spoken === item) spoken = null;
  const parts = build(data);
  item.anim?.cancel();
  item.el.replaceWith(parts.el);
  item.el = parts.el;
  item.data = data;
  item.since = performance.now();
  fitBounce(item.el);
  item.width = parts.el.offsetWidth;
  item.height = parts.el.offsetHeight;
  startLeg(item, x, y);
  // 换词时闪一下，像 DVD 标志碰边变色那样
  parts.el.animate([{ opacity: 0.25 }, {}], { duration: 220, easing: 'ease-out' });
  api.gone(old.id);
  api.shown(data.id);
  announceBounce(item, parts);
}

function setPaused(item, paused) {
  for (const anim of [item.anim, ...item.extras]) {
    // 已经跑完的（露出来了的背面、报过的朗读时刻）别再 play：那会让它从头再来一遍
    if (anim.playState === 'finished') continue;
    if (paused) anim.pause();
    else anim.play();
  }
}

// ───────────────────────── 悬停 ─────────────────────────

function inRect(point, rect) {
  return point.x >= rect.left && point.x <= rect.right && point.y >= rect.top && point.y <= rect.bottom;
}

function padded(rect, pad) {
  return { left: rect.left - pad, top: rect.top - pad, right: rect.right + pad, bottom: rect.bottom + pad };
}

function hitTest(point) {
  for (const item of items) {
    if (inRect(point, padded(rectOf(item), HIT_PAD))) return item;
  }
  return null;
}

function cancelPending() {
  if (!pending) return;
  clearTimeout(pending.timer);
  pending = null;
}

function onCursor(point) {
  lastPoint = point;
  // 读书时鼠标停在阅读带上，带子先不滚
  bookLane.onCursor(point);
  // 「悬停暂停」和「悬停时朗读」各管各的：只开后者时，鼠标移上去只读、不停住也不展开
  if (!settings?.hover && !settings?.speakOnHover) return;
  if (!point) {
    cancelPending();
    endHover();
    spoken = null;
    return;
  }
  if (hover) {
    if (hover.zones.some((zone) => inRect(point, zone))) {
      keepHoverAlive();
      return;
    }
    endHover();
  }

  const item = hitTest(point);
  if (!item) {
    cancelPending();
    spoken = null;
    return;
  }
  if (pending?.item === item || spoken === item) return;
  cancelPending();
  spoken = null;
  // 光标只是路过的话不算：等一小会儿，它还停在这条弹幕上才算数
  pending = {
    item,
    timer: setTimeout(() => {
      pending = null;
      if (!items.has(item) || !lastPoint || !inRect(lastPoint, padded(rectOf(item), HIT_PAD))) return;
      if (settings.hover) {
        startHover(item, lastPoint);
      } else if (settings.speakOnHover === true) {
        spoken = item;
        api.speak(item.data.id);
      }
    }, HOVER_DELAY_MS),
  };
}

function startHover(item, point) {
  for (const it of items) setPaused(it, true);
  item.el.classList.add('is-hover');
  const rect = rectOf(item);
  // 活动区域先只有弹幕本身；卡片窗口摆好之后主进程会告诉我们它在哪
  hover = { item, zones: [padded(rect, HIT_PAD)], stale: null };
  keepHoverAlive();
  api.hoverStart({ card: item.data, anchor: rect, x: point.x });
}

function keepHoverAlive() {
  clearTimeout(hover.stale);
  hover.stale = setTimeout(endHover, STALE_MS);
}

function endHover() {
  if (!hover) return;
  const { item, stale } = hover;
  hover = null;
  clearTimeout(stale);
  item.el.classList.remove('is-hover');
  for (const it of items) setPaused(it, false);
  api.hoverEnd();
}

// 卡片摆好了：把它（连同它和弹幕之间的缝）也算进活动区域，光标移过去时悬停不结束
api.onCardRect((card) => {
  if (!hover) return;
  const rect = rectOf(hover.item);
  const zone =
    card.top >= rect.bottom
      ? { left: card.left, top: rect.bottom, right: card.right, bottom: card.bottom }
      : { left: card.left, top: card.top, right: card.right, bottom: rect.top };
  hover.zones[1] = padded(zone, HIT_PAD);
});

/** 标成已眼熟的这条直接淡出，不用等它飘完。 */
function leave(item) {
  if (!items.has(item)) return;
  item.leaving = true;
  item.anim.pause();
  item.el.classList.add('is-leaving');
  setTimeout(() => remove(item), 240);
}

// 用户在卡片上点了按钮
api.onHoverDismiss(({ remove: shouldRemove }) => {
  const item = hover?.item;
  endHover();
  if (shouldRemove && item) leave(item);
});

// 用快捷键把某张卡片标成了已眼熟：它在屏幕上的弹幕淡出
api.onDismiss(({ id }) => {
  for (const item of [...items]) {
    if (item.data.id !== id) continue;
    if (hover?.item === item) endHover();
    leave(item);
  }
});

// 快捷键操作的回执：在屏幕下方闪一句话（标了谁、怎么撤销）
let noticeEl = null;
let noticeTimer = null;
api.onNotice(({ text }) => {
  if (!noticeEl) {
    noticeEl = document.createElement('div');
    noticeEl.className = 'notice';
    document.body.append(noticeEl);
  }
  noticeEl.textContent = text;
  noticeEl.classList.add('is-on');
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => noticeEl.classList.remove('is-on'), 2800);
});

// ───────────────────────── 读书 ─────────────────────────

// 书的正文在一条横贯屏幕的「阅读带」上滚（见 book-lane.js）。它刚出现时，正好飘在那一条上的词库弹幕先让开
const bookLane = createBookLane({
  api,
  host: document.body,
  onActivate: (band) => {
    for (const item of [...items]) {
      // 弹来弹去的那条迟早要穿过阅读带，读书时也不会换词：直接收掉
      const rect = rectOf(item);
      if (item.bounce || (rect.top < band.bottom && rect.bottom > band.top)) leave(item);
    }
  },
});
api.onBook((state) => bookLane.setState(state));
api.onBookSegment((segment) => bookLane.addSegment(segment));
api.onBookPin((state) => bookLane.setPin(state));

// ───────────────────────── 启动 ─────────────────────────

window.addEventListener('resize', () => {
  layout();
  for (const item of items) {
    if (!item.bounce) continue;
    fitBounce(item.el);
    item.width = item.el.offsetWidth;
    item.height = item.el.offsetHeight;
    restartLeg(item);
  }
});
api.onSettings(applySettings);
api.onSpawn(spawn);
api.onCursor(onCursor);
api.ready();
