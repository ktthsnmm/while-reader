// While Reader 自带的查词页面：交过来一段文字（阅读带上的一两句、一整章），词自动分好，点一下、圈一下就查系统词典，
// 词典卡片上点星号收藏进这本书的生词词库，收藏过的词带底色。
//
// 两种样子（网址里的 mode）：
//   strip  阅读带旁边的小窗：只有眼前这一两句。解释卡片排在句子下面；页面有多高随时告诉外面，外面跟着调窗口
//   page   读书页「正文」里的一整章：一段一段排下来，每段左边有一个「从这一段开始读」的 ▶；解释卡片浮在词旁边
//
// 和外面说话用 postMessage，每条消息是 { from, type, … }，外面发来的 from 是 'host'，这边发出去的是 'reader'。
// 说的是课堂播放器查词页面那一套（见 shared/lookup.js），另外多两样，因为这里自己不联网、不碰词库：
//   explain { id, book, lang, term, sentence, context }  → 外面回 explained { id, ok, dict, term | error }（查系统词典；名字是历史原因；term 是实际查的词，可能比点中的长）
//   save    { id, book, lang, term, reading, accent, meaning, explanation, sentence } → 外面回 saved { id, ok, added, term, deck }
// 是小窗（整个窗口）时，消息发给自己这个窗口，由小窗的桥（src-tauri/bridge/lookup.js）转给 Rust（lookup.rs、lookup_words.rs）；
// 嵌在读书页里时，对方是上一层的管理窗口（manager/book-view.js）。

import { IS_EN, L } from '../../shared/i18n.js';

const query = new URLSearchParams(location.search);
const MODE = query.get('mode') === 'strip' ? 'strip' : 'page';
const THEMES = ['light', 'dark', 'eye', 'green', 'auto'];
const framed = window.parent !== window;
const root = document.getElementById('reader');
// tauri:// 这种地址的 origin 在有的地方是 'null'，那样的话发消息时不能拿它当目标
const TARGET = location.origin && location.origin !== 'null' ? location.origin : '*';

/** 发给外面 */
const post = (type, data = {}) => (framed ? window.parent : window).postMessage({ from: 'reader', type, ...data }, TARGET);

/** 外面发来的只认：嵌着这一页的上一层（同一个应用的页面），或者这个窗口自己（桥发来的） */
const trusted = (event) => (framed ? event.source === window.parent : event.source === window) && event.origin === location.origin;

/** 造一个元素 */
function h(tag, props, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (key === 'class') el.className = value;
    else if (key === 'dataset') Object.assign(el.dataset, value);
    else el.setAttribute(key, value === true ? '' : value);
  }
  el.append(...children.flat().filter((c) => c != null && c !== false));
  return el;
}

const clean = (value) => (typeof value === 'string' ? value : '').replace(/\s+/g, ' ').trim();

// ---------- 现在显示的是什么 ----------

let book = { id: '', title: '' };
let lang = '';
/** 这本书收藏过的词 */
let saved = new Set();
/** 画在页面上的一块块文字：元素 → { text, off: [开始, 结束] 不淡的那一截 }（收藏的词变了，照着它重新标一遍） */
const blocks = new Map();

// ---------- 分词、分句 ----------

const segmenters = new Map();
function segmenter(granularity) {
  const key = `${lang}|${granularity}`;
  if (!segmenters.has(key)) {
    let made;
    try {
      made = new Intl.Segmenter(lang || undefined, { granularity });
    } catch {
      made = new Intl.Segmenter(undefined, { granularity });
    }
    segmenters.set(key, made);
  }
  return segmenters.get(key);
}

/** 这段文字里一句句的位置 [[开始, 结束], …] */
const sentencesOf = (text) => [...segmenter('sentence').segment(text)].map((s) => [s.index, s.index + s.segment.length]);

/** 位置 at 所在的那一句 */
function sentenceAt(text, at, until = at + 1) {
  const hit = sentencesOf(text).filter(([start, end]) => start < until && end > at);
  if (!hit.length) return text;
  return text.slice(hit[0][0], hit.at(-1)[1]).trim();
}

/** 收藏过的词在这段文字里出现在哪 [[开始, 结束], …] */
function savedRanges(text) {
  const ranges = [];
  const lower = text.toLowerCase();
  for (const term of saved) {
    const t = term.toLowerCase();
    if (!t) continue;
    for (let i = lower.indexOf(t); i >= 0; i = lower.indexOf(t, i + t.length)) ranges.push([i, i + t.length]);
  }
  return ranges;
}

/**
 * 把一块文字画成一个个词：能点的词是 <span class="w">，标点、空白是普通文字。
 * dim：[开始, 结束] 以外的部分淡一点（strip 里补出来的前后半句）
 */
function fill(el, text, dim = null) {
  blocks.set(el, { text, dim });
  const marks = savedRanges(text);
  const nodes = [];
  for (const seg of segmenter('word').segment(text)) {
    const start = seg.index;
    const end = start + seg.segment.length;
    const off = dim && (end <= dim[0] || start >= dim[1]);
    if (!seg.isWordLike) {
      nodes.push(off ? h('span', { class: 'off' }, seg.segment) : document.createTextNode(seg.segment));
      continue;
    }
    const isSaved = marks.some(([a, b]) => a < end && b > start);
    nodes.push(h('span', { class: `w${isSaved ? ' saved' : ''}${off ? ' off' : ''}`, dataset: { at: String(start) } }, seg.segment));
  }
  el.replaceChildren(...nodes);
  return el;
}

/** 收藏的词变了：每块文字重新标一遍 */
function refill() {
  for (const [el, { text, dim }] of blocks) if (el.isConnected) fill(el, text, dim);
}

// ---------- strip：眼前这一两句 ----------

const SPACE = /[\s 　]/;
function squeeze(text) {
  let out = '';
  const at = [];
  for (let i = 0; i < text.length; i++) {
    if (SPACE.test(text[i])) continue;
    out += text[i];
    at.push(i);
  }
  return { out, at };
}

const STRIP_MAX = 600;

/**
 * 屏幕上正滚着的那几小段（shown）在所在的那一段（whole）里是哪里到哪里，再往两头补到整句：
 * 滚动的带子上常常只有半句话，停下来查词的时候把整句摆出来。返回 { text, dim }；对不上、补完太长就只有屏幕上那一截。
 */
function aroundShown(shown, whole) {
  const want = squeeze(shown).out;
  const { out, at } = squeeze(whole);
  const i = want ? out.indexOf(want) : -1;
  if (i < 0) return { text: shown, dim: null };
  const from = at[i];
  const to = at[i + want.length - 1] + 1;
  const hit = sentencesOf(whole).filter(([start, end]) => start < to && end > from);
  const start = hit.length ? hit[0][0] : from;
  const end = hit.length ? hit.at(-1)[1] : to;
  if (end - start > STRIP_MAX) return { text: whole.slice(from, to), dim: null };
  return { text: whole.slice(start, end), dim: [from - start, to - start] };
}

const headTitle = h('span', { class: 'head-title' });
const head = h('div', { class: 'head' }, headTitle, h('button', { class: 'icon-btn', title: L('关闭', 'Close'), 'aria-label': L('关闭', 'Close'), onclick: () => post('close') }, '×'));
const body = h('div', { class: 'text' });
/** 小窗里卡片排在句子下面 */
const cardSlot = h('div');
root.append(...(MODE === 'strip' ? [head, body, cardSlot] : [body]));

/** 这一块文字所在的整段：strip 里是外面给的 context（拿它把带子上的半句话补成整句） */
let stripContext = '';

/** solo：划词查词的小窗（在别的应用里选中文字后弹出来的）。没有书，选中的那个词一进来就查 */
let solo = false;

function showStrip(m) {
  const shown = clean(Array.isArray(m.text) ? m.text.join('') : m.text);
  stripContext = clean(m.context).slice(0, 4000);
  const { text, dim } = stripContext ? aroundShown(shown, stripContext) : { text: shown, dim: null };
  headTitle.textContent = solo ? L('查词', 'Look up') : book.title;
  const term = clean(m.term);
  if (m.notice) body.replaceChildren(h('p', { class: 'card-note' }, m.notice));
  // 只选了一个词、没读到前后文：卡片上已经写着这个词了，上面不用再摆一遍
  else if (solo && text === term) body.replaceChildren();
  else body.replaceChildren(fill(h('p', { lang }), text, dim));
}

// ---------- page：一整章 ----------

let nowPara = null;

function markNow(scroll) {
  body.querySelector('.para.now')?.classList.remove('now');
  const el = nowPara == null ? null : body.querySelector(`.para[data-para="${nowPara}"]`);
  if (!el) return;
  el.classList.add('now');
  if (scroll) el.scrollIntoView({ block: 'center' });
}

function showPage(m) {
  const paras = (Array.isArray(m.paras) ? m.paras : []).map((p) => (typeof p === 'string' ? p : ''));
  const heads = new Set(Array.isArray(m.heads) ? m.heads : []);
  nowPara = Number.isInteger(m.now) ? m.now : null;
  body.replaceChildren(
    ...paras.map((text, i) =>
      h(
        'div',
        { class: `para${heads.has(i) ? ' heading' : ''}`, dataset: { para: String(i) } },
        h('button', { class: 'from', title: L('从这一段开始读', 'Read from this paragraph'), 'aria-label': L('从这一段开始读', 'Read from this paragraph'), onclick: () => post('read-from', { para: i }) }, '▶'),
        fill(h('p', { lang }), text),
      ),
    ),
  );
  window.scrollTo(0, 0);
  markNow(m.scroll !== false);
}

// ---------- 词典卡片 ----------

let seq = 0;
/** 等着外面回话的：编号 → 回调 */
const waiting = new Map();
/** 查过的：词 → 词典的结果（同一个词再点，不用再查） */
const looked = new Map();

/** 外面这么久还没回话，就当这一次没成 */
const ASK_TIMEOUT_MS = 20_000;

function ask(type, data) {
  const id = `${type[0]}${++seq}`;
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      waiting.delete(id);
      resolve({ ok: false, retry: true, error: L('词典太久没有回音，再试一次吧。', 'The dictionary took too long. Try again.') });
    }, ASK_TIMEOUT_MS);
    waiting.set(id, (answer) => {
      clearTimeout(timer);
      resolve(answer);
    });
    post(type, { id, ...data });
  });
}

/** 正开着的卡片：{ el, term, sentence, anchor } */
let card = null;
let bubble = null;

function closeCard() {
  // 划词查词的小窗没有别的东西可看：关掉卡片就是关掉小窗
  if (solo && card) post('close');
  card?.el.remove();
  card?.anchor?.classList.remove('picked');
  card = null;
}

function closeBubble() {
  bubble?.remove();
  bubble = null;
}

/** 换一张卡片前把原来那张拿掉（不算用户关的） */
function dropCard() {
  card?.el.remove();
  card?.anchor?.classList.remove('picked');
  card = null;
}

/** 卡片摆在哪：strip 里排在句子下面；page 里浮在词（或选区）下面 */
function placeCard(el, rect) {
  if (MODE === 'strip') {
    cardSlot.replaceChildren(el);
    return;
  }
  root.append(el);
  const box = root.getBoundingClientRect();
  const width = el.offsetWidth;
  const left = Math.max(8, Math.min(rect.left - box.left, box.width - width - 8));
  el.style.left = `${left}px`;
  el.style.top = `${rect.bottom - box.top + 6}px`;
}

/**
 * 查一个词。term：选中的；sentence：所在的那一句（收藏时当例句）；rect：词在屏幕上的位置；anchor：被点的那个词（有的话）
 */
async function lookUp({ term, sentence, context, rect, anchor = null }) {
  closeBubble();
  dropCard();
  anchor?.classList.add('picked');
  const el = h('div', { class: 'card', role: 'dialog' });
  card = { el, term, sentence, anchor };
  const render = (answer) => {
    if (card?.el !== el) return;
    if (answer.ok) looked.set(term, answer);
    // 没有的部分是 null：replaceChildren 会把 null 写成「null」三个字，先滤掉
    const parts = answer.ok && answer.dict?.length
      ? dictBody(typeof answer.term === 'string' && answer.term ? answer.term : term, answer.dict, sentence)
      : cardError(term, answer.error, answer.retry ? () => lookUp({ term, sentence, context, rect, anchor }) : null);
    el.replaceChildren(...parts.filter(Boolean));
  };
  el.replaceChildren(cardHead(term), h('div', { class: 'card-wait' }, L('正在查…', 'Looking up…')));
  placeCard(el, rect);
  if (looked.has(term)) return render(looked.get(term));
  render(await ask('explain', { book, lang, term, sentence, context }));
}

function cardHead(term, star = null) {
  return h(
    'div',
    { class: 'card-head' },
    h('div', { class: 'card-title' }, h('span', { class: 'card-term', lang }, term)),
    star,
    h('button', { class: 'icon-btn', title: L('关闭', 'Close'), 'aria-label': L('关闭', 'Close'), onclick: closeCard }, '×'),
  );
}

/** 星号和它下面那行提示。fields：收藏时写进卡片的内容 */
function starFor(fields) {
  const note = h('div', { class: 'card-note', hidden: true });
  const isSaved = () => saved.has(fields.term) || saved.has(card?.term);
  const star = h('button', { class: `icon-btn star${isSaved() ? ' on' : ''}`, title: L('收藏到生词词库', 'Save to word deck'), 'aria-label': L('收藏到生词词库', 'Save to word deck') }, isSaved() ? '★' : '☆');
  star.addEventListener('click', async () => {
    if (star.disabled || isSaved()) return;
    star.disabled = true;
    const answer = await ask('save', { book, lang, ...fields });
    star.disabled = false;
    if (!answer.ok) {
      note.textContent = L('没能收藏，再试一次吧。', 'Couldn’t save. Try again.');
      note.hidden = false;
      return;
    }
    saved.add(answer.term || fields.term);
    star.textContent = '★';
    star.classList.add('on');
    note.textContent = answer.added ? L(`已放进「${answer.deck}」词库`, `Added to deck “${answer.deck}”`) : L(`「${answer.deck}」词库里已经有了`, `Already in deck “${answer.deck}”`);
    note.hidden = false;
    refill();
  });
  return { star, note };
}

/** 一本词典查到的：先露几行，长的点「展开」 */
function dictEntry(entry) {
  const text = h('div', { class: 'dict-text', lang }, entry.text);
  const more = h('button', { class: 'dict-more', hidden: true }, L('展开', 'Show more'));
  more.addEventListener('click', () => {
    const open = text.classList.toggle('open');
    more.textContent = open ? L('收起', 'Show less') : L('展开', 'Show more');
  });
  requestAnimationFrame(() => {
    more.hidden = text.scrollHeight <= text.clientHeight + 1;
  });
  return h('div', { class: 'dict-entry' }, h('div', { class: 'dict-name' }, entry.name), text, more);
}

/** 系统词典查到的 */
function dictBody(term, entries, sentence) {
  // 卡片背面用查的就是这个词的那一本，不用从别的语言反查到的
  const main = (IS_EN ? null : entries.find((e) => e.chinese)) ?? entries.find((e) => e.direct) ?? entries[0];
  const { star, note } = starFor({ term, reading: main.reading, meaning: main.gloss, explanation: main.text, sentence: sentence === term ? '' : sentence });
  return [cardHead(term, star), h('div', { class: 'dict-list' }, entries.map(dictEntry)), note];
}

/** 没查到（或者出了错）。retry：给一个「再试一次」（只有等太久没回音时才有） */
function cardError(term, error, retry) {
  return [
    cardHead(term),
    h('div', { class: 'card-error' }, error || L('没查到这个词。', 'Couldn’t find this word.')),
    retry ? h('button', { class: 'card-retry', onclick: retry }, L('再试一次', 'Try again')) : null,
  ];
}

// ---------- 点词、圈词 ----------

/** 元素所在的那一块文字 */
function blockOf(node) {
  const el = node instanceof Element ? node : node?.parentElement;
  const p = el?.closest('.text p');
  return p && blocks.has(p) ? p : null;
}

/** 这一块文字所在的整段 */
const contextOf = (p) => (MODE === 'strip' ? stripContext || blocks.get(p).text : blocks.get(p).text).slice(0, 4000);

body.addEventListener('click', (event) => {
  const w = event.target instanceof Element ? event.target.closest('.w') : null;
  // 正在圈字的话不算点击
  if (!w || !(window.getSelection()?.isCollapsed ?? true)) return;
  const p = blockOf(w);
  if (!p) return;
  const { text } = blocks.get(p);
  const at = Number(w.dataset.at) || 0;
  lookUp({ term: w.textContent, sentence: sentenceAt(text, at, at + w.textContent.length), context: contextOf(p), rect: w.getBoundingClientRect(), anchor: w });
});

// 圈了一个词组：浮出「查词典」。词典只查得了单词和短语，圈得太长（一整句）就不冒按钮
const PHRASE_MAX = 40;
document.addEventListener('mouseup', () => {
  setTimeout(() => {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    const p = blockOf(range.startContainer);
    if (!p || blockOf(range.endContainer) !== p) return;
    const raw = selection.toString();
    const term = clean(raw);
    if (!term || raw.trim().includes('\n') || [...term].length > PHRASE_MAX) return;
    // 选区从这一块的第几个字开始
    const before = document.createRange();
    before.setStart(p, 0);
    before.setEnd(range.startContainer, range.startOffset);
    const at = before.toString().length;
    const { text } = blocks.get(p);
    const rect = range.getBoundingClientRect();
    closeBubble();
    const go = () => {
      selection.removeAllRanges();
      lookUp({ term, sentence: sentenceAt(text, at, at + term.length), context: contextOf(p), rect });
    };
    bubble = h('div', { class: 'bubble' }, h('button', { onmousedown: (e) => e.preventDefault(), onclick: go }, L('查词典', 'Look up')));
    root.append(bubble);
    const box = root.getBoundingClientRect();
    const left = Math.max(4, Math.min(rect.left - box.left, box.width - bubble.offsetWidth - 4));
    // 放在选区上面；上面放不下（第一行）就放下面
    const above = rect.top - box.top - bubble.offsetHeight - 6;
    const top = above >= 0 ? above : rect.bottom - box.top + 4;
    bubble.style.left = `${left}px`;
    bubble.style.top = `${Math.max(0, top)}px`;
  });
});

document.addEventListener('selectionchange', () => {
  if (bubble && (window.getSelection()?.isCollapsed ?? true)) closeBubble();
});

// Esc：开着按钮、卡片就收掉；什么都没开，就是不看了——请外面把小窗收起来
document.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape') return;
  if (solo) return post('close');
  if (bubble || card) {
    closeBubble();
    closeCard();
  } else post('close');
});

// page 里点别处，卡片收起来
document.addEventListener('mousedown', (event) => {
  if (MODE !== 'page' || !card) return;
  const target = event.target instanceof Element ? event.target : null;
  if (target && (target.closest('.card') || target.closest('.bubble') || target.closest('.w'))) return;
  closeCard();
});

// ---------- 外面发来的消息 ----------

let lastHeight = -1;
/** 小窗：内容有多高告诉外面。again：和上次一样高也说一遍（每次 show 之后都要说） */
function reportSize(again = false) {
  if (MODE !== 'strip') return;
  const height = Math.ceil(root.getBoundingClientRect().height);
  if (again || height !== lastHeight) post('size', { height: (lastHeight = height) });
}

function show(m) {
  book = { id: clean(m.book?.id), title: clean(m.book?.title).slice(0, 200) };
  lang = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(m.lang || '') ? m.lang : '';
  if (Array.isArray(m.saved)) saved = new Set(m.saved.filter((t) => typeof t === 'string' && t));
  if (THEMES.includes(m.theme)) document.documentElement.dataset.theme = m.theme;
  if (m.fontSize !== undefined) root.style.fontSize = Number(m.fontSize) >= 10 && Number(m.fontSize) <= 60 ? `${Number(m.fontSize)}px` : '';
  closeBubble();
  dropCard();
  window.getSelection()?.removeAllRanges();
  blocks.clear();
  solo = MODE === 'strip' && m.solo === true;
  if (MODE === 'strip') showStrip(m);
  else showPage(m);
  reportSize(true);
  const term = solo && !m.notice ? clean(m.term) : '';
  if (term) lookUp({ term, sentence: clean(m.text) || term, context: stripContext || clean(m.text), rect: null });
}

window.addEventListener('message', (event) => {
  const m = event.data;
  if (!m || typeof m !== 'object' || m.from !== 'host' || !trusted(event)) return;
  if (m.type === 'hello') post('ready', { mode: MODE, version: 1 });
  else if (m.type === 'show') show(m);
  else if (m.type === 'now' && MODE === 'page') {
    nowPara = Number.isInteger(m.para) ? m.para : null;
    markNow(m.scroll === true);
  } else if ((m.type === 'explained' || m.type === 'saved') && waiting.has(m.id)) {
    const done = waiting.get(m.id);
    waiting.delete(m.id);
    done(m);
  } else if (m.type === 'saved-list' && Array.isArray(m.saved)) {
    saved = new Set(m.saved.filter((t) => typeof t === 'string' && t));
    refill();
  }
});

// ---------- 告诉外面的事 ----------

/** 用户是不是正在这里查词（圈着字、开着按钮或卡片）：是的话外面别把小窗收起来 */
const busyNow = () => Boolean(card || bubble) || !(window.getSelection()?.isCollapsed ?? true);

let busy = false;
let checking = 0;
function checkBusy() {
  clearTimeout(checking);
  checking = setTimeout(() => {
    const next = busyNow();
    if (next !== busy) post('busy', { busy: (busy = next) });
  }, 60);
}
new MutationObserver(() => {
  checkBusy();
  reportSize();
}).observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
document.addEventListener('selectionchange', checkBusy);
if (MODE === 'strip') new ResizeObserver(() => reportSize()).observe(root);

post('ready', { mode: MODE, version: 1 });
