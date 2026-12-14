// 快捷键：Electron 的 accelerator 字符串（如 "Control+Alt+D"）与界面显示、键盘事件之间的转换。

const MAC_SYMBOLS = { Command: '⌘', Control: '⌃', Alt: '⌥', Shift: '⇧' };
const WIN_NAMES = { Command: 'Win', Control: 'Ctrl', Alt: 'Alt', Shift: 'Shift' };

/** "Control+Alt+D" → "⌃⌥D"（macOS）或 "Ctrl+Alt+D"（Windows） */
export function prettyShortcut(accelerator, platform) {
  const mac = platform === 'darwin';
  const parts = accelerator.split('+').map((part) => (mac ? MAC_SYMBOLS[part] : WIN_NAMES[part]) || part);
  return mac ? parts.join('') : parts.join('+');
}

const CODE_NAMES = {
  Space: 'Space',
  Enter: 'Enter',
  Tab: 'Tab',
  Backspace: 'Backspace',
  Delete: 'Delete',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  Backquote: '`',
};

/**
 * 把一次按键变成 accelerator。只按了修饰键、或者没有带修饰键的普通键，返回 null。
 * 用 event.code 而不是 event.key：按住 Option 时 key 会变成 "∂" 这类字符。
 * @param {KeyboardEvent} event
 */
export function acceleratorFromEvent(event) {
  const { code } = event;
  let key = CODE_NAMES[code];
  if (!key) {
    if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
    else if (/^Digit\d$/.test(code)) key = code.slice(5);
    else if (/^F\d{1,2}$/.test(code)) key = code;
    else return null;
  }
  const mods = [];
  if (event.metaKey) mods.push('Command');
  if (event.ctrlKey) mods.push('Control');
  if (event.altKey) mods.push('Alt');
  if (event.shiftKey) mods.push('Shift');
  const isFunctionKey = /^F\d{1,2}$/.test(key);
  // 只有 Shift 不算：Shift+D 就是打字
  if (!isFunctionKey && !mods.some((m) => m !== 'Shift')) return null;
  return [...mods, key].join('+');
}
