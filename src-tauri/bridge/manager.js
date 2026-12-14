// 管理窗口：window.api（原 preload/manager.cjs）
(() => {
  const wr = window.__wr;
  const METHODS = [
    'getState', 'getCards', 'createDeck', 'updateDeck', 'deleteDeck', 'resetDeck', 'importCards', 'addCard', 'updateCard',
    'deleteCards', 'setCardsState', 'exportDeck', 'revealFile', 'speakSample', 'speakCard', 'prepareSpeech', 'updateSettings',
    'snooze', 'resume', 'preview', 'suspendShortcut', 'openDataDir', 'restart', 'getBookChapter', 'updateBook', 'deleteBook',
    'readBook', 'readerControl', 'lookupStatus', 'openLookupPlayer', 'lookupExplain', 'lookupSave', 'lookupSaved', 'selectAccess',
    'updateCheck', 'updateInstall', 'openSupport',
    'wordlistCatalog', 'addWordlist',
  ];
  const api = {};
  for (const name of METHODS) api[name] = (...args) => wr.call(`wr:${name}`, ...args);

  // pdf.js 要的数据文件：二进制，直接回字节
  api.pdfAsset = async (kind, filename) => new Uint8Array(await wr.invoke('pdf_asset', { kind, filename }));
  // Excel 表格：把字节原样交过去
  api.readXlsx = (bytes) => {
    if (!(bytes instanceof Uint8Array)) return Promise.resolve({ ok: false, code: 'broken', message: '读取文件失败。' });
    return wr.invoke('read_xlsx', bytes);
  };

  // 拖进窗口的文件：WebKit 不告诉页面它在磁盘上的路径，所以这里给它发个号，导入时按号把文件内容交过去
  const dropped = new Map();
  let nextFile = 1;
  api.pathForFile = (file) => {
    if (!(file instanceof File)) return '';
    const token = `wr-file:${nextFile++}`;
    dropped.set(token, file);
    return token;
  };
  api.importBook = async (file) => {
    const picked = typeof file === 'string' ? dropped.get(file) : null;
    if (!picked) return wr.call('wr:importBook');
    dropped.delete(file);
    let bytes;
    try {
      bytes = new Uint8Array(await picked.arrayBuffer());
    } catch {
      return { ok: false, reason: 'unreadable', message: '读不了这个文件。' };
    }
    return wr.invoke('import_book', bytes, { headers: { 'x-file-name': encodeURIComponent(picked.name) } });
  };

  /** 订阅推送的事件（状态更新、页面跳转等），返回取消订阅的函数。 */
  api.onEvent = (callback) => wr.on('wr:event', callback);

  Object.defineProperty(window, 'api', { value: Object.freeze(api) });
})();
