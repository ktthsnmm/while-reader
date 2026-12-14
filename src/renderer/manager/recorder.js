// 快捷键录制按钮：点一下开始录，按下新的组合键就换成它；Esc 取消，Delete 清掉不设。
// 弹幕设置页和读书页的几个全局快捷键都用它。

import { h } from './dom.js';
import { acceleratorFromEvent, prettyShortcut } from './shortcut.js';
import { L } from '../../shared/i18n.js';

/**
 * @param {{
 *   api: object,
 *   platform: string,
 *   get: () => string,
 *   ok: () => boolean,
 *   onChange: (accelerator: string) => void,
 * }} options get：现在设的组合键（空字符串 = 没设）；ok：它在系统里登记上没有；onChange：用户录了新的（或者清掉了）
 * @returns {{ button: HTMLElement, warn: HTMLElement, render: () => void, stop: () => void }}
 *   warn 是「注册失败」的提示，放在这一行的说明里；外部状态变了调 render；离开页面前调 stop
 */
export function shortcutRecorder({ api, platform, get, ok, onChange }) {
  let recording = false;
  const button = h('button', { class: 'recorder', type: 'button' });
  const warn = h('div', { class: 'set-warn', hidden: true }, L(
      '这个组合键注册失败：可能已被别的应用占用，或者和另一个快捷键设成一样的了。换一个试试。',
      'This shortcut could not be registered. Another app may be using it, or it matches another shortcut. Try a different one.',
    ));
  function render() {
    const accelerator = get();
    button.classList.toggle('recording', recording);
    button.textContent = recording ? L('按下新的组合键…', 'Press new shortcut…') : accelerator ? prettyShortcut(accelerator, platform) : L('未设置', 'Not set');
    warn.hidden = recording || !accelerator || ok();
  }
  function stop() {
    if (!recording) return;
    recording = false;
    api.suspendShortcut(false);
    render();
  }
  button.addEventListener('click', () => {
    if (recording) {
      stop();
      return;
    }
    recording = true;
    // 录制期间先停用现有的快捷键，否则按下它会直接触发
    api.suspendShortcut(true);
    render();
  });
  button.addEventListener('blur', stop);
  button.addEventListener('keydown', (event) => {
    if (!recording) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') {
      stop();
      return;
    }
    const cleared = event.key === 'Backspace' || event.key === 'Delete';
    const accelerator = cleared ? '' : acceleratorFromEvent(event);
    if (accelerator == null) return; // 还只按着修饰键
    stop();
    onChange(accelerator);
    render();
  });
  return { button, warn, render, stop };
}
