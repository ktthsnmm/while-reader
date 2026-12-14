// 读书（Beta）用到的文字处理，纯逻辑：
//   EPUB 里的一页 XHTML → 一段一段的正文；
//   一段正文 → 一句一句、长短合适的小段（弹幕就是一小段一小段地滚）；
//   一小段 → 一个个词（用来做「分词留空」「词首加粗」）。
// 主进程、弹幕层、管理窗口、单元测试共用，不依赖 Electron 或 DOM。
//
// 注音（日语书里标在汉字上面的振假名）：正文里用三个私用区的字符把「底字 + 读音」包起来——〈开〉底字〈隔〉读音〈闭〉。
// 这样一段正文仍然是一个普通的字符串，存盘、切分都方便；要显示、要朗读、要数字数的时候再拆开
// （plainText 只留底字，spokenText 换成读音，layoutPieces 给出带注音的排版）。

import { detectLanguage } from './speech.js';

// 码位都用 fromCharCode 或者「字符串里的转义」来写，源码里不出现看不见的字符
const RUBY_OPEN = String.fromCharCode(0xe000);
const RUBY_SEP = String.fromCharCode(0xe001);
const RUBY_CLOSE = String.fromCharCode(0xe002);
const RUBY_MARKS = `${RUBY_OPEN}${RUBY_SEP}${RUBY_CLOSE}`;
const RUBY_RE = new RegExp(`${RUBY_OPEN}([^${RUBY_MARKS}]*)${RUBY_SEP}([^${RUBY_MARKS}]*)${RUBY_CLOSE}`, 'g');
const RUBY_MARK_RE = new RegExp(`[${RUBY_MARKS}]`, 'g');

// 占一个字宽的字符：中日韩文字、假名、全角标点
const WIDE = '\\u1100-\\u11FF\\u2E80-\\u9FFF\\uAC00-\\uD7AF\\uF900-\\uFAFF\\uFE30-\\uFE4F\\uFF00-\\uFF60\\uFFE0-\\uFFE6';
const WIDE_RE = new RegExp(`[${WIDE}]`);
// 正文里用不着、留着只会捣乱的字符：软连字符、零宽字符、字节序标记
const INVISIBLE_RE = new RegExp('[\\u00AD\\u200B-\\u200F\\u2060\\uFEFF]', 'g');
// 段首段尾要去掉的空白（中文、日文书常用全角空格缩进）
const EDGE_SPACE = '[\\s\\u00A0\\u3000]';
const TRIM_RE = new RegExp(`^${EDGE_SPACE}+|${EDGE_SPACE}+$`, 'g');
const SPACE_RE = new RegExp('[\\s\\u00A0]+', 'g');

const isWide = (ch) => ch.length > 1 || WIDE_RE.test(ch);
const charWidth = (ch) => (isWide(ch) ? 1 : 0.5);

// ───────────────────────── 注音 ─────────────────────────

/** 给一段底字标上读音。没有读音就是底字自己。 */
export function ruby(base, reading) {
  return base && reading ? `${RUBY_OPEN}${base}${RUBY_SEP}${reading}${RUBY_CLOSE}` : base;
}

/** 看得见的正文：只留底字，读音去掉。 */
export function plainText(marked) {
  return String(marked ?? '').replace(RUBY_RE, '$1').replace(RUBY_MARK_RE, '');
}

/** 读出来的正文：标了读音的地方按读音读（作者特意标的，比语音自己猜的准）。 */
export function spokenText(marked) {
  return String(marked ?? '').replace(RUBY_RE, '$2').replace(RUBY_MARK_RE, '');
}

/** 一段正文有多宽，按全角字算：一个汉字、假名算 1，一个字母、数字、半角标点算 0.5。 */
export function textWidth(marked) {
  let width = 0;
  for (const ch of plainText(marked)) width += charWidth(ch);
  return width;
}

/**
 * 把一段正文拆成不能再分的小单位：一个字符，或者一组注音（底字和读音不能拆开）。
 * @returns {Array<{ t: string, p: string, w: number, reading?: string }>} t：原样（带标记）；p：看得见的字；w：宽度
 */
function toUnits(marked) {
  const chars = [...String(marked ?? '')];
  const units = [];
  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i];
    if (ch === RUBY_OPEN) {
      const sep = chars.indexOf(RUBY_SEP, i + 1);
      const close = chars.indexOf(RUBY_CLOSE, i + 1);
      if (sep > i && close > sep) {
        const base = chars.slice(i + 1, sep).join('');
        const reading = chars.slice(sep + 1, close).join('');
        if (base) units.push({ t: ruby(base, reading), p: base, w: textWidth(base), reading });
        i = close;
      }
      continue;
    }
    // 落单的标记：丢掉
    if (ch === RUBY_SEP || ch === RUBY_CLOSE) continue;
    units.push({ t: ch, p: ch, w: charWidth(ch) });
  }
  return units;
}

const joinUnits = (units) => units.map((u) => u.t).join('');
const unitsWidth = (units) => units.reduce((sum, u) => sum + u.w, 0);

// ───────────────────────── XHTML → 段落 ─────────────────────────

// 拉丁一区的命名字符（&eacute; 之类），按码位顺序从 160 排到 255
const LATIN1_NAMES =
  'nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest ' +
  'Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig ' +
  'agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml';
const ENTITY_CODES = {
  amp: 38, lt: 60, gt: 62, quot: 34, apos: 39,
  OElig: 0x152, oelig: 0x153, Scaron: 0x160, scaron: 0x161, Yuml: 0x178,
  ensp: 0x2002, emsp: 0x2003, thinsp: 0x2009, zwnj: 0x200c, zwj: 0x200d,
  ndash: 0x2013, mdash: 0x2014, lsquo: 0x2018, rsquo: 0x2019, sbquo: 0x201a, ldquo: 0x201c, rdquo: 0x201d, bdquo: 0x201e,
  dagger: 0x2020, Dagger: 0x2021, bull: 0x2022, hellip: 0x2026, permil: 0x2030, prime: 0x2032, Prime: 0x2033,
  lsaquo: 0x2039, rsaquo: 0x203a, euro: 0x20ac, trade: 0x2122, larr: 0x2190, rarr: 0x2192,
};
LATIN1_NAMES.split(' ').forEach((name, i) => {
  ENTITY_CODES[name] = 160 + i;
});

/** 把 &amp; &#8212; &#x2014; 这类写法换回字符。不认识的原样留着。 */
export function decodeEntities(text) {
  return String(text ?? '').replace(/&(#x[0-9a-f]+|#\d+|[a-z][a-z0-9]*);/gi, (whole, name) => {
    let code;
    if (name[0] === '#') code = name[1] === 'x' || name[1] === 'X' ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10);
    else code = ENTITY_CODES[name];
    if (!Number.isFinite(code) || code <= 0 || code > 0x10ffff) return whole;
    try {
      return String.fromCodePoint(code);
    } catch {
      return whole;
    }
  });
}

// 这些标签一开始、一结束，都意味着换了一段
const BLOCK_TAGS = new Set(
  'address article aside blockquote body br center dd details div dl dt fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hr html li main nav ol p pre section summary table tbody tfoot thead tr ul'.split(
    ' ',
  ),
);
// 这些标签连同里面的东西都不是正文
const SKIP_TAGS = ['head', 'script', 'style', 'svg', 'math', 'rp', 'rtc', 'template', 'noscript', 'iframe', 'object'];
const SKIP_RE = new RegExp(`<(${SKIP_TAGS.join('|')})\\b[^>]*>[\\s\\S]*?</\\1\\s*>`, 'gi');
const TAG_RE = /<(\/?)([A-Za-z][\w.-]*:)?([A-Za-z][\w.-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
// 上标里只有这些的话，是脚注的记号（[1]、①、*），不读
const NOTE_MARK_RE = /^[\s[\](（）)【】〔〕*＊†‡注\d①-⑳]+$/;
// 源文件里一段话中间折了行：两边都是中日文的话直接接上，不留空格（西文折行处留一个空格，由后面的合并空白来做）
const LINE_JOIN_RE = new RegExp(`(?<=[${WIDE}${RUBY_CLOSE}])[ \\t]*[\\r\\n]+[ \\t]*(?=[${WIDE}${RUBY_OPEN}])`, 'g');

/**
 * EPUB 里的一页 XHTML → 一段一段的正文。
 * 标题（h1–h6）会标出来；日语书的注音（ruby）留在正文里（见文件开头的说明）；脚注记号、图片、样式都不要。
 * @param {string} html
 * @param {{ anchors?: Set<string> }} [options] anchors：目录指到这一页里的哪些位置（元素的 id）。碰到了就在那里放一个记号，
 *   调用方据此把一页拆成几章（有的书整本只有一页）。
 * @returns {Array<{ text: string, head?: true } | { anchor: string }>}
 */
export function htmlToBlocks(html, { anchors } = {}) {
  const source = String(html ?? '')
    .replace(RUBY_MARK_RE, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<!\[CDATA\[[\s\S]*?\]\]>/g, '')
    .replace(/<\?[\s\S]*?\?>/g, '')
    .replace(/<!DOCTYPE[^>]*>/gi, '')
    .replace(SKIP_RE, '');

  const blocks = [];
  let buf = '';
  let heading = 0;
  // 注音：底字从 buf 的哪里开始；正在读音标签里的话，读音先攒在 rt 里
  let rubyFrom = -1;
  let rt = null;
  // 上标从 buf 的哪里开始
  let supFrom = -1;

  const flush = () => {
    const text = buf.replace(INVISIBLE_RE, '').replace(LINE_JOIN_RE, '').replace(SPACE_RE, ' ').replace(TRIM_RE, '');
    buf = '';
    rubyFrom = -1;
    supFrom = -1;
    if (text) blocks.push(heading ? { text, head: true } : { text });
  };
  const addText = (raw) => {
    if (!raw) return;
    const text = decodeEntities(raw);
    if (rt != null) rt += text;
    else buf += text;
  };

  let last = 0;
  for (const match of source.matchAll(TAG_RE)) {
    addText(source.slice(last, match.index));
    last = match.index + match[0].length;
    const closing = match[1] === '/';
    const name = match[3].toLowerCase();
    const attrs = match[4];

    if (!closing && anchors?.size) {
      const id = /(?:^|\s)id\s*=\s*(?:"([^"]*)"|'([^']*)')/i.exec(attrs);
      const value = id ? (id[1] ?? id[2]) : null;
      if (value && anchors.has(value)) {
        flush();
        blocks.push({ anchor: value });
      }
    }

    if (/^h[1-6]$/.test(name)) {
      flush();
      heading = closing ? 0 : Number(name[1]);
    } else if (BLOCK_TAGS.has(name)) {
      flush();
    } else if (name === 'td' || name === 'th') {
      buf += ' ';
    } else if (name === 'ruby') {
      rubyFrom = closing ? -1 : buf.length;
      rt = null;
    } else if (name === 'rt') {
      if (!closing) {
        rt = '';
      } else if (rt != null) {
        if (rubyFrom >= 0) {
          const base = buf.slice(rubyFrom).replace(SPACE_RE, '');
          const reading = rt.replace(INVISIBLE_RE, '').replace(SPACE_RE, '');
          buf = buf.slice(0, rubyFrom) + ruby(base, reading);
          // 一个 ruby 里可以有好几组「底字 + 读音」
          rubyFrom = buf.length;
        }
        rt = null;
      }
    } else if (name === 'sup') {
      if (!closing) {
        supFrom = buf.length;
      } else if (supFrom >= 0) {
        if (NOTE_MARK_RE.test(buf.slice(supFrom))) buf = buf.slice(0, supFrom);
        supFrom = -1;
      }
    }
  }
  addText(source.slice(last));
  flush();
  return blocks;
}

// ───────────────────────── 段落 → 一句一句 ─────────────────────────

const TERMINATORS = '。！？!?…‥';
const CLOSERS = '”’」』）)】》〉］]〕｝}';
const STRAIGHT_QUOTES = '"\'';
const CLAUSE_MARKS = '，、；：,;:';
// 句点前面是这些的话，是缩写，不是句子结束
const ABBREVIATIONS = new Set(
  'mr mrs ms dr prof sr jr st mt vs etc no fig gen col lt capt sgt rev hon mme mlle inc ltd co vol pp ca approx e.g i.e a.m p.m u.s u.k'.split(' '),
);
/** 比这还短的碎句不单独占一条 */
const MIN_WIDTH = 5;
/** 一句话只比上限长出这么一点的话，不拆 */
const OVERFLOW = 1.15;

const isSpace = (ch) => /\s/.test(ch);

/** 这个半角句点是不是一句话的结束（而不是小数点、缩写、人名缩写）。 */
function isSentencePeriod(units, i) {
  let j = i + 1;
  while (j < units.length && units[j].p === '.') j++;
  while (j < units.length && (CLOSERS.includes(units[j].p) || STRAIGHT_QUOTES.includes(units[j].p))) j++;
  if (j >= units.length) return true;
  // 后面紧跟着字（没有空格）：是中日文才算句末；是字母数字（3.14、example.com）不算
  if (!isSpace(units[j].p)) return isWide(units[j].p);
  while (j < units.length && isSpace(units[j].p)) j++;
  if (j >= units.length) return true;
  // 后面是小写字母：多半是缩写（approx. five）
  if (/\p{Ll}/u.test(units[j].p)) return false;
  let word = '';
  for (let k = i - 1; k >= 0 && /[A-Za-z.]/.test(units[k].p); k--) word = units[k].p + word;
  if (ABBREVIATIONS.has(word.toLowerCase())) return false;
  // 单个字母：人名缩写（J. K. Rowling）
  return !/^[A-Za-z]$/.test(word);
}

/** 一段正文 → 一句一句。句末标点和紧跟着的右引号、右括号留在前一句。 */
export function splitSentences(marked) {
  const units = toUnits(marked);
  const sentences = [];
  let start = 0;
  const cut = (end) => {
    const sentence = joinUnits(units.slice(start, end)).trim();
    if (sentence) sentences.push(sentence);
    start = end;
  };
  for (let i = 0; i < units.length; i++) {
    const ch = units[i].p;
    if (!(TERMINATORS.includes(ch) || (ch === '.' && isSentencePeriod(units, i)))) continue;
    let end = i + 1;
    while (end < units.length && (TERMINATORS.includes(units[end].p) || units[end].p === '.')) end++;
    while (end < units.length && CLOSERS.includes(units[end].p)) end++;
    // 直引号分不出左右：后面是空格或者到头了，才当它是右引号
    if (end < units.length && STRAIGHT_QUOTES.includes(units[end].p) && (end + 1 >= units.length || isSpace(units[end + 1].p))) end++;
    cut(end);
    i = end - 1;
  }
  cut(units.length);
  return sentences;
}

/** 两小段接起来：西文之间要补一个空格，中日文之间不用。 */
function glue(a, b) {
  const tail = [...plainText(a)].at(-1) ?? '';
  const head = [...plainText(b)][0] ?? '';
  return isWide(tail) || isWide(head) ? a + b : `${a} ${b}`;
}

/**
 * 中日文里哪些位置是词和词的交界（可以在那里断开）。日语的助词、词尾跟着前面的词，不在它们前面断。
 * @returns {Set<number> | null} 可以在第几个单位前面断；没有分词器就返回 null（哪里都能断）
 */
function wordBreaks(units, lang) {
  const segmenter = wordSegmenter(lang);
  if (!segmenter) return null;
  const unitAt = new Map();
  let offset = 0;
  units.forEach((unit, i) => {
    unitAt.set(offset, i);
    offset += unit.p.length;
  });
  const japanese = String(lang).startsWith('ja');
  const breaks = new Set();
  for (const { index, segment } of segmenter.segment(units.map((u) => u.p).join(''))) {
    if (unitAt.has(index) && !(japanese && attachesInJapanese(segment))) breaks.add(unitAt.get(index));
  }
  return breaks;
}

/** 一个分句自己就超长：西文在空格处断开，中日文在词和词之间平均切成差不多长的几段。 */
function hardSplit(units, limit, lang) {
  const total = unitsWidth(units);
  const target = total / Math.ceil(total / limit);
  const noBreakBefore = TERMINATORS + CLOSERS + CLAUSE_MARKS;
  const allowed = units.some((u) => isWide(u.p)) ? wordBreaks(units, lang) : null;
  const out = [];
  let start = 0;
  let width = 0;
  let lastBreak = -1;
  for (let i = 0; i < units.length; i++) {
    width += units[i].w;
    const next = units[i + 1];
    if (!next) break;
    // 这个字后面能不能断：它是空格，或者它和下一个字里有一个是中日文、而且这里是两个词之间；标点不能落在下一段开头
    const between = (isWide(units[i].p) || isWide(next.p)) && (!allowed || allowed.has(i + 1));
    if ((units[i].p === ' ' || between) && !noBreakBefore.includes(next.p)) lastBreak = i + 1;
    // 够长了、而且这里正好能断，就断；一直等不到能断的地方、眼看要超过上限了，退回上一个能断的地方
    if ((width >= target && lastBreak === i + 1) || (width > limit && lastBreak > start)) {
      out.push(units.slice(start, lastBreak));
      width = unitsWidth(units.slice(lastBreak, i + 1));
      start = lastBreak;
      lastBreak = -1;
    }
  }
  if (start < units.length) out.push(units.slice(start));
  return out;
}

/** 一句话太长：先在逗号、顿号、分号处分开，再把相邻的拼回去，每段长短差不多、都不超过上限。 */
function splitLong(marked, limit, lang) {
  const units = toUnits(marked);
  const clauses = [];
  let start = 0;
  for (let i = 0; i < units.length; i++) {
    const ch = units[i].p;
    if (!CLAUSE_MARKS.includes(ch)) continue;
    // 数字里的逗号、冒号（1,000、12:30）不算
    if ((ch === ',' || ch === ':') && /\d/.test(units[i - 1]?.p ?? '') && /\d/.test(units[i + 1]?.p ?? '')) continue;
    let end = i + 1;
    while (end < units.length && CLOSERS.includes(units[end].p)) end++;
    clauses.push(units.slice(start, end));
    start = end;
    i = end - 1;
  }
  if (start < units.length) clauses.push(units.slice(start));

  const pieces = clauses.flatMap((clause) => (unitsWidth(clause) > limit ? hardSplit(clause, limit, lang) : [clause]));
  const total = unitsWidth(units);
  // 不是一味塞满：按「分成几段」平均下来的长度去拼，免得最后剩一小截
  const target = Math.min(limit, (total / Math.ceil(total / limit)) * 1.15);
  const out = [];
  let current = [];
  for (const piece of pieces) {
    if (current.length && unitsWidth(current) + unitsWidth(piece) > target) {
      out.push(current);
      current = [];
    }
    current = current.concat(piece);
  }
  if (current.length) out.push(current);
  return out.map((chunk) => joinUnits(chunk).trim()).filter(Boolean);
}

/**
 * 一段正文 → 弹幕上一条一条滚过去的小段：一句一条；太短的碎句（「嗯。」「他……」）并到旁边那句里；
 * 太长的句子在逗号处拆开（只超出一点点的就不拆了）。
 * @param {string} marked
 * @param {number} [max] 一条大约最多多宽（按全角字算，见 textWidth）
 * @param {string} [lang] 这本书的语言：没有逗号可拆的长句要在词和词之间断开，分词要知道是什么语言
 * @returns {string[]}
 */
export function segmentParagraph(marked, max = 32, lang = 'zh-CN') {
  const limit = Math.max(8, Number(max) || 32);
  const merged = [];
  for (const sentence of splitSentences(marked)) {
    const last = merged.at(-1);
    const lastWidth = last ? textWidth(last) : 0;
    const width = textWidth(sentence);
    if (last && (lastWidth < MIN_WIDTH || width < MIN_WIDTH) && lastWidth + width <= limit) merged[merged.length - 1] = glue(last, sentence);
    else merged.push(sentence);
  }
  return merged.flatMap((sentence) => (textWidth(sentence) > limit * OVERFLOW ? splitLong(sentence, limit, lang) : [sentence]));
}

// ───────────────────────── 一小段 → 词 ─────────────────────────

const segmenters = new Map();

/** 按语言拿分词器（系统自带的，中文、日文也能分词）。没有的话返回 null。 */
function wordSegmenter(lang) {
  const locale = String(lang || 'zh').split('-')[0];
  if (!segmenters.has(locale)) {
    let segmenter = null;
    try {
      segmenter = new Intl.Segmenter(locale, { granularity: 'word' });
    } catch {
      segmenter = null;
    }
    segmenters.set(locale, segmenter);
  }
  return segmenters.get(locale);
}

/** 没有分词器时的退路：西文按字母数字连成词，其余每个字符自己一块。 */
function fallbackWords(plain) {
  const words = [];
  for (const match of plain.matchAll(/[\p{L}\p{N}'’-]+|[\s\S]/gu)) {
    const cjk = isWide(match[0]);
    words.push({ start: match.index, end: match.index + match[0].length, word: !cjk && /[\p{L}\p{N}]/u.test(match[0]) });
  }
  return words;
}

// 日语分词会把助词、词尾单独分出来（宵山｜の｜万華鏡｜を）。留空的时候让它们跟着前面的词，像儿童读物那样按「文節」空开
const JA_ATTACHED = new Set(
  'から まで より です ます でし まし ない たい だけ ので のに など って では には とは にも でも へは ある いる する した して だっ たら なら れる られ せる ながら けど けれど'.split(' '),
);
const HIRAGANA_RE = new RegExp('^[\\u3040-\\u309F]+$');
const attachesInJapanese = (text) => HIRAGANA_RE.test(text) && ([...text].length === 1 || JA_ATTACHED.has(text));

/**
 * 词首加粗时，一个词开头加粗几个字。西文加粗前面将近一半；中日文两个字以上的词加粗第一个字。
 * @param {string} word
 */
export function emphasisLength(word) {
  const chars = [...word];
  if (chars.some(isWide)) return chars.length >= 2 ? 1 : 0;
  return Math.max(1, Math.ceil(chars.length * 0.4));
}

/**
 * 一小段正文排版时要用的结构：一个词一块，块里是一截截文字（带不带注音、加不加粗）。
 * @param {string} marked
 * @param {string} [lang] 这本书的语言（决定怎么分词）
 * @param {{ emphasis?: boolean }} [options] emphasis：词首加粗
 * @returns {Array<{ word: boolean, cjk: boolean, gap: boolean, parts: Array<{ t: string, r?: string, b?: true }> }>}
 *   word：是不是一个词（标点、空格不是）；cjk：是中日文的词；gap：前面紧挨着另一个中日文的词（「分词留空」就空在这里）；
 *   parts 里 t 是文字、r 是标在上面的读音、b 是要加粗
 */
export function layoutPieces(marked, lang = 'zh-CN', { emphasis = false } = {}) {
  const units = toUnits(marked);
  if (!units.length) return [];
  const starts = [];
  let offset = 0;
  for (const unit of units) {
    starts.push(offset);
    offset += unit.p.length;
  }
  const plain = units.map((u) => u.p).join('');
  const segmenter = wordSegmenter(lang);
  const raw = segmenter
    ? [...segmenter.segment(plain)].map((s) => ({ start: s.index, end: s.index + s.segment.length, word: !!s.isWordLike }))
    : fallbackWords(plain);

  // 一组注音不能被分到两个词里：碰上了就把这两个词并成一个
  const rubies = units.flatMap((u, i) => (u.reading ? [[starts[i], starts[i] + u.p.length]] : []));
  const words = [];
  for (const piece of raw) {
    const last = words.at(-1);
    if (last && rubies.some(([from, to]) => from < last.end && to > last.end)) {
      last.end = piece.end;
      last.word = true;
    } else {
      words.push({ ...piece });
    }
  }

  const japanese = String(lang).startsWith('ja');
  const pieces = [];
  let index = 0;
  let previousCjkWord = false;
  for (const { start, end, word } of words) {
    const own = [];
    while (index < units.length && starts[index] < end) own.push(units[index++]);
    if (!own.length) continue;
    const text = plain.slice(start, end);
    const cjk = word && [...text].some(isWide);
    // 加粗开头的几个字；碰上注音就整组一起加粗
    let bold = emphasis && word ? emphasisLength(text) : 0;
    const parts = [];
    for (const unit of own) {
      const strong = bold > 0;
      bold -= [...unit.p].length;
      const lastPart = parts.at(-1);
      if (unit.reading) parts.push(strong ? { t: unit.p, r: unit.reading, b: true } : { t: unit.p, r: unit.reading });
      else if (lastPart && !lastPart.r && !!lastPart.b === strong) lastPart.t += unit.p;
      else parts.push(strong ? { t: unit.p, b: true } : { t: unit.p });
    }
    pieces.push({ word, cjk, gap: cjk && previousCjkWord && !(japanese && attachesInJapanese(text)), parts });
    previousCjkWord = cjk;
  }
  return pieces;
}

// ───────────────────────── 这本书是什么语言 ─────────────────────────

const DECLARED_LANGS = [
  [/^ja/i, 'ja-JP'],
  [/^zh[-_](tw|hant)/i, 'zh-TW'],
  [/^zh[-_]hk/i, 'zh-HK'],
  [/^zh/i, 'zh-CN'],
  [/^en[-_]gb/i, 'en-GB'],
  [/^en/i, 'en-US'],
  [/^ko/i, 'ko-KR'],
  [/^fr/i, 'fr-FR'],
  [/^de/i, 'de-DE'],
  [/^es/i, 'es-ES'],
  [/^it/i, 'it-IT'],
  [/^pt/i, 'pt-BR'],
  [/^ru/i, 'ru-RU'],
];

/**
 * 一本书用什么语言读、怎么分词。书里自己写的语言（dc:language）经常是错的（转换工具随手填的 en），
 * 所以先看正文是什么文字，对得上才信书里写的。
 * @param {string[]} paras 正文里抽出来的一些段落
 * @param {string} [declared] 书里写的语言
 * @returns {string} 朗读用的语言代码（见 shared/speech.js 的 SPEECH_LANGS）
 */
export function guessBookLang(paras, declared = '') {
  const detected = detectLanguage(paras.map((text) => ({ front: plainText(text) })));
  const mapped = DECLARED_LANGS.find(([re]) => re.test(String(declared).trim()))?.[1];
  if (!mapped) return detected;
  const family = (code) => code.slice(0, 2);
  if (family(mapped) === family(detected)) return mapped;
  // 正文是拉丁字母，书里写的也是一种用拉丁字母的语言（法语、德语……）：听书里的
  const latin = ['en', 'fr', 'de', 'es', 'it', 'pt'];
  if (latin.includes(family(detected)) && latin.includes(family(mapped))) return mapped;
  return detected;
}
