// 管理窗口用到的一点 DOM 小工具：创建元素、图标、弹窗、菜单、提示条。
// 所有用户内容都通过 textContent 写入，不拼 HTML。

import { IS_EN, L } from '../../shared/i18n.js';
import { createPressHistory, createResetUndo } from './press-history.js';

/**
 * @param {string} tag
 * @param {Record<string, any> | null} [props] class / style(对象) / dataset / onXxx / 其余按属性或 attribute 设置
 * @param {...(Node | string | number | null | false | undefined | Array<any>)} children
 */
export function h(tag, props, ...children) {
  const el = document.createElement(tag);
  if (props) {
    for (const [key, value] of Object.entries(props)) {
      if (value == null || value === false) continue;
      if (key === 'class') el.className = value;
      else if (key === 'style') setStyle(el, value);
      else if (key === 'dataset') Object.assign(el.dataset, value);
      else if (key.startsWith('on') && typeof value === 'function') el.addEventListener(key.slice(2).toLowerCase(), value);
      else if (key in el) el[key] = value;
      else el.setAttribute(key, value === true ? '' : String(value));
    }
  }
  append(el, children);
  return el;
}

export function setStyle(el, styles) {
  for (const [name, value] of Object.entries(styles)) {
    if (name.startsWith('--')) el.style.setProperty(name, value);
    else el.style[name] = value;
  }
}

function append(parent, children) {
  for (const child of children) {
    if (child == null || child === false) continue;
    if (Array.isArray(child)) append(parent, child);
    else parent.append(child instanceof Node ? child : String(child));
  }
}

export function clear(el) {
  el.replaceChildren();
  return el;
}

// 线条图标，24×24 网格（路径取自 Lucide，ISC 许可）
const ICONS = {
  plus: ['M5 12h14', 'M12 5v14'],
  search: ['M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z', 'm21 21-4.3-4.3'],
  trash: ['M3 6h18', 'M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6', 'M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2', 'M10 11v6', 'M14 11v6'],
  edit: ['M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z', 'm15 5 4 4'],
  check: ['M20 6 9 17l-5-5'],
  x: ['M18 6 6 18', 'm6 6 12 12'],
  import: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'm7 10 5 5 5-5', 'M12 15V3'],
  export: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'm17 8-5-5-5 5', 'M12 3v12'],
  more: ['M12 12h.01', 'M19 12h.01', 'M5 12h.01'],
  sliders: ['M21 4h-7', 'M10 4H3', 'M21 12h-9', 'M8 12H3', 'M21 20h-5', 'M12 20H3', 'M14 2v4', 'M8 10v4', 'M16 18v4'],
  reset: ['M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8', 'M3 3v5h5'],
  folder: ['M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z'],
  play: ['m6 3 14 9-14 9V3Z'],
  pause: ['M14 4h4v16h-4z', 'M6 4h4v16H6z'],
  file: ['M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z', 'M14 2v4a2 2 0 0 0 2 2h4', 'M10 9H8', 'M16 13H8', 'M16 17H8'],
  chevron: ['m6 9 6 6 6-6'],
  list: ['M3 6h.01', 'M3 12h.01', 'M3 18h.01', 'M8 6h13', 'M8 12h13', 'M8 18h13'],
  checkCircle: ['M21.8 10A10 10 0 1 1 17 3.34', 'm9 11 3 3L22 4'],
  eyeOff: [
    'M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68',
    'M6.61 6.61A13.53 13.53 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61',
    'M14.12 14.12a3 3 0 1 1-4.24-4.24',
    'm2 2 20 20',
  ],
  swap: ['m16 3 4 4-4 4', 'M20 7H4', 'm8 21-4-4 4-4', 'M4 17h16'],
  info: ['M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z', 'M12 16v-4', 'M12 8h.01'],
  book: [
    'M12 7v14',
    'M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z',
  ],
  skipBack: ['M19 20 9 12l10-8v16Z', 'M5 19V5'],
  skipForward: ['m5 4 10 8-10 8V4Z', 'M19 5v14'],
  stop: ['M6 5h12a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z'],
  volume: [
    'M11 4.7a.7.7 0 0 0-1.2-.5L6.4 7.6A1.4 1.4 0 0 1 5.4 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.4a1.4 1.4 0 0 1 1 .4l3.4 3.4a.7.7 0 0 0 1.2-.5z',
    'M16 9a5 5 0 0 1 0 6',
    'M19.4 18.4a9 9 0 0 0 0-12.8',
  ],
  sparkles: [
    'm12 3-1.9 5.8a2 2 0 0 1-1.3 1.3L3 12l5.8 1.9a2 2 0 0 1 1.3 1.3L12 21l1.9-5.8a2 2 0 0 1 1.3-1.3L21 12l-5.8-1.9a2 2 0 0 1-1.3-1.3Z',
    'M5 3v4',
    'M19 17v4',
    'M3 5h4',
    'M17 19h4',
  ],
  sun: [
    'M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z',
    'M12 2v2',
    'M12 20v2',
    'm4.93 4.93 1.41 1.41',
    'm17.66 17.66 1.41 1.41',
    'M2 12h2',
    'M20 12h2',
    'm6.34 17.66-1.41 1.41',
    'm19.07 4.93-1.41 1.41',
  ],
  moon: ['M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z'],
  contrast: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z', 'M12 18a6 6 0 0 0 0-12v12Z'],
};

const SVG_NS = 'http://www.w3.org/2000/svg';

export function icon(name, size = 16) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', name === 'more' ? '3' : '2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('icon');
  for (const d of ICONS[name] || []) {
    const path = document.createElementNS(SVG_NS, 'path');
    path.setAttribute('d', d);
    svg.append(path);
  }
  return svg;
}

export function button(label, { kind = '', iconName, onClick, title, disabled } = {}) {
  return h(
    'button',
    { class: `btn ${kind}`.trim(), type: 'button', onClick, title, disabled },
    iconName ? icon(iconName) : null,
    label ? h('span', null, label) : null,
  );
}

export function iconButton(iconName, title, onClick, kind = '') {
  return h('button', { class: `icon-btn ${kind}`.trim(), type: 'button', title, 'aria-label': title, onClick }, icon(iconName));
}

// ───────────────────────── 弹窗 ─────────────────────────

const modalStack = [];

/**
 * @param {{ title: string, body: Node, footer?: Node | Node[], width?: number, onClose?: () => void }} options
 * @returns {{ close: () => void, el: HTMLElement }}
 */
export function openModal({ title, body, footer, width = 480, onClose }) {
  closeMenu();
  const previousFocus = document.activeElement;
  const dialog = h(
    'div',
    { class: 'modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': title, style: { width: `${width}px` } },
    h('div', { class: 'modal-head' }, h('h2', null, title), iconButton('x', L('关闭', 'Close'), () => close())),
    h('div', { class: 'modal-body' }, body),
    footer ? h('div', { class: 'modal-foot' }, footer) : null,
  );
  const backdrop = h('div', { class: 'backdrop' }, dialog);
  // 只有按下和抬起都在遮罩上才关：避免在输入框里拖选文字时松手到外面被误关
  let downOnBackdrop = false;
  backdrop.addEventListener('mousedown', (event) => {
    downOnBackdrop = event.target === backdrop;
  });
  backdrop.addEventListener('click', (event) => {
    if (downOnBackdrop && event.target === backdrop) close();
  });

  let closed = false;
  function close() {
    if (closed) return;
    closed = true;
    backdrop.remove();
    modalStack.splice(modalStack.indexOf(entry), 1);
    onClose?.();
    if (previousFocus instanceof HTMLElement) previousFocus.focus({ preventScroll: true });
  }
  const entry = { close, backdrop };
  modalStack.push(entry);
  document.body.append(backdrop);
  const first = dialog.querySelector('[autofocus], input:not([type=hidden]), textarea, select, button.primary');
  if (first instanceof HTMLElement) first.focus();
  return { close, el: dialog };
}

document.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape' || event.isComposing) return;
  if (closeMenu()) return;
  modalStack.at(-1)?.close();
});

export function hasOpenModal() {
  return modalStack.length > 0;
}

/** @returns {Promise<boolean>} */
export function confirmDialog({ title, message, confirmLabel = L('确定', 'OK'), danger = false }) {
  return new Promise((resolve) => {
    let result = false;
    const modal = openModal({
      title,
      width: 400,
      body: h('p', { class: 'confirm-text' }, message),
      footer: [
        button(L('取消', 'Cancel'), { onClick: () => modal.close() }),
        button(confirmLabel, {
          kind: danger ? 'danger' : 'primary',
          onClick: () => {
            result = true;
            modal.close();
          },
        }),
      ],
      onClose: () => resolve(result),
    });
  });
}

// ───────────────────────── 下拉菜单 ─────────────────────────

let openedMenu = null;

export function closeMenu() {
  if (!openedMenu) return false;
  openedMenu.remove();
  openedMenu = null;
  return true;
}

/** 在 anchor 旁边弹出一块浮层（同一时间只有一个）。点外面、按 Esc、窗口失焦都会关掉。 */
export function openPopover(anchor, content) {
  closeMenu();
  const menu = h('div', { class: 'menu' }, content);
  document.body.append(menu);
  const rect = anchor.getBoundingClientRect();
  const left = Math.min(rect.left, window.innerWidth - menu.offsetWidth - 8);
  const below = rect.bottom + 4 + menu.offsetHeight <= window.innerHeight - 8;
  setStyle(menu, { left: `${Math.max(8, left)}px`, top: `${below ? rect.bottom + 4 : rect.top - 4 - menu.offsetHeight}px` });
  openedMenu = menu;
  return menu;
}

/**
 * @param {HTMLElement} anchor
 * @param {Array<{ label: string, iconName?: string, danger?: boolean, onClick: () => void } | 'separator'>} items
 */
export function openMenu(anchor, items) {
  const menu = openPopover(
    anchor,
    items.map((item) =>
      item === 'separator'
        ? h('div', { class: 'menu-sep' })
        : h(
            'button',
            {
              class: `menu-item ${item.danger ? 'danger' : ''}`,
              type: 'button',
              role: 'menuitem',
              onClick: () => {
                closeMenu();
                item.onClick();
              },
            },
            item.iconName ? icon(item.iconName, 15) : null,
            h('span', null, item.label),
          ),
    ),
  );
  menu.setAttribute('role', 'menu');
}

document.addEventListener(
  'mousedown',
  (event) => {
    if (openedMenu && !openedMenu.contains(event.target)) closeMenu();
  },
  true,
);
window.addEventListener('blur', closeMenu);

// ───────────────────────── 提示条 ─────────────────────────

let toastHost = null;

/**
 * @param {string} message
 * @param {{ kind?: 'info' | 'error', action?: { label: string, onClick: () => void }, duration?: number }} [options]
 */
export function toast(message, { kind = 'info', action, duration = 3200 } = {}) {
  if (!toastHost) {
    toastHost = h('div', { class: 'toast-host', 'aria-live': 'polite' });
    document.body.append(toastHost);
  }
  const el = h('div', { class: `toast ${kind}` }, h('span', null, message));
  if (action) {
    el.append(
      h(
        'button',
        {
          class: 'toast-action',
          type: 'button',
          onClick: () => {
            action.onClick();
            el.remove();
          },
        },
        action.label,
      ),
    );
  }
  toastHost.append(el);
  setTimeout(() => el.remove(), action ? Math.max(duration, 6000) : duration);
  return el;
}

// ───────────────────────── 表单控件 ─────────────────────────

/** 开关。返回的元素上有 set(checked) 方法，用于外部状态变化时同步。 */
export function toggle(checked, onChange, label) {
  const input = h('input', {
    type: 'checkbox',
    class: 'switch',
    role: 'switch',
    checked,
    'aria-label': label,
    onChange: () => onChange(input.checked),
  });
  input.set = (value) => {
    input.checked = !!value;
  };
  return input;
}

/**
 * 分段选择。
 * @param {Array<{ value: any, label: string, title?: string }>} options
 */
export function segmented(options, value, onChange) {
  const root = h('div', { class: 'segmented', role: 'radiogroup' });
  const buttons = options.map((option) =>
    h(
      'button',
      {
        type: 'button',
        role: 'radio',
        title: option.title,
        onClick: () => {
          root.set(option.value);
          onChange(option.value);
        },
      },
      option.label,
    ),
  );
  root.append(...buttons);
  root.set = (next) => {
    buttons.forEach((btn, i) => {
      const on = options[i].value === next;
      btn.classList.toggle('on', on);
      btn.setAttribute('aria-checked', String(on));
    });
  };
  root.set(value);
  return root;
}

/**
 * 带数值显示的滑块。拖动过程中持续回调 onInput。
 * 双击滑块可恢复默认值（传入 defaultValue 时），并弹带「撤销」的提示条。
 * @param {{ min: number, max: number, step?: number, value: number, defaultValue?: number, format: (v: number) => string, onInput: (v: number) => void, label: string }} options
 */
export function slider({ min, max, step = 1, value, defaultValue, format, onInput, label }) {
  const output = h('output', { class: 'slider-value' }, format(value));
  const input = h('input', {
    type: 'range',
    min,
    max,
    step,
    value,
    'aria-label': label,
    title: defaultValue != null ? L('双击滑块恢复默认', 'Double-click to reset to default') : undefined,
    onInput: () => {
      // 恢复默认后又动了滑块：提示条里的撤销作废并收起，免得把新值盖掉
      dropUndo();
      const v = Number(input.value);
      output.textContent = format(v);
      paint();
      onInput(v);
    },
    // 双击的头两下点击可能已经把滑块挪了位置：记住每次按下前的值，撤销时回到双击之前那一刻。
    // 用 mousedown 的 detail（系统按自己的双击速度数的连击序号），pointerdown 的 detail 恒为 0
    onMousedown: (e) => presses.press(e.detail, Number(input.value)),
    onDblclick: () => {
      if (defaultValue == null || input.disabled) return;
      const before = presses.beforeDoubleClick(Number(input.value));
      dropUndo();
      setValue(defaultValue);
      if (Math.abs(before - defaultValue) < 1e-9) return;
      undoToast = toast(L(`已将「${label}」恢复为默认`, `${label} reset to default`), {
        duration: 6000,
        action: { label: L('撤销', 'Undo'), onClick: resetUndo.offer(() => setValue(before)) },
      });
    },
  });
  const presses = createPressHistory();
  const resetUndo = createResetUndo();
  let undoToast = null;
  const dropUndo = () => {
    resetUndo.invalidate();
    undoToast?.remove();
    undoToast = null;
  };
  const setValue = (v) => {
    input.value = String(v);
    output.textContent = format(v);
    paint();
    onInput(v);
  };
  // 已划过的部分着色
  const paint = () => input.style.setProperty('--fill', `${((Number(input.value) - min) / (max - min)) * 100}%`);
  paint();
  const track = h(
    'div',
    { class: 'slider-track' },
    input,
    defaultValue != null
      ? h('span', {
          class: 'slider-default-mark',
          style: { left: `${((defaultValue - min) / (max - min)) * 100}%` },
          'aria-hidden': 'true',
        })
      : null,
  );
  const root = h('div', { class: 'slider' }, track, output);
  root.set = (next) => {
    if (document.activeElement === input) return;
    input.value = next;
    output.textContent = format(Number(next));
    paint();
  };
  root.setDisabled = (disabled) => {
    input.disabled = !!disabled;
    root.classList.toggle('is-disabled', !!disabled);
  };
  return root;
}

export function select(options, value, onChange, label) {
  const el = h(
    'select',
    { class: 'select', 'aria-label': label, onChange: () => onChange(el.value) },
    options.map((o) => h('option', { value: String(o.value) }, o.label)),
  );
  el.value = String(value);
  el.set = (next) => {
    el.value = String(next);
  };
  return el;
}

export function formatNumber(n) {
  return Number(n).toLocaleString(IS_EN ? 'en-US' : 'zh-CN');
}
