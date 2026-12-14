// 读书（Beta）页面：一本书的目录和正文（点哪一段就从哪一段读）、暂停 / 后退 / 收起这些操作，以及阅读带的外观和节奏。
// 书的正文本身不在这里滚——它在屏幕上的弹幕层里滚（renderer/overlay/book-lane.js），这里是「遥控器」和「书签」。
// 正文那一栏换成查词页面（自带的，或者课堂播放器开着时用它的）：点一个词、圈一个词组就能查（见 shared/lookup.js）；用不了就是纯文字的列表。

import { plainText, segmentParagraph } from '../../shared/book-text.js';
import { DEFAULT_SETTINGS } from '../../shared/defaults.js';
import { L, plural } from '../../shared/i18n.js';
import { lookupPageUrl, readerMessage } from '../../shared/lookup.js';
import { SPEECH_LANGS, speechLangLabel } from '../../shared/speech.js';
import { applyBookStyle, bookSpeed, buildBookItem } from '../shared/book-item.js';
import { button, clear, confirmDialog, formatNumber, h, icon, iconButton, openMenu, segmented, select, slider, toast, toggle } from './dom.js';
import { shortcutRecorder } from './recorder.js';
import {
  applyWithUndo,
  createBgSwitcher,
  createPresetBar,
  createSearchNav,
  modifiedKeys,
  presetToastText,
  resetConfirmLabel,
  resetToastText,
  settingRow,
  settingSection,
} from './settings-ui.js';

/** 预览里滚的句子：书的正文还没取到时先用这几句 */
const PREVIEW_SAMPLES = {
  zh: ['这是阅读带的样子。', '速度、字号、字距都可以在下面调，', '调到自己看着最舒服为止。'],
  ja: ['これは読書バンドのプレビューです。', '速さや文字の大きさは下で調整できます。'],
  en: ['This is what the reading band looks like.', 'Tune the speed, size and spacing below', 'until it feels comfortable to read.'],
};

/** 查词页面嵌进来之后这么久还没准备好，就退回纯文字的列表 */
const LOOKUP_READY_TIMEOUT_MS = 8000;
/** 播放器没开的时候，隔这么久再问一次它开了没有 */
const LOOKUP_RECHECK_MS = 5000;
/** 帮用户打开播放器之后，一秒问一次、最多问这么多次它起来了没有 */
const LOOKUP_OPEN_TRIES = 20;
const TIP_PLAIN = L('点正文里的哪一段，就从哪一段开始读', 'Click a paragraph in the text to start reading from there');
const TIP_LOOKUP = L('点一个词、圈一个词组就能查词典 · 每段左边的 ▶ 是从这一段开始读', 'Click a word or select a phrase to look it up · the ▶ left of each paragraph starts reading from it');
/** 正文上面那一条提示：查词现在为什么用不了、能做什么 */
const LOOKUP_NOTES = {
  offline: { text: L('课堂播放器没开，正文里查不了词。打开它之后，这里可以直接点词查词。', 'School Player is not open, so words in the text cannot be looked up. Once it is open, you can click a word here to look it up.'), action: L('打开课堂播放器', 'Open School Player') },
  opening: { text: L('正在打开课堂播放器…', 'Opening School Player…'), action: L('打开课堂播放器', 'Open School Player'), busy: true },
  failed: { text: L('课堂播放器没能启动起来。到 lecture-player 文件夹里双击「启动播放器.command」把它打开，这里会自己接上。', 'School Player could not start. Open the lecture-player folder and double-click “启动播放器.command” to launch it. This page will connect by itself.'), action: L('再试一次', 'Try again') },
  down: { text: L('课堂播放器停了，现在查不了词。', 'School Player has stopped, so words cannot be looked up right now.'), action: L('打开课堂播放器', 'Open School Player') },
  broken: { text: L('课堂播放器开着，但它的查词页面打不开，先用不带查词的正文。', 'School Player is running, but its lookup page cannot be opened. Showing the text without lookup for now.'), action: L('再试一次', 'Try again') },
};

const percent = (progress) => `${Math.round((Number(progress) || 0) * 100)}%`;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function charsLabel(chars) {
  return chars >= 10_000 ? L(`约 ${(chars / 10_000).toFixed(chars >= 100_000 ? 0 : 1)} 万字`, `about ${formatNumber(Math.round(chars / 1000))}k characters`) : L(`${formatNumber(chars)} 字`, `${formatNumber(chars)} ${plural(chars, 'character')}`);
}

/** 书架上一本书都没有时的页面。 */
export function bookEmpty(ctx) {
  return h(
    'div',
    { class: 'empty book-empty' },
    h('div', { class: 'empty-art' }, icon('book', 30)),
    h('h2', null, L('读书', 'Reading'), h('span', { class: 'badge beta' }, 'Beta')),
    h(
      'p',
      null,
      L('把 EPUB 电子书导入进来，正文会一句一句排成一条，从屏幕上匀速滚过去：一次只看一行，不用自己找读到哪了。', 'Import an EPUB book and its text is laid out sentence by sentence in a single strip that scrolls across your screen at a steady pace. You only look at one line at a time and never have to find your place.'),
    ),
    h('p', null, L('字号、字距、速度、底色都可以调，还能让它跟着读出声。给看大段文字容易串行、走神的人准备的（阅读障碍、ADHD）。', 'Font size, letter spacing, speed and background are all adjustable, and it can read aloud as it goes. Made for people who lose their place or drift off when reading long passages (dyslexia, ADHD).')),
    h('div', { class: 'empty-actions' }, button(L('导入 EPUB 电子书…', 'Import EPUB book…'), { kind: 'primary', iconName: 'import', onClick: () => ctx.importBook() })),
    h('p', { class: 'book-empty-note' }, L('也可以把 .epub 文件直接拖进这个窗口。漫画、扫描版这类没有文字的书读不了。', 'You can also drag an .epub file into this window. Books without real text, such as comics and scans, cannot be read.')),
  );
}

/**
 * @param {HTMLElement} root
 * @param {object} ctx
 * @param {string} bookId
 */
export function mountBookView(root, ctx, bookId) {
  let state = ctx.getState();
  // 用默认值垫底：主进程和这个页面的版本不一致时（开发中常见），缺的设置项也有值可用
  let s = { ...DEFAULT_SETTINGS, ...state.settings };
  const { env } = state;
  let destroyed = false;
  /** @type {'text' | 'settings'} */
  let tab = 'text';
  const book = () => state.books.find((b) => b.id === bookId);
  const mine = () => state.reading?.bookId === bookId;

  // ───────── 提交设置的改动（和弹幕设置页一样：拖滑块时攒一下再发）─────────

  let pending = {};
  let sendTimer = 0;
  function change(patch) {
    s = { ...s, ...patch };
    Object.assign(pending, patch);
    onLocalChange(Object.keys(patch));
    if (!sendTimer) sendTimer = setTimeout(flush, 60);
  }
  function flush() {
    sendTimer = 0;
    const patch = pending;
    pending = {};
    if (Object.keys(patch).length) ctx.call('updateSettings', patch).catch(() => {});
  }

  // ───────── 头部：书名、进度、操作 ─────────

  const titleEl = h('h1', { class: 'book-title' });
  const metaEl = h('div', { class: 'book-meta' });
  const progressText = h('span', { class: 'book-progress-text' });
  const progressFill = h('div', { class: 'book-progress-fill' });
  const actions = h('div', { class: 'book-actions' });
  const leftText = h('span');
  const leftBanner = h(
    'div',
    { class: 'book-left', hidden: true },
    icon('info', 15),
    leftText,
    button(L('回到离开前读到的地方', 'Back to where you left off'), { onClick: () => control('left') }),
  );
  const moreBtn = iconButton('more', L('更多', 'More'), () =>
    openMenu(moreBtn, [{ label: L('从书架上删除这本书', 'Remove this book from the shelf'), iconName: 'trash', danger: true, onClick: removeBook }]),
  );
  let actionsKey = '';

  async function read(pos) {
    const result = await ctx.call('readBook', bookId, pos ?? null);
    if (!result.ok) toast(L('这本书的正文读不出来了（文件可能被删了）。从书架上删掉它，再导入一次。', 'The text of this book cannot be read (the file may have been deleted). Remove it from the shelf and import it again.'), { kind: 'error', duration: 8000 });
  }
  const control = (action) => ctx.call('readerControl', action).catch(() => {});

  async function removeBook() {
    const b = book();
    if (!b) return;
    const yes = await confirmDialog({
      title: L(`删除《${b.title}》？`, `Remove “${b.title}”?`),
      message: L('只是从 While Reader 的书架上拿掉（连同读到哪了的记录），你电脑上原来的 EPUB 文件不受影响。', 'This only removes it from the While Reader shelf (along with your reading position). The original EPUB file on your computer is not affected.'),
      confirmLabel: L('删除', 'Remove'),
      danger: true,
    });
    if (yes) await ctx.call('deleteBook', bookId);
  }

  function renderHead() {
    const b = book();
    if (!b) return;
    titleEl.textContent = b.title;
    clear(metaEl).append(
      ...[b.author, L(`${b.chapters.length} 章`, `${b.chapters.length} ${plural(b.chapters.length, 'chapter')}`), charsLabel(b.chars)].filter(Boolean).map((text) => h('span', null, text)),
    );
    const chapter = b.chapters[b.pos.ch]?.title ?? '';
    progressText.textContent = b.finished
      ? L('读完了', 'Finished')
      : b.progress > 0 || mine()
        ? L(`读到 ${percent(b.progress)} · ${chapter}`, `${percent(b.progress)} read · ${chapter}`)
        : L('还没开始读', 'Not started');
    progressFill.style.width = b.finished ? '100%' : percent(b.progress);

    // 按钮只在情况变了的时候重建，免得读的时候每秒重画一遍
    const reading = state.reading;
    const label = b.finished ? L('重新读一遍', 'Read again') : b.progress > 0 ? L('接着读', 'Continue reading') : L('开始读', 'Start reading');
    const key = mine() ? `mine:${reading.state}` : `other:${label}:${reading.state === 'off'}`;
    if (key !== actionsKey) {
      actionsKey = key;
      clear(actions);
      if (mine()) {
        const paused = reading.state === 'paused';
        actions.append(
          button(paused ? L('继续', 'Resume') : L('暂停', 'Pause'), { kind: 'primary', iconName: paused ? 'play' : 'pause', onClick: () => control('toggle') }),
          iconButton('skipBack', L('后退一句：从屏幕上最左边那句的前一句重新滚', 'Back one sentence: restart from the sentence before the leftmost one on screen'), () => control('back')),
          iconButton('skipForward', L('前进一句：屏幕上这几句跳过去', 'Forward one sentence: skip the sentences currently on screen'), () => control('forward')),
          button(L('收起', 'Put away'), { iconName: 'stop', title: L('把书收起来，接着飘词库弹幕。读到哪了会记住', 'Put the book away and go back to the floating words. Your place is remembered'), onClick: () => control('stop') }),
        );
      } else {
        actions.append(
          button(label, {
            kind: 'primary',
            iconName: 'play',
            title: reading.state === 'off' ? L('正文会从屏幕上滚过去；读书的时候词库弹幕先不飘', 'The text scrolls across the screen. Floating words pause while you read') : L('换成读这一本', 'Switch to reading this book'),
            onClick: () => read(),
          }),
        );
      }
      actions.append(moreBtn);
    }

    const left = mine() ? reading.left : null;
    leftBanner.hidden = !left;
    if (left) leftText.textContent = L(
      `你走开之后，书又自己往后滚了大约 ${left.minutes} 分钟（离开前读到「${left.chapter}」）。`,
      `After you stepped away, the book kept scrolling for about ${left.minutes} ${plural(left.minutes, 'minute')} (you left off at “${left.chapter}”).`,
    );
  }

  // ───────── 正文：目录 + 段落 ─────────

  const tocEl = h('nav', { class: 'book-toc', 'aria-label': L('目录', 'Contents') });
  // 段落列表在问到「课堂播放器在不在」之前先不露面：在的话这一栏直接就是查词页面，省得先出列表再换一下
  const parasEl = h('div', { class: 'book-paras', hidden: true });
  let shownChapter = -1;
  /** 上一次看到的「读到第几章」：书读到下一章时，正文跟着翻过去（如果用户正看着的就是在读的那一章） */
  let nowChapter = -1;
  let loadSeq = 0;
  /** 已经取到的章节正文（预览也用） */
  const chapterCache = new Map();

  async function loadChapter(index) {
    if (chapterCache.has(index)) return chapterCache.get(index);
    const chapter = await ctx.call('getBookChapter', bookId, index);
    if (chapter) {
      if (chapterCache.size > 6) chapterCache.clear();
      chapterCache.set(index, chapter);
    }
    return chapter;
  }

  function renderToc() {
    const b = book();
    if (!b) return;
    clear(tocEl).append(
      ...b.chapters.map((chapter, i) =>
        h(
          'button',
          {
            class: `toc-item ${i === shownChapter ? 'active' : ''} ${i === b.pos.ch && !b.finished ? 'now' : ''} ${b.finished || i < b.pos.ch ? 'done' : ''}`,
            type: 'button',
            title: chapter.title,
            onClick: () => showChapter(i),
          },
          h('span', { class: 'toc-title' }, chapter.title),
          i === b.pos.ch && !b.finished ? h('span', { class: 'toc-mark' }, L('读到这', 'You are here')) : null,
        ),
      ),
    );
  }

  async function showChapter(index, { toNow = false } = {}) {
    const b = book();
    if (!b) return;
    shownChapter = Math.min(Math.max(0, index), b.chapters.length - 1);
    renderToc();
    tocEl.querySelector('.toc-item.active')?.scrollIntoView({ block: 'nearest' });
    const seq = ++loadSeq;
    let chapter = null;
    try {
      chapter = await loadChapter(shownChapter);
    } catch {
      chapter = null;
    }
    if (destroyed || seq !== loadSeq) return;
    clear(parasEl);
    if (!chapter) {
      parasEl.append(h('div', { class: 'book-missing' }, L('这一章的正文读不出来了（文件可能被删了）。从书架上删掉这本书，再导入一次。', 'The text of this chapter cannot be read (the file may have been deleted). Remove the book from the shelf and import it again.')));
      return;
    }
    const heads = new Set(chapter.heads);
    const lang = b.speechLang;
    parasEl.append(
      ...chapter.paras.map((para, i) => h('p', { class: heads.has(i) ? 'para head' : 'para', lang, dataset: { para: String(i) } }, plainText(para))),
    );
    parasEl.scrollTop = 0;
    markNow({ scroll: toNow });
    sendChapter({ scroll: toNow });
  }

  /** 把「读到这一段」标出来。 */
  function markNow({ scroll = false } = {}) {
    const b = book();
    parasEl.querySelector('.para.now')?.classList.remove('now');
    if (!b || b.finished || b.pos.ch !== shownChapter) return;
    const el = parasEl.querySelector(`.para[data-para="${b.pos.para}"]`);
    if (!el) return;
    el.classList.add('now');
    if (scroll) el.scrollIntoView({ block: 'center' });
  }

  // 点哪一段，就从哪一段开始读
  parasEl.addEventListener('click', (event) => {
    const el = event.target instanceof Element ? event.target.closest('.para') : null;
    // 正在选字（想复制一句）的话不算点击
    if (!el || window.getSelection()?.toString()) return;
    read({ ch: shownChapter, para: Number(el.dataset.para) || 0, seg: 0 });
  });

  // ───────── 正文里查词：课堂播放器开着的时候，正文那一栏换成它的查词页面 ─────────
  // 那个页面自己分词，点一个词、圈一个词组就能查，还能收藏成生词；「点一下」既然给了查词，从哪一段开始读就改成每段左边的 ▶。
  // 上面那个纯文字的列表一直留着、一直跟着换章节：播放器没开、页面打不开，随时退回去。

  const lookup = {
    /** 嵌进来的查词页面（没在用就是 null） */
    frame: null,
    /** 它在哪 */
    origin: null,
    /** 哪一种：'ai'（自带的）或者 'player'（课堂播放器的） */
    source: null,
    /** 页面说它准备好了 */
    ready: false,
    /** 用户正在页面里查词（圈着字、开着词典卡片） */
    busy: false,
    /** 页面说播放器的服务停了，还没回来 */
    down: false,
    /** 页面打不开（播放器开着，却等不到它准备好）：不再自己一遍遍去试，等用户点「再试一次」 */
    broken: false,
    /** 上一次嵌进来没加载出来 */
    failed: false,
    /** 正在帮用户把播放器打开 */
    opening: false,
    /** 上一次告诉页面「读到第几段」的是哪一段 */
    sentNow: null,
    askSeq: 0,
    readyTimer: 0,
  };
  const lookupBox = h('div', { class: 'book-lookup', hidden: true });
  const noteText = h('span');
  const noteLabel = h('span');
  const noteBtn = h('button', { class: 'btn', type: 'button', onClick: () => (noteKind === 'broken' ? retryLookup() : openPlayer()) }, noteLabel);
  const noteBar = h('div', { class: 'book-offline', hidden: true }, icon('info', 15), noteText, noteBtn);
  /** @type {keyof typeof LOOKUP_NOTES | null} */
  let noteKind = null;
  function setNote(kind) {
    noteKind = kind;
    noteBar.hidden = !kind;
    if (!kind) return;
    const { text, action, busy = false } = LOOKUP_NOTES[kind];
    noteText.textContent = text;
    noteLabel.textContent = action;
    noteBtn.disabled = busy;
  }

  const darkQuery = window.matchMedia('(prefers-color-scheme: dark)');
  const lookupTheme = () => (darkQuery.matches ? 'dark' : 'light');
  /** 现在看的这一章里读到第几段（读的不是这一章就是 null） */
  const nowPara = () => {
    const b = book();
    return b && !b.finished && b.pos.ch === shownChapter ? b.pos.para : null;
  };

  function postLookup(message) {
    if (lookup.ready && lookup.frame?.contentWindow) lookup.frame.contentWindow.postMessage({ from: 'host', ...message }, lookup.origin);
  }

  /** 把现在看的这一章交给查词页面（文字是去掉注音标记之后的）。会把页面里正开着的解释卡片收掉。 */
  async function sendChapter({ scroll = false } = {}) {
    const b = book();
    if (!b || !chapterCache.get(shownChapter) || !lookup.ready) return;
    // 自带的页面：这本书收藏过的词带底色
    const frame = lookup.frame;
    const saved = lookup.source === 'ai' ? await ctx.call('lookupSaved', b.title).catch(() => []) : undefined;
    const chapter = chapterCache.get(shownChapter);
    if (destroyed || lookup.frame !== frame || !lookup.ready || !chapter) return;
    lookup.sentNow = nowPara();
    savedSent = JSON.stringify(saved ?? null);
    postLookup({
      saved,
      type: 'show',
      book: { id: b.id, title: b.title },
      lang: b.speechLang,
      paras: chapter.paras.map(plainText),
      heads: chapter.heads,
      now: lookup.sentNow,
      scroll,
      theme: lookupTheme(),
    });
  }

  /**
   * 自带的页面：这本书收藏过的词有变化（比如刚在阅读带旁边的小窗里收藏了一个）就告诉它，底色跟上。
   * 主进程推状态很频繁（读书时几乎不停）：最多一秒问一次，列表没变就不发。
   */
  let savedTimer = 0;
  let savedSent = '';
  function refreshSaved() {
    if (savedTimer) return;
    savedTimer = setTimeout(async () => {
      savedTimer = 0;
      const b = book();
      const frame = lookup.frame;
      if (!b || lookup.source !== 'ai' || !lookup.ready) return;
      const saved = await ctx.call('lookupSaved', b.title).catch(() => null);
      const text = JSON.stringify(saved);
      if (!saved || destroyed || lookup.frame !== frame || text === savedSent) return;
      savedSent = text;
      postLookup({ type: 'saved-list', saved });
    }, 1000);
  }

  /** 读到的位置变了：查词页面里的标记跟上。用户没在查词的话，把读到的那一段滚到眼前。 */
  function sendNow() {
    const para = nowPara();
    if (!lookup.ready || para === lookup.sentNow) return;
    lookup.sentNow = para;
    postLookup({ type: 'now', para, scroll: para != null && mine() && !lookup.busy });
  }

  function onLookupMessage(event) {
    // 只认嵌进来的那个页面：是它这个框、是它的地址、是它的说话方式
    if (!lookup.frame || event.source !== lookup.frame.contentWindow || event.origin !== lookup.origin) return;
    const message = readerMessage(event.data);
    if (!message) return;
    if (message.type === 'ready') {
      lookup.ready = true;
      lookup.failed = false;
      clearTimeout(lookup.readyTimer);
      sendChapter({ scroll: true });
    } else if (message.type === 'busy') {
      lookup.busy = message.busy;
    } else if (message.type === 'read-from') {
      read({ ch: shownChapter, para: message.para, seg: 0 });
    } else if (message.type === 'down') {
      // 用着用着播放器停了：页面自己顶上有一句提示，这里再给一个把它打开的入口
      lookup.down = true;
      if (!lookup.opening) setNote('down');
    } else if (message.type === 'up') {
      lookup.down = false;
      if (!lookup.opening) setNote(null);
    } else if (lookup.source === 'ai' && (message.type === 'explain' || message.type === 'save')) {
      // 自带的页面：查词典、收藏，交给主进程去办，答案原样带着编号发回去
      const frame = lookup.frame;
      const call = message.type === 'explain' ? 'lookupExplain' : 'lookupSave';
      ctx
        .call(call, message.data)
        .catch(() => ({ ok: false, retry: true, error: L('没能办成，再试一次吧。', 'That did not work. Please try again.') }))
        .then((answer) => {
          if (lookup.frame === frame) postLookup({ ...answer, type: message.type === 'explain' ? 'explained' : 'saved', id: message.id });
        });
    }
  }
  window.addEventListener('message', onLookupMessage);

  /** status：主进程说的 { source, origin, path }（见 lookupStatus） */
  function attachLookup({ source, origin, path }) {
    if (lookup.frame && lookup.origin === origin && lookup.source === source) return;
    detachLookup();
    const frame = document.createElement('iframe');
    frame.className = 'book-lookup-frame';
    frame.title = L('正文（可以点词、圈词组）', 'Text (click a word or select a phrase)');
    // 只给它用得着的：跑脚本、（播放器的页面）连它自己的服务、用它自己的表单、把解释里的网页链接交给浏览器打开。
    // 不许它带着这个窗口跳走、弹系统对话框、下载东西。自带的页面不联网、不开链接，连这些也不给
    frame.setAttribute('sandbox', source === 'ai' ? 'allow-scripts allow-same-origin' : 'allow-scripts allow-same-origin allow-forms allow-popups');
    frame.src = lookupPageUrl(origin, 'page', { bare: true, theme: lookupTheme(), path });
    Object.assign(lookup, { frame, origin, source, ready: false, busy: false, down: false, sentNow: null });
    lookupBox.append(frame);
    lookupBox.hidden = false;
    parasEl.hidden = true;
    tip.textContent = TIP_LOOKUP;
    if (!lookup.opening) setNote(null);
    // 播放器开着、这个页面却迟迟没动静：退回列表，别让正文一直空着
    lookup.readyTimer = setTimeout(() => {
      if (lookup.frame !== frame || lookup.ready) return;
      lookup.broken = true;
      detachLookup();
      if (!lookup.opening) setNote('broken');
    }, LOOKUP_READY_TIMEOUT_MS);
  }

  /** 用纯文字的列表（查词页面嵌着的话拿掉）。 */
  function detachLookup() {
    clearTimeout(lookup.readyTimer);
    lookup.frame?.remove();
    Object.assign(lookup, { frame: null, origin: null, source: null, ready: false, busy: false, down: false, sentNow: null });
    lookupBox.hidden = true;
    tip.textContent = TIP_PLAIN;
    if (!parasEl.hidden) return;
    // 列表刚露出来（藏着的时候滚不了）：翻到读到的那一段
    parasEl.hidden = false;
    markNow({ scroll: true });
  }

  /**
   * 问主进程：课堂播放器在不在。在就嵌它的查词页面；不在就用列表，并给一个打开它的入口。
   * @returns {Promise<boolean>} 接上了没有
   */
  async function checkLookup({ fresh = false } = {}) {
    const seq = ++lookup.askSeq;
    let status = null;
    try {
      status = await ctx.call('lookupStatus', fresh);
    } catch {
      status = null;
    }
    if (destroyed || seq !== lookup.askSeq) return false;
    if (status?.ok) {
      attachLookup(status);
      return true;
    }
    detachLookup();
    // 帮着打开的过程中、打开失败之后的那句话，不被「没开」盖掉
    if (!lookup.opening && noteKind !== 'failed') setNote('offline');
    return false;
  }

  /** 帮用户把课堂播放器打开；它起来了，正文就换成能查词的。 */
  async function openPlayer() {
    if (lookup.opening) return;
    lookup.opening = true;
    setNote('opening');
    let ok = false;
    const launched = await ctx.call('openLookupPlayer').catch(() => false);
    // 它启动要几秒：一秒问一次。页面还嵌着的话（用着用着播放器停了的），它自己会发现服务回来了
    for (let i = 0; launched && i < LOOKUP_OPEN_TRIES && !destroyed && !ok; i++) {
      await sleep(1000);
      ok = lookup.frame ? !lookup.down : await checkLookup({ fresh: true });
    }
    lookup.opening = false;
    if (!destroyed) setNote(ok ? null : 'failed');
  }

  /** 查词页面刚才没打开：再试一次。 */
  function retryLookup() {
    lookup.broken = false;
    lookup.failed = false;
    setNote(null);
    checkLookup({ fresh: true });
  }

  /**
   * 主进程说嵌进来的页面没加载出来（播放器刚好停了；或者页面想去别的地址、被拦下了，原来的页面也没了）：
   * 马上退回列表，再问一次播放器在不在——在就重新嵌，不在就是「没开」。连着两次都加载不出来就不再试了。
   */
  function lookupFailed() {
    if (!lookup.frame) return;
    const again = lookup.failed;
    detachLookup();
    if (again) {
      lookup.broken = true;
      if (!lookup.opening) setNote('broken');
      return;
    }
    lookup.failed = true;
    checkLookup({ fresh: true });
  }

  // 播放器没开的时候隔一阵再问一次：用户在别处把它打开了，这里自己接上
  const lookupRecheck = setInterval(() => {
    if (tab === 'text' && !lookup.frame && !lookup.opening && !lookup.broken && document.visibilityState === 'visible') checkLookup();
  }, LOOKUP_RECHECK_MS);
  // 系统在深色、浅色之间换了：查词页面的配色得跟着换，不然字和底一个颜色
  const onScheme = () => sendChapter({ scroll: true });
  darkQuery.addEventListener('change', onScheme);

  // ───────── 阅读设置 ─────────

  const BOOK_PRESETS = [
    {
      id: 'book-balanced',
      label: L('默认均衡', 'Balanced'),
      desc: L('深色底 · 34px · 220 字/分', 'Dark · 34px · 220 chars/min'),
      patch: {
        bookFontSize: 34,
        bookFont: 'system',
        bookTheme: 'dark',
        bookPosition: 'bottom',
        bookSpacing: 0.06,
        bookWordGap: false,
        bookEmphasis: false,
        bookAlternate: true,
        bookRate: 220,
        bookChunk: 30,
        bookSpeak: false,
      },
    },
    {
      id: 'book-warm',
      label: L('护眼纸感', 'Warm paper'),
      desc: L('米色底 · 圆体 · 宽松字距', 'Cream · rounded · airy spacing'),
      patch: {
        bookFontSize: 36,
        bookFont: 'rounded',
        bookTheme: 'cream',
        bookPosition: 'bottom',
        bookSpacing: 0.1,
        bookWordGap: false,
        bookEmphasis: false,
        bookAlternate: false,
        bookRate: 200,
        bookChunk: 28,
        bookSpeak: false,
      },
    },
    {
      id: 'book-focus',
      label: L('防串行辅助', 'Focus assist'),
      desc: L('手写风 · 分词留空 · 词首加粗', 'Handwriting · word gaps · bold starts'),
      patch: {
        bookFontSize: 40,
        bookFont: 'hand',
        bookTheme: 'cream',
        bookPosition: 'middle',
        bookSpacing: 0.16,
        bookWordGap: true,
        bookEmphasis: true,
        bookAlternate: true,
        bookRate: 180,
        bookChunk: 20,
      },
    },
    {
      id: 'book-audio',
      label: L('极简听书', 'Minimal audio'),
      desc: L('无底描边 · 顶部 · 边滚边读', 'No bg · top · read aloud'),
      patch: {
        bookFontSize: 32,
        bookFont: 'system',
        bookTheme: 'clear',
        bookPosition: 'top',
        bookSpacing: 0.06,
        bookWordGap: false,
        bookEmphasis: false,
        bookAlternate: true,
        bookRate: 200,
        bookChunk: 26,
        bookSpeak: true,
      },
    },
  ];

  const BOOK_SECTION_KEYS = {
    comfort: ['bookFontSize', 'bookFont', 'bookTheme', 'bookPosition', 'bookSpacing', 'bookWordGap', 'bookEmphasis', 'bookAlternate', 'bookRuby'],
    pace: ['bookRate', 'bookChunk'],
    readAlong: ['bookSpeak'],
    interact: ['hover', 'bookLookup', 'lookupSource', 'shortcutBookToggle', 'shortcutBookBack', 'shortcutBookForward', 'bookIdleMin'],
  };
  const BOOK_RESET_KEYS = [
    ...BOOK_SECTION_KEYS.comfort,
    ...BOOK_SECTION_KEYS.pace,
    ...BOOK_SECTION_KEYS.readAlong,
    ...BOOK_SECTION_KEYS.interact,
  ];
  const BOOK_POS_LABELS = {
    top: L('屏幕上方', 'Top'),
    middle: L('中间', 'Middle'),
    bottom: L('屏幕下方', 'Bottom'),
  };

  const settingsPane = h('div', { class: 'book-settings-wrap', hidden: true });
  let settingsBuilt = false;
  let controls = null;
  let preview = null;
  let recorders = [];
  let bookNav = null;
  let bookSections = [];
  let bookPresetBar = null;
  let bookResetAllBtn = null;
  let bookPreviewSummary = null;
  let bookLookupRow = null;
  /** 预览里滚的那几段原文（按「每条长度」切开之后才是屏幕上的一条条） */
  let previewParas = null;

  const langFamily = () => {
    const lang = book()?.speechLang ?? 'zh-CN';
    return lang.startsWith('ja') ? 'ja' : /^(zh|ko)/.test(lang) ? 'zh' : 'en';
  };

  function previewSegments() {
    const lang = book()?.speechLang ?? 'zh-CN';
    if (!previewParas?.length) return (PREVIEW_SAMPLES[langFamily()] ?? PREVIEW_SAMPLES.zh).map((text) => ({ text, lang }));
    return previewParas.flatMap((para) => segmentParagraph(para, s.bookChunk, lang)).slice(0, 12).map((text) => ({ text, lang }));
  }

  /** 预览：和屏幕上那条阅读带用同一套样式、同样的速度，循环滚几句。支持暂停和底色切换。 */
  function createPreview() {
    const lane = h('div', { class: 'book is-on' });
    const track = h('div', { class: 'book-track' });
    lane.append(track);
    const box = h('div', { class: 'book-preview bg-split' }, lane);
    const anims = new Set();
    let timer = 0;
    let index = 0;
    let segments = [];
    let paused = false;
    let collapsed = false;
    function stop() {
      clearTimeout(timer);
      timer = 0;
      for (const anim of anims) anim.cancel();
      anims.clear();
      clear(track);
    }
    function spawn() {
      if (!segments.length || !box.isConnected || paused || collapsed) return;
      const el = buildBookItem(segments[index % segments.length], s, { alt: s.bookAlternate && index % 2 === 1 });
      index++;
      track.append(el);
      const stageWidth = track.clientWidth;
      const width = el.offsetWidth;
      const speed = Math.max(10, bookSpeed(s));
      const anim = el.animate([{ transform: `translateX(${stageWidth}px)` }, { transform: `translateX(${-width}px)` }], {
        duration: ((stageWidth + width) / speed) * 1000,
        easing: 'linear',
      });
      anims.add(anim);
      anim.onfinish = () => {
        anims.delete(anim);
        el.remove();
      };
      timer = setTimeout(spawn, ((width + s.bookFontSize * 1.6) / speed) * 1000);
    }
    function restart() {
      stop();
      if (collapsed) return;
      applyBookStyle(lane, s);
      segments = previewSegments();
      index = 0;
      const wasPaused = paused;
      paused = false;
      spawn();
      const first = [...anims][0];
      if (first) first.currentTime = Number(first.effect.getComputedTiming().duration) * 0.3;
      if (wasPaused) setPaused(true);
    }
    function setPaused(next) {
      paused = !!next;
      if (paused) {
        clearTimeout(timer);
        timer = 0;
        for (const anim of anims) anim.pause();
      } else {
        for (const anim of anims) anim.play();
        if (!anims.size) restart();
        else if (!timer) timer = setTimeout(spawn, 600);
      }
    }
    function setCollapsed(next) {
      collapsed = !!next;
      box.hidden = collapsed;
      if (collapsed) stop();
      else restart();
    }
    function setBg(bg) {
      box.className = `book-preview bg-${bg}`;
    }
    return { el: box, restart, stop, setPaused, isPaused: () => paused, setCollapsed, isCollapsed: () => collapsed, setBg };
  }

  let previewTimer = 0;
  function refreshPreview(delay = 0) {
    if (!preview || tab !== 'settings') return;
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => preview.restart(), delay);
  }

  const speedDesc = h('span');
  function renderSpeedDesc() {
    speedDesc.textContent = L(
      `按中日文字数算，英文约每分钟 ${Math.round(s.bookRate / 3)} 词；字号变大时滚动速度会自动补偿。`,
      `Counted in CJK characters (~${Math.round(s.bookRate / 3)} English wpm); larger text scrolls faster to keep pace.`,
    );
  }

  function renderBookPreviewSummary() {
    if (!bookPreviewSummary) return;
    const parts = [
      L(`${s.bookRate} 字/分`, `${s.bookRate} chars/min`),
      `${s.bookFontSize} px`,
      BOOK_POS_LABELS[s.bookPosition] ?? BOOK_POS_LABELS.bottom,
    ];
    if (s.bookSpeak) parts.push(L('跟读', 'Read aloud'));
    bookPreviewSummary.textContent = parts.join(' · ');
  }

  function renderBookDependencies() {
    if (!bookLookupRow) return;
    bookLookupRow.setInactive(
      !s.hover,
      L('需开启悬停暂停', 'Needs hold on hover'),
      { label: L('立即开启', 'Turn on'), onClick: () => applyBookPatchAndSync({ hover: true }) },
    );
  }

  function renderBookModified() {
    if (!settingsBuilt) return;
    let total = 0;
    for (const sec of bookSections) total += sec.updateModified(s, DEFAULT_SETTINGS);
    if (bookResetAllBtn) {
      bookResetAllBtn.hidden = total === 0;
      const span = bookResetAllBtn.querySelector('span');
      if (span) span.textContent = resetConfirmLabel(total);
    }
    bookNav?.updateModifiedCount(total);
    bookPresetBar?.sync();
  }

  function syncBookControls() {
    if (!controls) return;
    controls.bookFontSize.set(s.bookFontSize);
    controls.bookFont.set(s.bookFont);
    controls.bookTheme.set(s.bookTheme);
    controls.bookPosition.set(s.bookPosition);
    controls.bookSpacing.set(Math.round(s.bookSpacing * 100));
    controls.bookWordGap.set(s.bookWordGap);
    controls.bookEmphasis.set(s.bookEmphasis);
    controls.bookAlternate.set(s.bookAlternate);
    controls.bookRuby.set(s.bookRuby);
    controls.bookRate.set(s.bookRate);
    controls.bookChunk.set(s.bookChunk);
    controls.bookSpeak.set(s.bookSpeak);
    controls.bookLookup.set(s.bookLookup);
    controls.lookupSource.set(s.lookupSource);
    controls.hover.set(s.hover);
    controls.bookIdleMin.set(s.bookIdleMin);
    for (const recorder of recorders) recorder.render();
  }

  function applyBookPatchAndSync(patch) {
    change(patch);
    syncBookControls();
  }

  function resetBookKeys(keys, scopeLabel) {
    const dirty = modifiedKeys(s, DEFAULT_SETTINGS, keys);
    if (!dirty.length) return;
    const patch = {};
    for (const k of dirty) patch[k] = DEFAULT_SETTINGS[k];
    applyWithUndo({
      current: s,
      patch,
      apply: applyBookPatchAndSync,
      message: resetToastText(scopeLabel, dirty.length),
    });
  }

  function onLocalChange(keys) {
    if (!settingsBuilt) return;
    if (keys.includes('bookRate')) renderSpeedDesc();
    renderBookPreviewSummary();
    renderBookDependencies();
    renderBookModified();
    const visual = ['bookFontSize', 'bookRate', 'bookChunk', 'bookTheme', 'bookFont', 'bookSpacing', 'bookWordGap', 'bookEmphasis', 'bookAlternate', 'bookRuby'];
    if (keys.some((key) => visual.includes(key))) {
      // 拖滑块的过程中不停重来会一跳一跳的，停手后再重来；点选类的设置立刻生效
      const dragging = keys.some((key) => ['bookFontSize', 'bookRate', 'bookChunk', 'bookSpacing'].includes(key));
      refreshPreview(dragging ? 220 : 0);
    }
    if (bookNav?.isFiltering()) bookNav.reapply();
  }

  function buildSettings() {
    settingsBuilt = true;
    preview = createPreview();
    const recorderFor = (key, okKey) =>
      shortcutRecorder({
        api: ctx.api,
        platform: env.platform,
        get: () => s[key],
        ok: () => state[okKey] !== false,
        onChange: (accelerator) => change({ [key]: accelerator }),
      });
    const keys = {
      toggle: recorderFor('shortcutBookToggle', 'shortcutBookToggleOk'),
      back: recorderFor('shortcutBookBack', 'shortcutBookBackOk'),
      forward: recorderFor('shortcutBookForward', 'shortcutBookForwardOk'),
    };
    recorders = Object.values(keys);

    controls = {
      bookFontSize: slider({
        min: 18,
        max: 80,
        value: s.bookFontSize,
        defaultValue: DEFAULT_SETTINGS.bookFontSize,
        label: L('字号', 'Font size'),
        format: (v) => `${v} px`,
        onInput: (bookFontSize) => change({ bookFontSize }),
      }),
      bookFont: segmented(
        [
          { value: 'system', label: L('默认', 'Default') },
          { value: 'rounded', label: L('圆体', 'Rounded') },
          { value: 'hand', label: L('手写风', 'Handwriting') },
        ],
        s.bookFont,
        (bookFont) => change({ bookFont }),
      ),
      bookTheme: segmented(
        [
          { value: 'dark', label: L('深色底', 'Dark') },
          { value: 'cream', label: L('米色底', 'Cream') },
          { value: 'clear', label: L('不要底', 'None') },
        ],
        s.bookTheme,
        (bookTheme) => change({ bookTheme }),
      ),
      bookPosition: segmented(
        [
          { value: 'top', label: L('屏幕上方', 'Top of screen') },
          { value: 'middle', label: L('中间', 'Middle') },
          { value: 'bottom', label: L('屏幕下方', 'Bottom of screen') },
        ],
        s.bookPosition,
        (bookPosition) => change({ bookPosition }),
      ),
      bookSpacing: slider({
        min: 0,
        max: 40,
        step: 2,
        value: Math.round(s.bookSpacing * 100),
        defaultValue: Math.round(DEFAULT_SETTINGS.bookSpacing * 100),
        label: L('字间距', 'Letter spacing'),
        format: (v) => (v === 0 ? L('不加', 'None') : `${v}%`),
        onInput: (v) => change({ bookSpacing: v / 100 }),
      }),
      bookWordGap: toggle(s.bookWordGap, (bookWordGap) => change({ bookWordGap }), L('分词留空', 'Space between words')),
      bookEmphasis: toggle(s.bookEmphasis, (bookEmphasis) => change({ bookEmphasis }), L('词首加粗', 'Bold word starts')),
      bookAlternate: toggle(s.bookAlternate, (bookAlternate) => change({ bookAlternate }), L('相邻两句换颜色', 'Alternate sentence colors')),
      bookRuby: toggle(s.bookRuby, (bookRuby) => change({ bookRuby }), L('显示注音', 'Show furigana')),
      bookRate: slider({
        min: 60,
        max: 600,
        step: 10,
        value: s.bookRate,
        defaultValue: DEFAULT_SETTINGS.bookRate,
        label: L('速度', 'Speed'),
        format: (v) => L(`每分钟 ${v} 字`, `${v} chars/min`),
        onInput: (bookRate) => change({ bookRate }),
      }),
      bookChunk: slider({
        min: 12,
        max: 60,
        value: s.bookChunk,
        defaultValue: DEFAULT_SETTINGS.bookChunk,
        label: L('每条长度', 'Chunk length'),
        format: (v) => L(`约 ${v} 字`, `about ${v} chars`),
        onInput: (bookChunk) => change({ bookChunk }),
      }),
      bookSpeak: toggle(s.bookSpeak, (bookSpeak) => change({ bookSpeak }), L('跟着读出声', 'Read aloud')),
      bookLookup: toggle(s.bookLookup, (bookLookup) => change({ bookLookup }), L('停住时在带子旁边查词', 'Look up words beside the strip when paused')),
      lookupSource: segmented(
        [
          { value: 'ai', label: L('系统词典', 'Dictionary') },
          { value: 'player', label: L('课堂播放器', 'School Player') },
        ],
        s.lookupSource,
        (lookupSource) => change({ lookupSource }),
      ),
      lang: select(
        SPEECH_LANGS.map(({ code, label }) => ({ value: code, label })),
        book()?.lang ?? 'auto',
        (lang) => ctx.call('updateBook', bookId, { lang }),
        L('这本书的语言', 'Language of this book'),
      ),
      hover: toggle(s.hover, (hover) => change({ hover }), L('鼠标停在阅读带上就先不滚', 'Hold the strip while the mouse is on it')),
      bookIdleMin: select(
        [
          { value: 0, label: L('不暂停', 'Never') },
          { value: 5, label: L('5 分钟', '5 minutes') },
          { value: 10, label: L('10 分钟', '10 minutes') },
          { value: 20, label: L('20 分钟', '20 minutes') },
          { value: 30, label: L('30 分钟', '30 minutes') },
          { value: 60, label: L('1 小时', '1 hour') },
        ],
        s.bookIdleMin,
        (v) => change({ bookIdleMin: Number(v) }),
        L('太久没有操作就暂停', 'Pause when idle for a long time'),
      ),
    };

    const langDesc = h('span');
    controls.langDesc = langDesc;

    bookPreviewSummary = h('span', { class: 'preview-summary-text' });
    bookResetAllBtn = button(resetConfirmLabel(0), {
      iconName: 'reset',
      onClick: () => resetBookKeys(BOOK_RESET_KEYS, L('阅读设置', 'Reading settings')),
    });
    bookResetAllBtn.classList.add('btn-compact');
    bookResetAllBtn.hidden = true;

    const pauseBtn = h(
      'button',
      {
        class: 'preview-tool-btn',
        type: 'button',
        title: L('暂停预览滚动', 'Pause preview'),
        'aria-label': L('暂停预览滚动', 'Pause preview'),
        onClick: () => {
          const next = !preview.isPaused();
          preview.setPaused(next);
          clear(pauseBtn).append(icon(next ? 'play' : 'pause', 13));
          pauseBtn.classList.toggle('on', next);
          pauseBtn.title = next ? L('继续预览滚动', 'Resume preview') : L('暂停预览滚动', 'Pause preview');
          pauseBtn.setAttribute('aria-label', pauseBtn.title);
        },
      },
      icon('pause', 13),
    );

    const collapseBtn = h(
      'button',
      {
        class: 'preview-tool-btn preview-collapse-btn',
        type: 'button',
        title: L('收起预览区', 'Collapse preview'),
        'aria-label': L('收起预览区', 'Collapse preview'),
        onClick: () => {
          const next = !preview.isCollapsed();
          preview.setCollapsed(next);
          collapseBtn.classList.toggle('on', next);
          collapseBtn.title = next ? L('展开预览区', 'Expand preview') : L('收起预览区', 'Collapse preview');
          collapseBtn.setAttribute('aria-label', collapseBtn.title);
        },
      },
      icon('chevron', 13),
    );

    const previewDock = h(
      'div',
      { class: 'preview-dock book-preview-dock' },
      h(
        'div',
        { class: 'preview-bar' },
        h('span', { class: 'preview-label' }, L('阅读带预览', 'Strip preview')),
        bookPreviewSummary,
        h(
          'div',
          { class: 'preview-tools' },
          bookResetAllBtn,
          createBgSwitcher((bg) => preview.setBg(bg)),
          pauseBtn,
          collapseBtn,
        ),
      ),
      preview.el,
    );

    const comfortSec = settingSection({
      id: 'book-comfort',
      title: L('看着舒服', 'Comfort'),
      keys: BOOK_SECTION_KEYS.comfort,
      onResetSection: () => resetBookKeys(BOOK_SECTION_KEYS.comfort, L('看着舒服', 'Comfort')),
      rows: [
        settingRow({
          title: L('字号', 'Font size'),
          control: controls.bookFontSize,
          keys: ['bookFontSize'],
          keywords: 'font size 字体 字号',
          onReset: () => resetBookKeys(['bookFontSize'], L('字号', 'Font size')),
        }),
        settingRow({
          title: L('字体', 'Font'),
          desc: L('圆体笔画更松；手写风字母区分度高（b/d/p/q 不易看混）。', 'Rounded has looser strokes; Handwriting makes letters like b/d/p/q distinct.'),
          detail: L('中文和日文在手写风下会自动搭配圆体显示。', 'Chinese and Japanese use Rounded when Handwriting is selected.'),
          control: controls.bookFont,
          keys: ['bookFont'],
          keywords: 'font rounded handwriting dyslexia 字体 圆体 手写',
          onReset: () => resetBookKeys(['bookFont'], L('字体', 'Font')),
        }),
        settingRow({
          title: L('底色', 'Background'),
          desc: L('米色底柔和护眼；不要底仅保留描边字，遮挡最少。', 'Cream is softer on the eyes; None shows outlined text only with minimal cover.'),
          control: controls.bookTheme,
          keys: ['bookTheme'],
          keywords: 'theme background dark cream clear 底色 主题 护眼',
          onReset: () => resetBookKeys(['bookTheme'], L('底色', 'Background')),
        }),
        settingRow({
          title: L('位置', 'Position'),
          desc: L('阅读带横在屏幕的上方、中间或下方。', 'Where the reading strip sits on the screen.'),
          control: controls.bookPosition,
          keys: ['bookPosition'],
          keywords: 'position top middle bottom 位置 屏幕',
          onReset: () => resetBookKeys(['bookPosition'], L('位置', 'Position')),
        }),
        settingRow({
          title: L('字间距', 'Letter spacing'),
          desc: L('拉开字与字的空隙，减少看串行。', 'Adds room between characters to prevent crowding.'),
          control: controls.bookSpacing,
          keys: ['bookSpacing'],
          keywords: 'spacing kerning 字距 间距',
          onReset: () => resetBookKeys(['bookSpacing'], L('字间距', 'Letter spacing')),
        }),
        settingRow({
          title: L('分词留空', 'Space between words'),
          desc: L('中日文按词留出空隙，一眼看出词边界。', 'Adds small gaps between CJK words to show word boundaries.'),
          control: controls.bookWordGap,
          keys: ['bookWordGap'],
          keywords: 'word gap segment 分词 留空',
          onReset: () => resetBookKeys(['bookWordGap'], L('分词留空', 'Space between words')),
        }),
        settingRow({
          title: L('词首加粗', 'Bold word starts'),
          desc: L('每个词开头加粗作为视线落脚点（仿生阅读）。', 'Bolds the start of each word as a visual anchor (bionic reading).'),
          control: controls.bookEmphasis,
          keys: ['bookEmphasis'],
          keywords: 'bionic bold emphasis adhd 仿生 加粗 词首',
          onReset: () => resetBookKeys(['bookEmphasis'], L('词首加粗', 'Bold word starts')),
        }),
        settingRow({
          title: L('相邻两句换颜色', 'Alternate sentence colors'),
          desc: L('一句白、一句淡黄，方便分辨句子起止。', 'Alternates white and pale yellow so sentence breaks stand out.'),
          control: controls.bookAlternate,
          keys: ['bookAlternate'],
          keywords: 'alternate sentence color 换色 句子',
          onReset: () => resetBookKeys(['bookAlternate'], L('相邻两句换颜色', 'Alternate sentence colors')),
        }),
        settingRow({
          title: L('显示注音', 'Show furigana'),
          desc: L('保留日语书汉字上方的假名注音（振假名）。', 'Shows kana furigana above kanji in Japanese books.'),
          control: controls.bookRuby,
          keys: ['bookRuby'],
          keywords: 'furigana ruby kana japanese 注音 假名 振假名',
          onReset: () => resetBookKeys(['bookRuby'], L('显示注音', 'Show furigana')),
        }),
      ],
    });

    const paceSec = settingSection({
      id: 'book-pace',
      title: L('节奏', 'Pace'),
      keys: BOOK_SECTION_KEYS.pace,
      onResetSection: () => resetBookKeys(BOOK_SECTION_KEYS.pace, L('节奏', 'Pace')),
      rows: [
        settingRow({
          title: L('速度', 'Speed'),
          desc: speedDesc,
          control: controls.bookRate,
          keys: ['bookRate'],
          keywords: 'speed rate wpm 速度 节奏',
          onReset: () => resetBookKeys(['bookRate'], L('速度', 'Speed')),
        }),
        settingRow({
          title: L('每条长度', 'Chunk length'),
          desc: L('长句按逗号拆分；短一点好跟上，长一点更连贯。', 'Long sentences split at commas; shorter is easier to follow, longer flows smoothly.'),
          control: controls.bookChunk,
          keys: ['bookChunk'],
          keywords: 'chunk length split 长度 分段',
          onReset: () => resetBookKeys(['bookChunk'], L('每条长度', 'Chunk length')),
        }),
      ],
    });

    const readAlongSec = settingSection({
      id: 'book-read-along',
      title: L('跟读与语言', 'Read along & language'),
      keys: BOOK_SECTION_KEYS.readAlong,
      onResetSection: () => resetBookKeys(BOOK_SECTION_KEYS.readAlong, L('跟读与语言', 'Read along & language')),
      rows: [
        settingRow({
          title: L('跟着读出声', 'Read aloud'),
          desc: L('滚到哪句读哪句，读完再出下一句（音色与音量沿用弹幕设置）。', 'Reads each sentence aloud as it scrolls (uses Speech voice & volume settings).'),
          detail: L('想让文字滚动和声音差不多同步，可以微调上面的「速度」。', 'Adjust Speed above to keep scrolling and voice roughly in sync.'),
          control: controls.bookSpeak,
          keys: ['bookSpeak'],
          keywords: 'speak read aloud tts audio 跟读 朗读 听书',
          onReset: () => resetBookKeys(['bookSpeak'], L('跟着读出声', 'Read aloud')),
        }),
        settingRow({
          title: L('这本书的语言', 'Language of this book'),
          desc: langDesc,
          control: controls.lang,
          keywords: 'language book speech lang 语言 分词',
        }),
      ],
    });

    bookLookupRow = settingRow({
      title: L('停住时在带子旁边查词', 'Look up words beside the strip when paused'),
      desc: L('悬停停住时弹出查词小窗，点词或圈词组查词典，并可收藏生词。', 'Opens a lookup popup beside the held strip to look words up in the dictionary and save them.'),
      detail: L('鼠标离开带子和小窗后自动收起并继续滚动；只想停下看一眼的话可关闭此项。', 'Closes and resumes scrolling once the mouse leaves. Turn off if you only want to pause and glance.'),
      control: controls.bookLookup,
      keys: ['bookLookup'],
      keywords: 'lookup dictionary popup 查词 词典 翻译',
      nested: true,
      onReset: () => resetBookKeys(['bookLookup'], L('停住时在带子旁边查词', 'Look up words beside the strip when paused')),
    });

    const interactSec = settingSection({
      id: 'book-interact',
      title: L('查词与交互', 'Lookup & controls'),
      keys: BOOK_SECTION_KEYS.interact,
      onResetSection: () => resetBookKeys(BOOK_SECTION_KEYS.interact, L('查词与交互', 'Lookup & controls')),
      rows: [
        settingRow({
          title: L('鼠标停在阅读带上就先不滚', 'Hold the strip while the mouse is on it'),
          desc: L('移上去暂停、移开继续（与弹幕设置的「悬停暂停」共用开关）。', 'Hover to pause, move away to resume (shared with Pause on hover in Floating words).'),
          control: controls.hover,
          keys: ['hover'],
          keywords: 'hover pause hold 悬停 暂停',
          onReset: () => resetBookKeys(['hover'], L('鼠标停在阅读带上就先不滚', 'Hold the strip while the mouse is on it')),
        }),
        bookLookupRow,
        settingRow({
          title: L('查词用', 'Lookup with'),
          desc: L('「系统词典」查 macOS 自带的词典、收藏进生词词库；「课堂播放器」用播放器的查词页面（要开着播放器）。', 'Dictionary looks words up in the macOS dictionaries and saves them to a word deck; School Player uses School Player’s lookup page (it must be open).'),
          detail: L('读书页「正文」里的查词来源也会跟着这一项切换。', 'Lookup inside the Text tab follows this setting too.'),
          control: controls.lookupSource,
          keys: ['lookupSource'],
          keywords: 'lookup source dictionary school player 查词 来源 词典 课堂播放器',
          onReset: () => resetBookKeys(['lookupSource'], L('查词用', 'Lookup with')),
        }),
        settingRow({
          title: L('开始 / 暂停的快捷键', 'Start / pause shortcut'),
          desc: L('全局生效；没在读时按它接着读最近一本，Delete 清除。', 'Global shortcut; resumes your last book if idle. Press Delete to clear.'),
          extra: keys.toggle.warn,
          control: keys.toggle.button,
          keys: ['shortcutBookToggle'],
          keywords: 'shortcut toggle pause play 快捷键 暂停 开始',
          onReset: () => resetBookKeys(['shortcutBookToggle'], L('开始 / 暂停的快捷键', 'Start / pause shortcut')),
        }),
        settingRow({
          title: L('后退一句的快捷键', 'Back one sentence shortcut'),
          desc: L('走神时按它回退重滚（仅在读书时生效）。', 'Restarts from the previous sentence when you zone out (active while reading).'),
          extra: keys.back.warn,
          control: keys.back.button,
          keys: ['shortcutBookBack'],
          keywords: 'shortcut back rewind previous 快捷键 后退 上一句',
          onReset: () => resetBookKeys(['shortcutBookBack'], L('后退一句的快捷键', 'Back one sentence shortcut')),
        }),
        settingRow({
          title: L('前进一句的快捷键', 'Forward one sentence shortcut'),
          desc: L('跳过屏幕上当前这几句，直接看下一句。', 'Skips the sentences on screen and moves to the next.'),
          extra: keys.forward.warn,
          control: keys.forward.button,
          keys: ['shortcutBookForward'],
          keywords: 'shortcut forward skip next 快捷键 前进 下一句',
          onReset: () => resetBookKeys(['shortcutBookForward'], L('前进一句的快捷键', 'Forward one sentence shortcut')),
        }),
        settingRow({
          title: L('太久没有操作就暂停', 'Pause when idle for a long time'),
          desc: L('到时间前 1 分钟先轻问「还在读吗」，没反应才暂停并记住离开位置。', 'Prompts “Still reading?” 1 min before pausing, and saves where you left off.'),
          detail: L('读书时屏幕不会自动休眠；暂停回来后可一键跳回离开前读到的地方。', 'Keeps the display awake while reading and offers a 1-click return when you come back.'),
          control: controls.bookIdleMin,
          keys: ['bookIdleMin'],
          keywords: 'idle away pause sleep 离开 自动暂停 走神',
          onReset: () => resetBookKeys(['bookIdleMin'], L('太久没有操作就暂停', 'Pause when idle for a long time')),
        }),
      ],
    });

    bookSections = [comfortSec, paceSec, readAlongSec, interactSec];

    bookPresetBar = createPresetBar({
      title: L('阅读风格预设', 'Reading presets'),
      presets: BOOK_PRESETS,
      getCurrent: () => s,
      onApply: (preset) => {
        applyWithUndo({
          current: s,
          patch: preset.patch,
          apply: applyBookPatchAndSync,
          message: presetToastText(preset.label),
        });
      },
    });

    const bookScrollBox = h('div', { class: 'settings book-settings' });
    bookNav = createSearchNav({
      scrollContainer: bookScrollBox,
      sections: bookSections,
      placeholder: L('搜索阅读设置（字号、字体、速度、查词、快捷键…）', 'Search reading settings (font, speed, lookup, shortcut…)'),
      onFilterChange: ({ query, onlyModified }) => {
        bookPresetBar.el.hidden = Boolean(query || onlyModified);
      },
    });

    bookScrollBox.append(
      bookNav.el,
      bookPresetBar.el,
      bookNav.emptyState,
      comfortSec.el,
      paceSec.el,
      readAlongSec.el,
      interactSec.el,
      h(
        'p',
        { class: 'book-note' },
        L(
          '读书的时候词库弹幕先不飘，把书收起来就恢复。这是 Beta 功能：要是越看越累，把速度调慢、每条调短，或者用鼠标停住一句一句看。',
          'Floating words pause while you read and come back when you put the book away. This is a Beta feature: if it gets tiring, slow the speed, shorten chunks, or hold it with the mouse.',
        ),
      ),
    );

    settingsPane.append(previewDock, bookScrollBox);
    renderSpeedDesc();
    renderBookPreviewSummary();
    renderLang();
    for (const recorder of recorders) recorder.render();
    renderBookDependencies();
    renderBookModified();
  }

  function renderLang() {
    if (!controls) return;
    const b = book();
    if (!b) return;
    controls.lang.set(b.lang);
    controls.langDesc.textContent =
      L(
        `决定用哪种语音读、怎么分词。${b.lang === 'auto' ? `现在是自动识别的：${speechLangLabel(b.speechLang)}。` : ''}认错了的话在这里改。`,
        `Decides which voice reads it and how words are split. ${b.lang === 'auto' ? `Currently auto-detected: ${speechLangLabel(b.speechLang)}. ` : ''}Change it here if it guessed wrong.`,
      );
  }

  // ───────── 页面 ─────────

  const textPane = h('div', { class: 'book-reader' }, tocEl, h('div', { class: 'book-body' }, noteBar, parasEl, lookupBox));
  const tip = h('span', { class: 'book-tip' }, TIP_PLAIN);
  const tabs = segmented(
    [
      { value: 'text', label: L('正文', 'Text') },
      { value: 'settings', label: L('阅读设置', 'Reading settings') },
    ],
    tab,
    (next) => showTab(next),
  );

  async function showTab(next) {
    tab = next;
    tabs.set(tab);
    textPane.hidden = tab !== 'text';
    settingsPane.hidden = tab !== 'settings';
    tip.hidden = tab !== 'text';
    if (tab !== 'settings') {
      preview?.stop();
      // 回到正文：顺便问一下课堂播放器在不在
      if (!lookup.frame && !lookup.broken && !lookup.opening) checkLookup();
      return;
    }
    if (!settingsBuilt) buildSettings();
    refreshPreview();
    // 预览里滚的是这本书自己的句子：取读到的那一章里的几段
    if (!previewParas) {
      const b = book();
      const chapter = b ? await loadChapter(b.pos.ch).catch(() => null) : null;
      if (destroyed || !chapter) return;
      const from = Math.min(b.pos.para, Math.max(0, chapter.paras.length - 3));
      previewParas = chapter.paras.slice(from, from + 6).filter((para, i) => !chapter.heads.includes(from + i));
      refreshPreview();
    }
  }

  root.append(
    h(
      'header',
      { class: 'book-head' },
      h('div', { class: 'book-title-row' }, titleEl, h('span', { class: 'badge beta' }, 'Beta'), h('div', { class: 'spacer' }), actions),
      metaEl,
      h('div', { class: 'book-progress' }, h('div', { class: 'book-progress-track' }, progressFill), progressText),
      leftBanner,
      h('div', { class: 'book-tabs' }, tabs, tip),
    ),
    textPane,
    settingsPane,
  );

  const resizeObserver = new ResizeObserver(() => refreshPreview(150));
  resizeObserver.observe(settingsPane);

  renderHead();
  nowChapter = book()?.pos.ch ?? 0;
  showChapter(nowChapter, { toNow: true });
  showTab(tab);

  /** 读到的位置变了：进度、标记跟上；书读到下一章时正文跟着翻过去。 */
  function follow() {
    const b = book();
    if (!b) return;
    renderHead();
    if (b.pos.ch !== nowChapter) {
      // 用户正在查词页面里看一个词的解释的话，不替他翻页（翻页会把解释收掉）：目录里看得到书读到下一章了
      const wasWatching = shownChapter === nowChapter && !(lookup.ready && lookup.busy);
      nowChapter = b.pos.ch;
      if (wasWatching) showChapter(nowChapter, { toNow: true });
      else renderToc();
      return;
    }
    // 只在标记快滚出视野的时候才跟着滚，不跟用户抢滚动条
    const before = parasEl.querySelector('.para.now');
    markNow();
    const after = parasEl.querySelector('.para.now');
    if (after && after !== before && mine()) after.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    sendNow();
  }

  return {
    /** 主进程推来了整份新状态（设置、书架、阅读状态都可能变了）。 */
    update(next) {
      state = next;
      if (!book()) return;
      // 自己刚改的还没发出去时，不要被主进程回传的旧值盖掉
      const incoming = { ...DEFAULT_SETTINGS, ...next.settings, ...pending };
      const changedKeys = Object.keys(incoming).filter((key) => incoming[key] !== s[key]);
      s = incoming;
      if (controls) {
        syncBookControls();
        renderLang();
        renderBookPreviewSummary();
        renderBookDependencies();
        renderBookModified();
      }
      // 换了查词页面：正文里嵌着的那个拿掉，换新的
      if (changedKeys.includes('lookupSource')) {
        lookup.broken = false;
        lookup.failed = false;
        if (!lookup.opening) setNote(null);
        detachLookup();
        if (tab === 'text') checkLookup({ fresh: true });
      }
      if (changedKeys.length) onLocalChange(changedKeys);
      refreshSaved();
      follow();
    },
    /** 只是读到的位置变了。 */
    reading(next) {
      state = next;
      follow();
    },
    /** 页面里嵌的框架（查词页面）没加载出来。 */
    frameFailed: lookupFailed,
    destroy() {
      destroyed = true;
      clearInterval(lookupRecheck);
      clearTimeout(savedTimer);
      clearTimeout(lookup.readyTimer);
      window.removeEventListener('message', onLookupMessage);
      darkQuery.removeEventListener('change', onScheme);
      clearTimeout(previewTimer);
      resizeObserver.disconnect();
      preview?.stop();
      bookNav?.destroy();
      for (const recorder of recorders) recorder.stop();
      // 离开页面前把还没发出去的改动发掉
      if (sendTimer) {
        clearTimeout(sendTimer);
        flush();
      }
    },
  };
}
