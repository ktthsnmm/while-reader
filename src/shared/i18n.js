// 界面语言：zh（简体中文，默认）或 en（英文）。
//
// 每个窗口打开时，Rust 先在页面里放好 window.__WR_LANG（见 src-tauri/src/helpers.rs 的 lang_script）；
// 设置里改了界面语言要重启才生效，所以页面打开后语言不会再变。
// 中文是原文，英文译文写在旁边：L('已眼熟', 'Familiar')。没有 __WR_LANG（比如 node 跑测试）就是中文，输出和以前一样。

export const LANG = globalThis.__WR_LANG === 'en' ? 'en' : 'zh';
export const IS_EN = LANG === 'en';

/** 按界面语言二选一 */
export const L = (zh, en) => (IS_EN ? en : zh);

/** 数字后面的名词要不要加 s（只给英文用）：plural(3, 'card') → 'cards' */
export const plural = (n, word, many = `${word}s`) => (Number(n) === 1 ? word : many);

if (typeof document !== 'undefined' && document.documentElement) {
  document.documentElement.lang = IS_EN ? 'en' : 'zh-CN';
}
