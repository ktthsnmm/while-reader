// 朗读窗口（不显示）：window.speechApi（原 preload/speech.cjs）
(() => {
  const wr = window.__wr;
  /** base64 → Uint8Array */
  const bytes = (base64) => {
    const binary = atob(base64);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i);
    return out;
  };
  Object.defineProperty(window, 'speechApi', {
    value: Object.freeze({
      /** 主进程交来一组要依次读的东西：系统语音读的文字，或者现成的音频 */
      onPlay: (callback) => {
        wr.on('speech:play', (payload) => {
          // 在线语音的音频在 JSON 里是 base64：还原成原来 preload 交给页面的 Uint8Array
          const items = (payload?.items ?? []).map((item) =>
            item?.kind === 'audio' && typeof item.data === 'string' ? { ...item, data: bytes(item.data) } : item,
          );
          return callback({ ...payload, items });
        });
      },
      /** 马上要读了：先把出声的设备叫醒，并让它醒 ms 这么久 */
      onWake: (callback) => {
        wr.on('speech:wake', callback);
      },
      onCancel: (callback) => {
        wr.on('speech:cancel', () => callback());
      },
      ready: () => wr.send('speech:ready'),
      /** 第一句真的开始出声了 */
      started: (token) => wr.send('speech:started', token),
      /** 这一组读完了（或者被打断了）；spoke：有没有哪一句真的读出来 */
      done: (token, spoke) => wr.send('speech:done', { token, spoke }),
    }),
  });
})();
