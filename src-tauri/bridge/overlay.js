// 弹幕覆盖层：window.overlayApi（原 preload/overlay.cjs）
(() => {
  const wr = window.__wr;
  const listen = (channel) => (callback) => {
    wr.on(channel, callback);
  };
  const send = (channel, ...args) => wr.send(channel, ...args);
  Object.defineProperty(window, 'overlayApi', {
    value: Object.freeze({
      onSettings: listen('overlay:settings'),
      onSpawn: listen('overlay:spawn'),
      onCursor: listen('overlay:cursor'),
      onCardRect: listen('overlay:card-rect'),
      onHoverDismiss: listen('overlay:hover-dismiss'),
      onDismiss: listen('overlay:dismiss'),
      onNotice: listen('overlay:notice'),
      onBook: listen('overlay:book'),
      onBookSegment: listen('overlay:book-segment'),
      onBookPin: listen('overlay:book-pin'),

      ready: () => send('overlay:ready'),
      shown: (cardId) => send('overlay:shown', cardId),
      gone: (cardId) => send('overlay:gone', cardId),
      part: (cardId, part) => send('overlay:part', { id: cardId, part }),
      hoverStart: (payload) => send('overlay:hover-start', payload),
      hoverEnd: () => send('overlay:hover-end'),
      speak: (cardId) => send('overlay:speak', cardId),
      bounce: () => send('overlay:bounce'),
      bookNext: (session) => send('overlay:book-next', { session }),
      bookShown: (session, seq) => send('overlay:book-shown', { session, seq }),
      bookDone: (session, seq) => send('overlay:book-done', { session, seq }),
      bookHold: (session, hold) => send('overlay:book-hold', { session, ...hold }),
    }),
  });
})();
