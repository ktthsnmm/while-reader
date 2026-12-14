// 页面和 Rust 之间的桥（Electron 版的 preload 换成了这个）。每个窗口在页面脚本之前注入一次。
//   页面 → Rust：__wr.call(频道, ...参数) 等回话；__wr.send(频道, ...参数) 不等
//   Rust → 页面：Rust 那边执行 __wr.emit(频道, 内容)，交给 __wr.on(频道, 回调) 登记的回调
(() => {
  if (window.__wr) return;
  const listeners = new Map();
  const invoke = (cmd, args, options) => window.__TAURI_INTERNALS__.invoke(cmd, args, options);
  // 出错时页面拿到的是 Error（和 Electron 的 ipcRenderer.invoke 一样有 message），不是光秃秃的字符串
  const asError = (err) => (err instanceof Error ? err : new Error(typeof err === 'string' ? err : JSON.stringify(err)));
  Object.defineProperty(window, '__wr', {
    value: Object.freeze({
      invoke: (cmd, args, options) => invoke(cmd, args, options).catch((err) => Promise.reject(asError(err))),
      call: (channel, ...args) => invoke('ipc', { channel, args }).catch((err) => Promise.reject(asError(err))),
      send: (channel, ...args) => {
        invoke('ipc', { channel, args, oneway: true }).catch((err) => console.error(`[bridge] ${channel}`, err));
      },
      on: (channel, callback) => {
        if (!listeners.has(channel)) listeners.set(channel, new Set());
        listeners.get(channel).add(callback);
        return () => listeners.get(channel)?.delete(callback);
      },
      emit: (channel, payload) => {
        for (const callback of listeners.get(channel) ?? []) {
          try {
            callback(payload);
          } catch (err) {
            console.error(err);
          }
        }
      },
    }),
  });
})();
