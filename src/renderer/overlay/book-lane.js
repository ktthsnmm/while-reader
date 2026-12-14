// 读书（Beta）的阅读带：书的正文一小段一小段地从右往左滚过去，一条接一条，顺序不乱。
//
// 和词库弹幕不一样的地方：这里是「拉」的——带子右边腾出地方了，就向主进程要下一小段（api.bookNext），
// 主进程（main/reader.js）按顺序给。每一小段开始露面、完全滚出去时各回报一次，主进程据此记住读到哪了。
// 暂停（用户按了暂停、或者鼠标停在带子上）就是把所有动画停在原地，继续的时候接着滚。
// 鼠标停在带子上的时候还会告诉主进程一声（api.bookHold）：开着「停住时查词」的话，主进程会在带子旁边开一个查词小窗，
// 小窗开着的期间让带子一直停着（onBookPin），哪怕鼠标已经从带子挪到了小窗上。
//
// 和整个覆盖层一样，这里收不到鼠标事件：光标位置由主进程发过来（见 overlay.js 的 onCursor）。

import { applyBookStyle, bookSpeed, buildBookItem } from '../shared/book-item.js';
import { prettyShortcut } from '../manager/shortcut.js';
import { L } from '../../shared/i18n.js';

/** 同一段里两句之间空多宽、两段之间空多宽（单位：字宽） */
const GAP_EM = 1.6;
const PARA_GAP_EM = 3.6;
/** 停着开场时（比如离开电脑回来），第一句直接摆在离带子左边这么远的地方（占带子宽度的比例） */
const PARK_AT = 0.05;
/** 光标在带子上停这么久才算悬停，路过不算 */
const HOVER_DELAY_MS = 180;
const HIT_PAD = 6;
const IS_MAC = /Mac/i.test(navigator.platform);

function node(className) {
  const el = document.createElement('div');
  el.className = className;
  return el;
}

/**
 * @param {{ api: object, host: HTMLElement, onActivate?: (rect: DOMRect) => void }} options
 *   onActivate：阅读带刚出现时调用，告诉外面它占了哪一块（那里的词库弹幕要让开）
 */
export function createBookLane({ api, host, onActivate }) {
  const root = node('book');
  const track = node('book-track');
  const bar = node('book-bar');
  const hint = node('book-hint');
  root.append(track, bar, hint);
  root.hidden = true;
  host.append(root);

  let settings = null;
  let active = false;
  /** 用户暂停了（或者人不在，自动停的） */
  let paused = false;
  /** 鼠标停在带子上 */
  let held = false;
  let holdTimer = null;
  /** 查词小窗开着：主进程让带子先停着 */
  let pinned = false;
  /** 主进程顺带要带子旁边说的一句（'offline'：课堂播放器没开，查不了词） */
  let lookupNote = null;
  /** 主进程要带子旁边显示哪句提示：'user' 'idle' 'away' 'nudge'，没有就是 null */
  let hintKind = null;
  let session = 0;
  /** 正在带子上的：{ seg, el, anim, marker, asked } */
  const items = new Set();
  /** 已经向主进程要了下一小段，还没给 */
  let waiting = false;
  /** 该要下一小段了，但现在停着：等继续了再要 */
  let wantNext = false;
  /** 这一场的第一小段还没来 */
  let fresh = true;
  let count = 0;
  let hideTimer = null;

  const frozen = () => paused || held || pinned;

  function request(force = false) {
    if (!active || waiting) return;
    if (frozen() && !force) {
      wantNext = true;
      return;
    }
    waiting = true;
    api.bookNext(session);
  }

  function clearItems() {
    for (const item of items) {
      item.anim.cancel();
      item.marker.cancel();
      item.el.remove();
    }
    items.clear();
  }

  /** 让动画跟上「停没停」，并更新提示。 */
  function syncMotion() {
    const stop = frozen();
    for (const item of items) {
      if (stop) {
        item.anim.pause();
        if (!item.asked) item.marker.pause();
      } else {
        item.anim.play();
        if (!item.asked) item.marker.play();
      }
    }
    if (!stop && wantNext) {
      wantNext = false;
      request();
    }
    renderHint();
  }

  function renderHint() {
    const key = settings?.shortcutBookToggle;
    const resume = key ? L(`按 ${prettyShortcut(key, IS_MAC ? 'darwin' : 'win32')} 继续`, `Press ${prettyShortcut(key, IS_MAC ? 'darwin' : 'win32')} to resume`) : L('点菜单栏图标 → 读书 → 继续读', 'Click the menu bar icon → Reading → Resume');
    let text = '';
    if (paused && hintKind === 'idle') text = L(`好一会儿没有操作，先停在这儿了 · ${resume}`, `No activity for a while, so it stopped here · ${resume}`);
    else if (paused && hintKind === 'away') text = L(`你离开了一会儿，先停在这儿了 · ${resume}`, `You stepped away, so it stopped here · ${resume}`);
    else if (paused) text = L(`已暂停 · ${resume}`, `Paused · ${resume}`);
    else if (pinned) text = L('已停住 · 在小窗里点一个词、圈一个词组就能查词典 · 鼠标移开就接着滚', 'Held · click a word or select a phrase in the window to look it up · move the mouse away to keep scrolling');
    else if (held && lookupNote === 'offline') text = L('已停住 · 鼠标移开就接着滚 · 课堂播放器没开，查不了词', 'Held · move the mouse away to keep scrolling · School Player is not open, so lookup is unavailable');
    else if (held) text = L('已停住 · 鼠标移开就接着滚', 'Held · move the mouse away to keep scrolling');
    else if (hintKind === 'nudge') text = L('还在读吗？动一下鼠标或者按一下键盘，就接着滚', 'Still reading? Move the mouse or press a key to keep scrolling');
    if (text) hint.textContent = text;
    hint.classList.toggle('is-on', active && !!text);
  }

  /** 带子上现在看得见的是哪几小段（按出场顺序）。 */
  function visibleSeqs() {
    const bounds = track.getBoundingClientRect();
    return [...items]
      .filter((item) => {
        if (item.seg.end) return false;
        const rect = item.el.getBoundingClientRect();
        return rect.right > bounds.left + 4 && rect.left < bounds.right - 4;
      })
      .map((item) => item.seg.seq)
      .sort((a, b) => a - b);
  }

  function setHeld(next) {
    clearTimeout(holdTimer);
    holdTimer = null;
    if (held === next) return;
    held = next;
    if (!held) lookupNote = null;
    syncMotion();
    if (held) announceHold();
    else api.bookHold(session, { held: false });
  }

  /** 告诉主进程鼠标正停在带子上（带子在哪、看得见的是哪几小段）：它可以在带子旁边开查词小窗。 */
  function announceHold() {
    if (!active || !held) return;
    const rect = root.getBoundingClientRect();
    api.bookHold(session, { held: true, band: { top: rect.top, bottom: rect.bottom }, seqs: visibleSeqs() });
  }

  /** 主进程：查词小窗开着，带子先停着（或者放开）；顺带的一句提示。 */
  function setPin(state) {
    pinned = active && state?.pinned === true;
    lookupNote = state?.note ?? null;
    syncMotion();
  }

  function applySettings(next) {
    settings = next;
    applyBookStyle(root, next);
    if (!next.hover) setHeld(false);
    renderHint();
  }

  /**
   * 主进程说阅读带该是什么样。
   * @param {{ active: boolean, session?: number, paused?: boolean, hint?: string | null }} state
   */
  function setState(state) {
    if (!state?.active) {
      if (!active) return;
      active = false;
      paused = false;
      hintKind = null;
      waiting = false;
      wantNext = false;
      setHeld(false);
      pinned = false;
      lookupNote = null;
      clearItems();
      root.classList.remove('is-on');
      renderHint();
      clearTimeout(hideTimer);
      hideTimer = setTimeout(() => {
        if (!active) root.hidden = true;
      }, 300);
      return;
    }
    const starting = !active;
    active = true;
    paused = !!state.paused;
    hintKind = state.hint ?? null;
    if (starting) {
      clearTimeout(hideTimer);
      root.hidden = false;
      // 先让浏览器按「透明」画一帧，再加上 is-on，淡入的过渡才会生效
      void root.offsetWidth;
      root.classList.add('is-on');
      onActivate?.(root.getBoundingClientRect());
    }
    if (state.session !== session) {
      // 换了一场：带子上的清掉，重新要第一小段（就算停着也要，好让人看到停在哪）
      pinned = false;
      session = state.session;
      clearItems();
      waiting = false;
      wantNext = false;
      fresh = true;
      count = 0;
      request(true);
    }
    syncMotion();
  }

  /**
   * 主进程给的下一小段。
   * @param {{ session: number, seq: number, text?: string, lang?: string, head?: boolean, paraEnd?: boolean, progress?: number, end?: boolean, title?: string }} seg
   */
  function addSegment(seg) {
    if (!active || !settings || seg?.session !== session) return;
    waiting = false;

    let el;
    if (seg.end) {
      el = node('book-item end');
      el.textContent = L(`—— ${seg.title ? `《${seg.title}》` : ''}读完了 ——`, `—— Finished${seg.title ? ` “${seg.title}”` : ''} ——`);
    } else {
      // 标题不参与「相邻两句换颜色」
      const alt = settings.bookAlternate === true && !seg.head && count++ % 2 === 1;
      el = buildBookItem(seg, settings, { alt });
      // 第几小段（自检时拿来冒充「鼠标停在带子上」）
      el.dataset.seq = String(seg.seq);
    }
    track.append(el);

    const stageWidth = track.clientWidth;
    const width = el.offsetWidth;
    const speed = Math.max(10, bookSpeed(settings));
    const anim = el.animate([{ transform: `translate3d(${stageWidth}px, 0, 0)` }, { transform: `translate3d(${-width}px, 0, 0)` }], {
      duration: ((stageWidth + width) / speed) * 1000,
      easing: 'linear',
      fill: 'both',
    });
    // 这一条完全进场、后面又空出一段距离的时候，该要下一条了。用一个不产生任何效果的动画来计时：
    // 暂停时它和这一条一起停住，这一条提前消失时一起取消。
    const gap = settings.bookFontSize * (seg.paraEnd || seg.head ? PARA_GAP_EM : GAP_EM);
    const askAt = Math.max(1, ((width + gap) / speed) * 1000);
    const marker = el.animate(null, { duration: askAt });
    const item = { seg, el, anim, marker, asked: false };
    items.add(item);
    marker.onfinish = () => {
      if (!items.has(item) || item.asked) return;
      item.asked = true;
      if (!seg.end) request();
    };
    anim.onfinish = () => {
      if (!items.delete(item)) return;
      marker.cancel();
      el.remove();
      api.bookDone(session, seg.seq);
    };

    if (fresh && frozen()) {
      // 停着开场：第一句直接摆在带子左边，一眼能看到停在哪一句
      const parkedAt = ((stageWidth * (1 - PARK_AT)) / speed) * 1000;
      anim.currentTime = parkedAt;
      if (parkedAt >= askAt) {
        // 这一句短，摆好的时候后面已经有地方了：记下「该要下一条」，继续之后再要
        item.asked = true;
        marker.cancel();
        if (!seg.end) wantNext = true;
      } else {
        marker.currentTime = parkedAt;
      }
    }
    fresh = false;
    if (frozen()) {
      anim.pause();
      if (!item.asked) marker.pause();
    }
    if (Number.isFinite(seg.progress)) bar.style.width = `${Math.min(100, Math.max(0, seg.progress * 100))}%`;
    api.bookShown(session, seg.seq);
    // 鼠标正停在带子上的时候带子上的字变了（换了一场、或者停住之前要的那一小段刚到）：再报一次，查词小窗好换成新的
    announceHold();
  }

  /** 光标动了（null：离开了这块屏幕）。开着「鼠标悬停时暂停」的话，停在带子上就先不滚。 */
  function onCursor(point) {
    if (!active || !settings?.hover || !point) {
      setHeld(false);
      return;
    }
    const rect = root.getBoundingClientRect();
    const inside = point.x >= rect.left && point.x <= rect.right && point.y >= rect.top - HIT_PAD && point.y <= rect.bottom + HIT_PAD;
    if (!inside) {
      setHeld(false);
    } else if (!held && !holdTimer) {
      holdTimer = setTimeout(() => {
        holdTimer = null;
        if (active) setHeld(true);
      }, HOVER_DELAY_MS);
    }
  }

  return {
    applySettings,
    setState,
    addSegment,
    setPin,
    onCursor,
    /** 阅读带占着哪一块（没在读书就是 null）：词库弹幕不往这里排 */
    rect: () => (active ? root.getBoundingClientRect() : null),
  };
}
