// 悬停详情卡片：window.cardApi（原 preload/card.cjs）
(() => {
  const wr = window.__wr;
  Object.defineProperty(window, 'cardApi', {
    value: Object.freeze({
      onShow: (callback) => {
        wr.on('card:show', callback);
      },
      ready: () => wr.send('card:ready'),
      size: (token, width, height) => wr.send('card:size', { token, width, height }),
      mark: (token, action) => wr.send('card:mark', { token, action }),
      speak: (token) => wr.send('card:speak', { token }),
    }),
  });
})();
