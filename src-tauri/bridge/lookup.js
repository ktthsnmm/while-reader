// 查词小窗（原 preload/lookup.cjs）。这个窗口里装的不是我们自己的页面，而是课堂播放器的查词页面。
// 所以这里不往页面里放任何接口，只在页面和 Rust 之间转消息；页面发来什么，Rust 那头逐条核对（见 wr_core::lookup 的 reader_message）。
// 页面加载好了没有，Rust 那头看 Tauri 的 on_page_load，不用这里报。
(() => {
  if (window.__wrLookup) return;
  Object.defineProperty(window, '__wrLookup', { value: true });
  const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
  // 页面 → Rust：页面把消息发给它自己这个窗口，带着 from: 'reader'
  window.addEventListener('message', (event) => {
    if (event.source === window && event.data && event.data.from === 'reader') invoke('lookup_msg', { msg: event.data }).catch(() => {});
  });
  // Rust → 页面：Rust 那边执行 __wrLookupSend(消息)
  Object.defineProperty(window, '__wrLookupSend', {
    value: (message) => window.postMessage({ from: 'host', ...message }, location.origin),
  });
})();
