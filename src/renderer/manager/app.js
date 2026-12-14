// 管理窗口入口：侧边栏、页面切换，以及和主进程之间的状态同步。

import { L, plural } from '../../shared/i18n.js';
import { bookEmpty, mountBookView } from './book-view.js';
import { mountDeckView } from './deck-view.js';
import { button, clear, formatNumber, h, hasOpenModal, icon, iconButton, toast, toggle } from './dom.js';
import { openImportDialog } from './import-dialog.js';
import { openWordlistDialog } from './wordlist-dialog.js';
import { mountSettingsView } from './settings-view.js';
import { mountQuizView } from './quiz-view.js';
import { prettyShortcut } from './shortcut.js';

const api = window.api;

const app = {
  /** 主进程给的最新状态：{ settings, decks, status, today, shortcutOk, env, books, reading } */
  state: null,
  /** @type {{ name: 'deck' | 'settings' | 'book' | 'quiz', deckId?: string, bookId?: string }} */
  route: { name: 'deck' },
  /** 当前页面：{ update(state), tick?(), reading?(state), destroy?() } */
  view: null,
  showWelcome: false,
};

const sidebar = document.getElementById('sidebar');
const main = document.getElementById('main');

const ctx = {
  api,
  getState: () => app.state,
  navigate,
  getRoute: () => app.route,
  openImport: (options) => openImportDialog(ctx, options),
  openWordlists: () => openWordlistDialog(ctx),
  /**
   * 导入一本 EPUB 电子书（读书 Beta）。给了文件（拖进来的）就导它，没给就弹出选择文件的对话框。
   * 书由主进程按路径去读，不从页面这边把整本书传过去。
   * @param {File} [file]
   */
  async importBook(file) {
    const filePath = file ? api.pathForFile(file) : undefined;
    if (file && !filePath) {
      toast(L('拿不到这个文件的位置。换个办法：点左边「读书」旁边的 + 来选它。', 'Could not get this file’s location. Try the + next to Reading on the left to choose it instead.'), { kind: 'error' });
      return;
    }
    let result;
    try {
      result = await ctx.call('importBook', filePath);
    } catch {
      return;
    }
    if (result.reason === 'canceled') return;
    if (!result.ok) {
      toast(result.message, { kind: 'error', duration: 8000 });
      return;
    }
    await ctx.refreshState();
    navigate({ name: 'book', bookId: result.id });
    toast(
      result.existed
        ? L('这本书已经在书架上了。', 'This book is already on your shelf.')
        : L('导入好了。点右上角的「开始读」，正文就会从屏幕上滚过去。', 'Imported. Click Start reading at the top right and the text will scroll across your screen.'),
       { duration: 5000 });
  },
  /** 主进程的状态推送是异步的；刚做完的操作要马上用到新状态时（比如跳到刚建的词库）先主动取一次 */
  async refreshState() {
    app.state = await api.getState();
    renderSidebar();
  },
  /** 调用主进程接口，失败时弹提示而不是静默吞掉 */
  async call(method, ...args) {
    try {
      return await api[method](...args);
    } catch (err) {
      console.error(err);
      toast(L(`操作失败：${err?.message || err}`, `Action failed: ${err?.message || err}`), { kind: 'error' });
      throw err;
    }
  },
};

// ───────────────────────── 页面切换 ─────────────────────────

function navigate(route) {
  app.route = route;
  renderMain();
  renderSidebar();
}

function currentDeck() {
  const decks = app.state.decks;
  return decks.find((d) => d.id === app.route.deckId) || decks[0] || null;
}

function currentBook() {
  const books = app.state.books ?? [];
  return books.find((b) => b.id === app.route.bookId) || books[0] || null;
}

/** 主进程说的「打开哪一页」→ 路由。'settings'、'quiz'、'book'、'book:<书的 id>'，其余都是词库页。 */
function routeOf(view) {
  if (view === 'settings') return { name: 'settings' };
  // 划词查词还没给权限：落在说明这件事的那一栏
  if (view === 'select') return { name: 'settings', section: 'select' };
  if (view === 'quiz') return { name: 'quiz' };
  if (typeof view === 'string' && view.startsWith('book')) return { name: 'book', bookId: view.split(':')[1] };
  return null;
}

/** 现在这一页叫什么（重新启动之后回到原处用）。 */
function viewName() {
  if (app.route.name === 'settings') return 'settings';
  if (app.route.name === 'quiz') return 'quiz';
  if (app.route.name === 'book') return app.route.bookId ? `book:${app.route.bookId}` : 'book';
  return 'decks';
}

function renderMain() {
  app.view?.destroy?.();
  app.view = null;
  clear(main);

  const body = h('div', { class: 'page' });
  main.append(body);

  if (app.route.name === 'settings') {
    app.view = mountSettingsView(body, ctx);
    return;
  }
  if (app.route.name === 'quiz') {
    app.view = mountQuizView(body, ctx);
    return;
  }
  if (app.route.name === 'book') {
    const book = currentBook();
    if (!book) {
      body.append(bookEmpty(ctx));
      return;
    }
    app.route = { name: 'book', bookId: book.id };
    app.view = mountBookView(body, ctx, book.id);
    return;
  }
  const deck = currentDeck();
  if (!deck) {
    body.append(emptyLibrary());
    return;
  }
  // 第一次运行时的引导，只放在词库页顶上
  if (app.showWelcome) main.prepend(welcomeBanner());
  app.route = { name: 'deck', deckId: deck.id, focusName: app.route.focusName };
  app.view = mountDeckView(body, ctx, deck.id, { focusName: app.route.focusName });
  delete app.route.focusName;
}

function emptyLibrary() {
  return h(
    'div',
    { class: 'empty' },
    h('div', { class: 'empty-art' }, icon('file', 30)),
    h('h2', null, L('还没有词库', 'No decks yet')),
    h('p', null, L('把要背的单词或知识点导入进来，它们就会像弹幕一样时不时从屏幕上飘过。', 'Import the words or facts you want to learn, and they will drift across your screen as floating words every now and then.')),
    h(
      'div',
      { class: 'empty-actions' },
      button(L('导入内容', 'Import content'), { kind: 'primary', iconName: 'import', onClick: () => ctx.openImport() }),
      button(L('内置词表', 'Built-in lists'), { iconName: 'list', onClick: () => ctx.openWordlists() }),
      button(L('新建空词库', 'New empty deck'), { iconName: 'plus', onClick: createDeck }),
    ),
  );
}

function welcomeBanner() {
  const shortcut = app.state.settings.shortcutToggle;
  const familiarKey = app.state.settings.shortcutFamiliar;
  const close = () => {
    app.showWelcome = false;
    banner.remove();
  };
  const banner = h(
    'div',
    { class: 'welcome' },
    h(
      'div',
      { class: 'welcome-text' },
      h('h2', null, L('弹幕已经开始飘了', 'Floating words have started')),
      h(
        'ul',
        null,
        h('li', null, L('它们飘在所有窗口上面，但不会挡住你的点击，该干嘛干嘛。', 'They float above all windows without blocking your clicks, so carry on as usual.')),
        h(
          'li',
          null,
          L(
            '想细看某一条：把鼠标移上去，它会停住并展开完整内容，觉得眼熟了就点「已眼熟」，之后它就只偶尔出现。',
            'To look closer, hover over one: it stops and shows the full card. Once it feels familiar, click Familiar and it will only appear occasionally.',
          ),
        ),
        familiarKey ? h(
              'li',
              null,
              L(
                `懒得挪鼠标的话：按 ${prettyShortcut(familiarKey, app.state.env.platform)}，刚飘过的那条就标成已眼熟（再按一次撤销）。`,
                `To skip the mouse, press ${prettyShortcut(familiarKey, app.state.env.platform)} to mark the one that just passed as familiar (press again to undo).`,
              ),
            ) : null,
        h(
          'li',
          null,
          L(
            `嫌吵的时候：点菜单栏图标可以暂停${shortcut ? `，或按 ${prettyShortcut(shortcut, app.state.env.platform)} 一键开关` : ''}。`,
            `When it gets distracting, click the menu bar icon to pause${shortcut ? `, or press ${prettyShortcut(shortcut, app.state.env.platform)} to toggle` : ''}.`,
          ),
        ),
      ),
    ),
    h(
      'div',
      { class: 'welcome-actions' },
      button(L('导入我的内容', 'Import my content'), {
        kind: 'primary',
        iconName: 'import',
        onClick: () => {
          close();
          ctx.openImport();
        },
      }),
      button(L('四六级、雅思、日语 N1–N5…', 'JLPT word lists'), {
        iconName: 'list',
        title: L('添加内置词表', 'Add a built-in word list'),
        onClick: () => {
          close();
          ctx.openWordlists();
        },
      }),
      button(L('知道了', 'Got it'), { onClick: close }),
    ),
  );
  return banner;
}

// ───────────────────────── 侧边栏 ─────────────────────────

function clock(ms) {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function statusText() {
  const { status, today, decks, reading } = app.state;
  if (status.state === 'off') return { tone: 'off', text: L('已关闭', 'Off') };
  if (status.state === 'snoozed') return { tone: 'paused', text: L(`已暂停，${clock(status.until)} 恢复`, `Paused until ${clock(status.until)}`) };
  // 有书开着：词库弹幕先不飘
  if (reading?.state === 'playing') return { tone: 'on', text: L(`正在读《${reading.title}》，词库弹幕先停着`, `Reading “${reading.title}”. Deck floating words are on hold`) };
  if (reading?.state === 'paused') return { tone: 'paused', text: L(`《${reading.title}》停着，词库弹幕也先停着`, `“${reading.title}” is paused. Deck floating words are on hold too`) };
  const active = decks.filter((d) => d.enabled && d.counts.total > 0);
  if (!active.length) return { tone: 'paused', text: L('没有可飘的内容，先启用或导入一个词库', 'Nothing to show. Enable or import a deck first') };
  // 启用的词库里全都标成已眼熟了：等它们返生，或者再加点新的
  const extra = today.familiar ? L(` · 标了 ${formatNumber(today.familiar)} 个已眼熟`, ` · ${formatNumber(today.familiar)} marked familiar`) : '';
  return { tone: 'on', text: L(`今天已飘过 ${formatNumber(today.shown)} 次${extra}`, `${formatNumber(today.shown)} ${plural(today.shown, 'time')} shown today${extra}`) };
}

const side = {
  enabled: toggle(false, (checked) => ctx.call('updateSettings', { enabled: checked }), L('显示弹幕', 'Show floating words')),
  statusDot: h('span', { class: 'status-dot' }),
  statusLine: h('span', { class: 'status-line' }),
  snoozeBtn: h('button', { class: 'link-btn', type: 'button' }),
  deckList: h('nav', { class: 'deck-list' }),
  bookList: h('nav', { class: 'book-list' }),
  bookListKey: '',
  updateBox: h('div', { class: 'update-card', hidden: true }),
  updateNotesOpen: false,
  settingsBtn: null,
  quizBtn: null,
};

function buildSidebar() {
  side.snoozeBtn.addEventListener('click', () => {
    if (app.state.status.state === 'snoozed') ctx.call('resume');
    else ctx.call('snooze', 30);
  });
  side.settingsBtn = h(
    'button',
    { class: 'side-item side-settings', type: 'button', onClick: () => navigate({ name: 'settings' }) },
    icon('sliders'),
    h('span', null, L('弹幕设置', 'Floating words')),
  );
  side.quizBtn = h('button', { class: 'side-item side-quiz', type: 'button', onClick: () => navigate({ name: 'quiz' }) }, icon('checkCircle'), h('span', null, L('自测', 'Quiz')));
  sidebar.append(
    h('div', { class: 'side-head' }, h('span', { class: 'brand' }, 'While Reader')),
    h(
      'div',
      { class: 'status-card' },
      h('div', { class: 'status-row' }, h('span', { class: 'status-title' }, L('弹幕', 'Floating words')), side.enabled),
      h('div', { class: 'status-info' }, side.statusDot, side.statusLine),
      side.snoozeBtn,
    ),
    h('div', { class: 'side-section' }, h('span', null, L('词库', 'Decks')), iconButton('plus', L('新建词库', 'New deck'), createDeck)),
    side.deckList,
    side.quizBtn,
    h(
      'div',
      { class: 'side-section' },
      h('span', null, L('读书', 'Reading'), h('span', { class: 'badge beta' }, 'Beta')),
      iconButton('plus', L('导入 EPUB 电子书', 'Import EPUB book'), () => ctx.importBook()),
    ),
    side.bookList,
    side.updateBox,
    h(
      'div',
      { class: 'side-foot' },
      h('button', { class: 'side-item', type: 'button', onClick: () => ctx.openImport() }, icon('import'), h('span', null, L('导入内容…', 'Import…'))),
      h('button', { class: 'side-item', type: 'button', onClick: () => ctx.openWordlists() }, icon('list'), h('span', null, L('内置词表…', 'Built-in word lists…'))),
      side.settingsBtn,
      // 退出再自动开起来：出了小毛病、或者（从源码运行时）改了代码之后用。重启后这个窗口会回到现在这一页
      h(
        'button',
        {
          class: 'side-item side-restart',
          type: 'button',
          title: L('退出再自动开起来，进度和设置会先存好', 'Quit and reopen automatically. Progress and settings are saved first'),
          onClick: () => ctx.call('restart', viewName()),
        },
        icon('reset'),
        h('span', null, L('重新启动', 'Restart')),
      ),
    ),
  );
}

function renderStatus() {
  const { settings, status } = app.state;
  side.enabled.set(settings.enabled);
  const { tone, text } = statusText();
  side.statusDot.className = `status-dot ${tone}`;
  side.statusLine.textContent = text;
  side.snoozeBtn.hidden = status.state === 'off';
  side.snoozeBtn.textContent = status.state === 'snoozed' ? L('立即恢复', 'Resume now') : L('暂停 30 分钟', 'Pause for 30 min');
}

/** 有新版本：侧边栏里一张小卡片，说明可以展开看；点「更新并重新启动」才开始（从不悄悄装） */
function renderUpdate() {
  const update = app.state.update;
  side.updateBox.hidden = !update;
  if (!update) return;
  const installing = update.installing != null;
  clear(side.updateBox).append(
    h('div', { class: 'update-title' }, L(`有新版本 ${update.version}`, `New version ${update.version}`)),
    update.notes
      ? h('button', { class: 'link-btn', type: 'button', onClick: () => {
          side.updateNotesOpen = !side.updateNotesOpen;
          renderUpdate();
        } }, side.updateNotesOpen ? L('收起更新内容', 'Hide release notes') : L('看看更新了什么', 'See what’s new'))
      : null,
    update.notes && side.updateNotesOpen ? h('div', { class: 'update-notes' }, update.notes) : null,
    update.error ? h('div', { class: 'set-warn' }, update.error) : null,
    h(
      'button',
      { class: 'btn primary', type: 'button', disabled: installing, onClick: () => ctx.call('updateInstall').catch(() => {}) },
      installing
        ? update.installing >= 100
          ? L('正在安装…', 'Installing…')
          : L(`正在下载 ${update.installing}%`, `Downloading ${update.installing}%`)
        : L('更新并重新启动', 'Update and restart'),
    ),
  );
}

function renderSidebar() {
  renderStatus();
  renderUpdate();
  const activeId = app.route.name === 'deck' ? currentDeck()?.id : null;
  clear(side.deckList).append(
    ...app.state.decks.map((deck) =>
      h(
        'button',
        {
          class: `deck-item ${deck.id === activeId ? 'active' : ''} ${deck.enabled ? '' : 'disabled'}`,
          type: 'button',
          title: deck.enabled ? deck.name : L(`${deck.name}（已停用，不会出现在弹幕里）`, `${deck.name} (disabled, won’t appear as floating words)`),
          onClick: () => navigate({ name: 'deck', deckId: deck.id }),
        },
        h('span', { class: 'deck-dot', style: { background: deck.color } }),
        h('span', { class: 'deck-label' }, deck.name),
        deck.enabled ? null : icon('eyeOff', 13),
        h('span', { class: 'deck-count' }, formatNumber(deck.counts.total)),
      ),
    ),
  );
  side.settingsBtn.classList.toggle('active', app.route.name === 'settings');
  side.quizBtn.classList.toggle('active', app.route.name === 'quiz');
  renderBookList();
}

/** 侧边栏里的书架：一本书一行，后面是读了多少；正在读的那本前面有个小标记。 */
function renderBookList() {
  const books = app.state.books ?? [];
  const reading = app.state.reading ?? { state: 'off' };
  const activeId = app.route.name === 'book' ? currentBook()?.id : null;
  // 读书的时候进度一直在推过来：看上去没变化就不重画，免得正要点的那一行被换掉
  const key = JSON.stringify([app.route.name, activeId, reading.bookId, reading.state, books.map((b) => [b.id, b.title, b.finished, Math.round(b.progress * 100)])]);
  if (key === side.bookListKey) return;
  side.bookListKey = key;
  if (!books.length) {
    clear(side.bookList).append(
      h(
        'button',
        { class: `side-item book-none ${app.route.name === 'book' ? 'active' : ''}`, type: 'button', onClick: () => navigate({ name: 'book' }) },
        icon('book'),
        h('span', null, L('把书变成弹幕来读…', 'Read a book as floating words…')),
      ),
    );
    return;
  }
  clear(side.bookList).append(
    ...books.map((book) =>
      h(
        'button',
        {
          class: `deck-item book-item-side ${book.id === activeId ? 'active' : ''} ${book.id === reading.bookId ? `reading ${reading.state}` : ''}`,
          type: 'button',
          title: book.author ? `${book.title} · ${book.author}` : book.title,
          onClick: () => navigate({ name: 'book', bookId: book.id }),
        },
        icon(book.id === reading.bookId ? (reading.state === 'paused' ? 'pause' : 'play') : 'book', 14),
        h('span', { class: 'deck-label' }, book.title),
        h('span', { class: 'deck-count' }, book.finished ? L('读完', 'Finished') : `${Math.round(book.progress * 100)}%`),
      ),
    ),
  );
}

async function createDeck() {
  const deckId = await ctx.call('createDeck', { name: L('新词库', 'New deck') });
  await ctx.refreshState();
  navigate({ name: 'deck', deckId, focusName: true });
}

// ───────────────────────── 启动 ─────────────────────────

function onEvent(event) {
  if (event.type === 'state') {
    app.state = event.state;
    renderSidebar();
    const stale =
      (app.route.name === 'deck' && !app.state.decks.some((d) => d.id === app.route.deckId)) ||
      // 正看着的书被删了，或者书架从空的变成有书了
      (app.route.name === 'book' && !(app.state.books ?? []).some((b) => b.id === app.route.bookId) && (app.route.bookId || app.state.books?.length));
    if (stale) renderMain();
    else app.view?.update?.(app.state);
  } else if (event.type === 'reading') {
    // 读书时读到的位置一直在变：主进程只推这一小块
    app.state.reading = event.reading;
    app.state.books = event.books;
    renderStatus();
    renderBookList();
    app.view?.reading?.(app.state);
  } else if (event.type === 'tick') {
    app.state.today = event.today;
    renderStatus();
    app.view?.tick?.();
  } else if (event.type === 'frame-failed') {
    // 页面里嵌的框架（读书页里的查词页面）没加载出来
    app.view?.frameFailed?.();
  } else if (event.type === 'navigate') {
    const route = routeOf(event.view);
    if (route) navigate(route);
    else if (app.route.name !== 'deck') navigate({ name: 'deck' });
  }
}

// 把文件拖到窗口任意位置都能导入
window.addEventListener('dragover', (event) => {
  if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
});
window.addEventListener('drop', (event) => {
  const file = event.dataTransfer?.files?.[0];
  if (!file) return;
  event.preventDefault();
  if (hasOpenModal()) return;
  // 电子书不是词单：放上书架（读书 Beta）
  if (/\.epub$/i.test(file.name)) {
    ctx.importBook(file);
    return;
  }
  // 拖进来的文件默认建成一个新词库，免得混进正好开着的那个词库里；
  // 只有当前开着的是个空词库（多半就是为这次导入新建的）时才导进它里面
  const deck = app.route.name === 'deck' ? currentDeck() : null;
  ctx.openImport({ file, deckId: deck && deck.counts.total === 0 ? deck.id : undefined });
});

async function start() {
  const initial = await api.getState();
  app.state = initial;
  document.documentElement.classList.add(`platform-${initial.env.platform}`);
  app.showWelcome = initial.view === 'welcome';
  app.route = routeOf(initial.view) ?? app.route;
  buildSidebar();
  api.onEvent(onEvent);
  renderMain();
  renderSidebar();
}

start().catch((err) => {
  console.error(err);
  document.body.textContent = L(`启动失败：${err?.message || err}`, `Failed to start: ${err?.message || err}`);
});
