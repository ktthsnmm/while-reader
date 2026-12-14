// 把用户上传 / 粘贴的内容解析成卡片列表。
// 纯函数，不依赖 Electron 或 DOM：渲染进程里用它做导入预览，Node 里用它跑单元测试。
//
// 支持的输入：
//   - JSON：数组 / 对象映射 / 本应用导出的词库文件
//   - 分隔文本：Tab、逗号（CSV，支持引号）、分号、竖线、冒号、等号、" - "、多个空格
//   - 无分隔符的单词表："abandon v. 放弃" 这种，按「英文 + 词性/音标/中文」自动切开
//   - Markdown：列表、表格、"标题 + 段落"
//   - 问答体："Q: … / A: …"、"问：… / 答：…"
//   - Anki 导出的纯文本（#separator 等文件头、HTML、填空标记）
//   - PDF：由 pdf-table.js 先还原成 Tab 分隔的文本，再走这里的表格解析
//   - Excel（.xlsx）：由主进程的 xlsx.js 先还原成 Tab 分隔的文本，再走这里的表格解析
//
// 表格（CSV / TSV / Markdown 表格 / PDF 表格 / Excel）有表头时按列名对应字段：
// 单词→正面、发音/音标/假名→读音、词性+释义→背面、例句→例句、备注→备注，序号列丢掉。
// 列的顺序无所谓；认不出来的列并进备注。

import { cleanAccent } from './pitch.js';
import { L } from './i18n.js';

const MAX_FRONT = 200;
const MAX_READING = 200;
const MAX_BACK = 2000;
const MAX_EXAMPLE = 1000;
const MAX_NOTE = 2000;
export const MAX_CARDS_PER_IMPORT = 50000;

// 表头 / JSON 字段名 → 卡片的哪个字段。简体、繁体、日文界面的词典 App 导出来的列名都收在这里。
const FRONT_KEYS = [
  'front', 'word', 'term', 'q', 'question', 'title', 'name', 'key', 'headword', 'vocab', 'vocabulary', 'expression',
  'entry', 'lemma', 'phrase', 'kanji', 'hanzi',
  '单词', '词', '词语', '词汇', '词条', '生词', '术语', '正面', '问题', '题目', '标题', '知识点', '名称', '概念',
  '原文', '英文', '英语', '日文', '日语', '韩文', '韩语', '汉字',
  '表达', '短语', '词组', '惯用语', '句型',
  '單詞', '單字', '詞彙', '詞條', '生詞', '漢字', '単語', '語彙', '見出し語', '見出し', '表記',
  '表達', '表現', '短語', '詞組', '慣用語', '慣用句', '熟語', 'フレーズ',
];
const READING_KEYS = [
  'reading', 'pronunciation', 'pron', 'phonetic', 'phonetics', 'ipa', 'kana', 'hiragana', 'furigana', 'yomi', 'yomigana',
  'pinyin', 'zhuyin', 'jyutping', 'romaji', 'romanization', 'transcription',
  '发音', '读音', '读法', '假名', '音标', '拼音', '注音', '罗马音', '罗马字',
  '發音', '讀音', '讀法', '音標', '羅馬音', '発音', '読み', '読み方', 'よみ', 'よみがな', 'ふりがな', 'かな', '仮名', '振り仮名', 'ローマ字',
];
const POS_KEYS = ['pos', 'part of speech', 'word class', '词性', '词类', '詞性', '詞類', '品詞'];
const BACK_KEYS = [
  'back', 'meaning', 'meanings', 'definition', 'definitions', 'def', 'a', 'answer', 'translation', 'trans', 'desc',
  'description', 'content', 'value', 'explanation', 'interpretation', 'gloss',
  '释义', '意思', '含义', '解释', '背面', '答案', '内容', '翻译', '译文', '中文', '中文释义', '中文意思', '中文翻译', '词义', '定义', '说明',
  '釋義', '解釋', '翻譯', '譯文', '詞義', '定義', '說明', '意味', '訳', '和訳', '翻訳', '日本語訳', '解釈', '語釈', '語義',
];
const EXAMPLE_KEYS = [
  'example', 'examples', 'example sentence', 'sentence', 'sentences', 'usage', 'collocation', 'collocations',
  '例句', '例子', '例文', '用例', '造句', '例', '范例', '範例', '用法', '搭配',
];
const NOTE_KEYS = [
  'note', 'notes', 'tip', 'hint', 'remark', 'remarks', 'extra', 'memo', 'comment', 'comments', 'mnemonic',
  '备注', '笔记', '提示', '补充', '助记', '注释', '備註', '備考', '筆記', '註釋', '補充', '注釈', 'メモ',
];
// 序号这类列不是卡片内容，直接丢掉
const SKIP_KEYS = ['no', 'no.', '#', '№', 'id', 'index', 'seq', '序号', '序號', '编号', '編號', '番号'];
const ROLES = [
  ['front', FRONT_KEYS],
  ['reading', READING_KEYS],
  ['pos', POS_KEYS],
  ['back', BACK_KEYS],
  ['example', EXAMPLE_KEYS],
  ['note', NOTE_KEYS],
  ['skip', SKIP_KEYS],
];
const ROLE_BY_KEY = new Map(ROLES.flatMap(([role, keys]) => keys.map((key) => [key, role])));

// 列名前面的语言名：「英文释义」「日语例句」去掉它以后是认识的列名
const LANGUAGE_PREFIX_RE = /^(?:中文|汉语|漢語|英文|英语|英語|日文|日语|日語|日本語|韩文|韩语|韓文|韓語)の?/;

/**
 * 列名规整：不分大小写，去掉括号里的补充说明、末尾的冒号星号和编号（「Word (JP)」「释义：」「例句1」），
 * 以及前面的语言名（「英文释义」）。
 */
function columnKey(name) {
  let key = String(name).trim().toLowerCase();
  if (ROLE_BY_KEY.has(key)) return key;
  key = key.replace(/\s*[（(【[][^（()）【】[\]]*[)）】\]]$/, '').replace(/[\s:：*＊]+$/, '');
  if (ROLE_BY_KEY.has(key)) return key;
  const unnumbered = key.replace(/\s*\d{1,2}$/, '');
  if (unnumbered.length > 1) key = unnumbered;
  if (ROLE_BY_KEY.has(key)) return key;
  const bare = key.replace(LANGUAGE_PREFIX_RE, '');
  return ROLE_BY_KEY.has(bare) ? bare : key;
}
const roleOf = (name) => ROLE_BY_KEY.get(columnKey(name)) ?? null;

const CJK = '\\u2E80-\\u9FFF\\uF900-\\uFAFF\\u3040-\\u30FF\\uAC00-\\uD7AF';
const POS = '(?:n|v|vt|vi|adj|adv|prep|conj|pron|num|art|int|interj|aux|abbr|pl|a|ad|det)\\.';

// 「英文词/短语 + 空白 + 词性 | 音标 | 中文」
const SMART_RE = new RegExp(
  `^([A-Za-z][A-Za-z0-9'’.\\-]*(?: [A-Za-z0-9'’.\\-]+)*?)(\\s+)(?=${POS}|[\\[/(（【]|[${CJK}])`,
);

const SPLITTERS = {
  tab: /\t/,
  comma: /\s*,\s*/,
  semicolon: /\s*[;；]\s*/,
  pipe: /\s*\|\s*/,
  dash: /\s+(?:[-–—]{1,2}|——)\s+|\s*——\s*/,
  // 半角冒号后面跟 // 或数字时多半是网址、时间、比例，不当分隔符
  colon: /\s*(?:：|:(?!\/\/)(?!\d))\s*/,
  equals: /\s*(?<![=<>!])=(?![=>])\s*/,
  spaces: /\s{2,}/,
  space: /\s+/,
};

export const DELIMITER_LABELS = {
  auto: L('自动识别', 'Auto-detect'),
  tab: L('Tab 制表符', 'Tab'),
  comma: L('逗号 ,', 'Comma ,'),
  semicolon: L('分号 ;', 'Semicolon ;'),
  pipe: L('竖线 |', 'Vertical bar |'),
  dash: L('短横线 " - "', 'Hyphen " - "'),
  colon: L('冒号 :', 'Colon :'),
  equals: L('等号 =', 'Equals sign ='),
  spaces: L('两个以上空格', 'Two or more spaces'),
  space: L('第一个空格', 'First space'),
  smart: L('英文 + 中文（智能切分）', 'English + Chinese (smart split)'),
  none: L('不分隔（整行作为正面）', 'No delimiter (whole line is the front)'),
};

const HEADING_RE = /^(#{1,6})\s+(.+?)\s*#*\s*$/;
const TABLE_SEP_RE = /^\|?\s*:?-{2,}:?\s*(?:\|\s*:?-{2,}:?\s*)*\|?$/;
const LIST_RE = /^(?:[-*+•·▪◦]\s+|\d{1,4}[.)]\s+|\d{1,4}、\s*|[（(]\d{1,4}[)）]\s*|[①-⑳]\s*)/;
const CHECKBOX_RE = /^\[[ xX]\]\s+/;
const QA_Q_RE = /^(?:Q|问题|题目|问)\s*\d*\s*[:：.、]\s*/i;
const QA_A_RE = /^(?:A|答案|答)\s*\d*\s*[:：.、]\s*/i;
const HTML_RE = /<\/?(?:br|div|span|p|b|i|u|em|strong|font|ul|ol|li|sup|sub|a|img|h[1-6]|table|tr|td)\b[^<>]*>/i;
const ANKI_HEADER_RE = /^#([a-z][a-z ]*):(.*)$/i;
const IPA_RE = new RegExp("^[[/][A-Za-z\\u00C0-\\u024F\\u0250-\\u02FF\\u0300-\\u036F\\u0370-\\u03FF .,'’()\\-:]+[\\]/]$");
// 下面几个字符在源码里直接写出来是看不见的，所以用转义 / 码位来写
const BOM = String.fromCharCode(0xfeff);
const BOM_RE = new RegExp('^' + BOM);
// 不间断空格、全角空格
const ODD_SPACES_RE = new RegExp('[\\u00A0\\u3000]', 'g');
// 去重时把正面和背面拼成一个键用的分隔符
const KEY_SEP = String.fromCharCode(0);

/**
 * 把文件字节解码成字符串：识别 BOM，UTF-8 失败时回落到 GB18030（Windows 记事本 / Excel 导出的常见编码）。
 * @param {ArrayBuffer | Uint8Array} bytes
 */
export function decodeBytes(bytes) {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (u8.length >= 3 && u8[0] === 0xef && u8[1] === 0xbb && u8[2] === 0xbf) {
    return new TextDecoder('utf-8').decode(u8.subarray(3));
  }
  if (u8.length >= 2 && u8[0] === 0xff && u8[1] === 0xfe) return new TextDecoder('utf-16le').decode(u8.subarray(2));
  if (u8.length >= 2 && u8[0] === 0xfe && u8[1] === 0xff) return new TextDecoder('utf-16be').decode(u8.subarray(2));
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(u8);
  } catch {
    // 不是合法 UTF-8
  }
  try {
    return new TextDecoder('gb18030').decode(u8);
  } catch {
    return new TextDecoder('utf-8').decode(u8);
  }
}

/**
 * 一张卡片：正面（单词）、读音（假名 / 音标 / 拼音）、背面（释义）、例句、备注。除正面外都可以为空。
 * @typedef {{ front: string, reading: string, back: string, example: string, note: string }} ParsedCard
 * @typedef {{
 *   cards: ParsedCard[],
 *   format: 'json' | 'table' | 'lines' | 'qa',
 *   delimiter: string | null,
 *   duplicates: number,
 *   truncated: boolean,
 *   deckName: string,
 * }} ParseResult
 */

/**
 * @param {string} text
 * @param {{ delimiter?: string, header?: 'auto' | boolean, swap?: boolean, fileName?: string }} [options]
 * @returns {ParseResult}
 */
export function parseImport(text, options = {}) {
  const opts = { delimiter: 'auto', header: 'auto', swap: false, fileName: '', ...options };
  const src = String(text ?? '').replace(BOM_RE, '').replace(/\r\n?/g, '\n');
  const ext = (/\.([a-z0-9]+)$/i.exec(opts.fileName)?.[1] || '').toLowerCase();

  /** @type {ParseResult} */
  const result = { cards: [], format: 'lines', delimiter: null, duplicates: 0, truncated: false, deckName: '' };
  let raw = [];

  const json = ext === 'json' || /^\s*[[{]/.test(src) ? tryJson(src) : undefined;
  if (json !== undefined) {
    result.format = 'json';
    raw = cardsFromJson(json, result);
  } else {
    raw = cardsFromText(src, ext, opts, result);
  }

  const seen = new Set();
  for (const item of raw) {
    const card = normalizeCard(item, opts.swap);
    if (!card) continue;
    const key = card.front + KEY_SEP + card.back;
    if (seen.has(key)) {
      result.duplicates++;
      continue;
    }
    seen.add(key);
    if (result.cards.length >= MAX_CARDS_PER_IMPORT) {
      result.truncated = true;
      break;
    }
    result.cards.push(card);
  }
  if (!result.deckName && opts.fileName) {
    result.deckName = opts.fileName.replace(/^.*[\\/]/, '').replace(/\.[a-z0-9]+$/i, '').trim();
  }
  return result;
}

// ───────────────────────── JSON ─────────────────────────

function tryJson(src) {
  try {
    return JSON.parse(src);
  } catch {
    return undefined;
  }
}

function cardsFromJson(value, result) {
  const out = [];
  const pushItem = (item) => {
    if (item == null) return;
    if (typeof item === 'string' || typeof item === 'number') {
      out.push({ front: String(item) });
    } else if (Array.isArray(item)) {
      out.push(rowByPosition(item.map(flatten)));
    } else if (typeof item === 'object') {
      out.push(cardFromObject(item));
    }
  };

  if (Array.isArray(value)) {
    value.forEach(pushItem);
  } else if (value && typeof value === 'object') {
    if (Array.isArray(value.decks)) {
      for (const deck of value.decks) out.push(...cardsFromJson(deck, result));
      result.deckName = '';
      return out;
    }
    const listKey = ['cards', 'items', 'words', 'data', 'list', 'entries', 'notes'].find((k) => Array.isArray(value[k]));
    if (listKey) {
      const name = value.name ?? value.title ?? value.deck;
      if (typeof name === 'string' && !result.deckName) result.deckName = name.trim();
      value[listKey].forEach(pushItem);
    } else {
      // { "abandon": "放弃", ... }
      for (const [key, val] of Object.entries(value)) out.push({ front: key, back: flatten(val) });
    }
  }
  return out;
}

function cardFromObject(obj) {
  const lower = new Map(Object.keys(obj).map((k) => [k.trim().toLowerCase(), k]));
  const take = (keys) => {
    for (const k of keys) {
      const actual = lower.get(k);
      if (actual !== undefined && obj[actual] != null && obj[actual] !== '') {
        lower.delete(k);
        return flatten(obj[actual]);
      }
    }
    return '';
  };
  let front = take(FRONT_KEYS);
  const reading = take(READING_KEYS);
  // 音调只认这一个字段名：它是给程序之间传数据用的（收件箱、导出再导入），不去猜别的写法
  const accent = take(['accent']);
  const pos = take(POS_KEYS);
  let back = take(BACK_KEYS);
  const example = take(EXAMPLE_KEYS);
  let note = take(NOTE_KEYS);
  // 词性放在释义前面："v. 放弃"
  if (pos) back = back ? `${pos} ${back}` : pos;
  if (!front) {
    // 字段名认不出来：按出现顺序取前三个文本字段（序号之类的不算）
    for (const key of SKIP_KEYS) lower.delete(key);
    const rest = [...lower.values()].map((k) => flatten(obj[k])).filter(Boolean);
    front = rest.shift() || '';
    if (!back) back = rest.shift() || '';
    if (!note) note = rest.shift() || '';
  }
  return { front, reading, back, example, note, ...(accent ? { accent } : {}) };
}

function flatten(value) {
  if (value == null) return '';
  if (typeof value === 'string') return value;
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  if (Array.isArray(value)) return value.map(flatten).filter(Boolean).join('；');
  if (typeof value === 'object') return Object.values(value).map(flatten).filter(Boolean).join(' ');
  return '';
}

// ───────────────────────── 文本 ─────────────────────────

function cardsFromText(src, ext, opts, result) {
  const anki = readAnkiHeader(src);
  let body = anki.body;
  if (anki.html || HTML_RE.test(body)) body = stripHtml(body);
  body = body.replace(/\{\{c\d+::(.*?)(?:::[^}]*)?\}\}/g, '$1').replace(/\[sound:[^\]]*\]/g, '');

  const lines = body.split('\n');
  let delimiter = opts.delimiter in DELIMITER_LABELS ? opts.delimiter : 'auto';
  if (delimiter === 'auto') {
    if (anki.separator) delimiter = anki.separator;
    else if (ext === 'csv') delimiter = 'comma';
    else if (ext === 'tsv') delimiter = 'tab';
    // Excel 的表格交过来时已经是 Tab 分隔的了（只有一列的表除外）：不用再猜，格子里有好几行字时按行猜会猜错
    else if ((ext === 'xlsx' || ext === 'xlsm') && body.includes('\t')) delimiter = 'tab';
    else delimiter = detectDelimiter(lines);
  }
  result.delimiter = delimiter;

  if (delimiter === 'tab' || delimiter === 'comma' || delimiter === 'semicolon') {
    result.format = 'table';
    const char = { tab: '\t', comma: ',', semicolon: ';' }[delimiter];
    const text = delimiter === 'semicolon' ? body.replace(/；/g, ';') : body;
    return cardsFromRows(parseDelimited(text, char), opts.header, anki.dropColumns, result);
  }
  return cardsFromLines(lines, delimiter, ext, result);
}

/** Anki「导出笔记为纯文本」会在文件开头写若干行 #key:value。 */
function readAnkiHeader(src) {
  const info = { body: src, separator: null, html: false, dropColumns: new Set() };
  const lines = src.split('\n');
  let i = 0;
  for (; i < lines.length; i++) {
    const m = ANKI_HEADER_RE.exec(lines[i]);
    if (!m) break;
    const key = m[1].trim().toLowerCase();
    const value = m[2].trim();
    if (key === 'separator') {
      const map = { tab: 'tab', comma: 'comma', semicolon: 'semicolon', pipe: 'pipe', colon: 'colon', space: 'space' };
      const byChar = { '\t': 'tab', ',': 'comma', ';': 'semicolon', '|': 'pipe', ':': 'colon' };
      info.separator = map[value.toLowerCase()] || byChar[m[2]] || byChar[value] || null;
    } else if (key === 'html') {
      info.html = value.toLowerCase() === 'true';
    } else if (/ column$/.test(key)) {
      // "tags column:3"、"deck column:2" 这类元信息列不是卡片内容
      const idx = Number.parseInt(value, 10);
      if (Number.isFinite(idx)) info.dropColumns.add(idx - 1);
    }
  }
  if (i > 0) info.body = lines.slice(i).join('\n');
  return info;
}

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' };

function stripHtml(s) {
  return s
    .replace(/<(style|script)\b[\s\S]*?<\/\1\s*>/gi, '')
    .replace(/<\s*br\s*\/?>/gi, ' ')
    .replace(/<\/(?:div|p|li|tr|h[1-6])\s*>\s*(?=<)/gi, ' ')
    .replace(/<\/?[a-zA-Z][^<>]*>/g, '')
    .replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (whole, name) => {
      const key = name.toLowerCase();
      if (key in ENTITIES) return ENTITIES[key];
      if (key.startsWith('#')) {
        const code = key[1] === 'x' ? Number.parseInt(key.slice(2), 16) : Number.parseInt(key.slice(1), 10);
        if (Number.isFinite(code) && code > 0 && code <= 0x10ffff) return String.fromCodePoint(code);
      }
      return whole;
    });
}

function stripInlineMarkdown(s) {
  return s
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/\*\*(?=\S)(.*?\S)\*\*/g, '$1')
    .replace(/~~(?=\S)(.*?\S)~~/g, '$1')
    .replace(/`([^`]+)`/g, '$1');
}

/** 给一行文本分类，并去掉列表符号、引用符号等装饰。 */
function classifyLine(rawLine) {
  let text = rawLine.trim();
  if (!text) return { kind: 'blank' };
  if (TABLE_SEP_RE.test(text) && text.includes('-') && (text.includes('|') || /^-{3,}$/.test(text))) {
    return { kind: text.includes('|') ? 'tableSep' : 'blank' };
  }
  const heading = HEADING_RE.exec(text);
  if (heading) return { kind: 'heading', level: heading[1].length, text: heading[2] };
  if (text.startsWith('|') && text.indexOf('|', 1) > 0) {
    const cells = text.replace(/^\|/, '').replace(/\|$/, '').split('|').map((c) => c.trim());
    return { kind: 'table', cells };
  }
  text = text.replace(/^>\s?/, '');
  const before = text;
  text = text.replace(LIST_RE, '').replace(CHECKBOX_RE, '');
  return { kind: text === before ? 'text' : 'item', text: text.trim() };
}

function findSplit(line, delimiter) {
  if (delimiter === 'smart') {
    const m = SMART_RE.exec(line);
    return m ? { index: m[1].length, length: m[2].length } : null;
  }
  const re = SPLITTERS[delimiter];
  if (!re) return null;
  const m = re.exec(line);
  // 分隔符在行首或行尾都切不出两段
  if (!m || m.index === 0 || m.index + m[0].length >= line.length) return null;
  return { index: m.index, length: m[0].length };
}

function splitLine(line, delimiter) {
  if (delimiter === 'none') return [line];
  if (delimiter === 'pipe') return line.split(SPLITTERS.pipe).map((s) => s.trim());
  const at = findSplit(line, delimiter);
  if (!at) return [line];
  return [line.slice(0, at.index), line.slice(at.index + at.length)];
}

/**
 * 既有标题又有列表项的文档（典型的 Markdown 笔记）：列表项才是「一行一张卡片」，
 * 标题下面的普通段落是这个标题的正文。
 */
function isStructured(classified) {
  return classified.some((c) => c.kind === 'heading') && classified.some((c) => c.kind === 'item');
}

/** 从样本行里猜分隔方式：覆盖率够高的候选里，取切分位置最靠前的那个。 */
export function detectDelimiter(lines) {
  const classified = lines.map(classifyLine);
  // 结构化文档里只看列表项，不让正文段落拉低分隔符的覆盖率
  const kinds = isStructured(classified) ? ['item'] : ['item', 'text'];
  const sample = [];
  for (const c of classified) {
    if (kinds.includes(c.kind)) sample.push(c.text);
    if (sample.length >= 400) break;
  }
  if (!sample.length) return 'none';
  const total = sample.length;
  if (sample.filter((l) => l.includes('\t')).length / total >= 0.5) return 'tab';

  const stats = [];
  for (const name of ['dash', 'colon', 'equals', 'pipe', 'comma', 'smart', 'spaces']) {
    let hits = 0;
    let pos = 0;
    const counts = new Map();
    for (const line of sample) {
      const at = findSplit(line, name);
      if (!at) continue;
      hits++;
      pos += at.index;
      if (name === 'comma') {
        const n = line.split(',').length;
        counts.set(n, (counts.get(n) || 0) + 1);
      }
    }
    if (!hits) continue;
    // 逗号在句子里太常见：只有列数基本一致时才当它是 CSV
    if (name === 'comma' && Math.max(...counts.values()) / hits < 0.7) continue;
    stats.push({ name, coverage: hits / total, pos: pos / hits });
  }
  const ok = stats.filter((s) => s.coverage >= 0.6);
  if (!ok.length) return 'none';
  const best = Math.max(...ok.map((s) => s.coverage));
  const near = ok.filter((s) => s.coverage >= best - 0.25);
  near.sort((a, b) => a.pos - b.pos || b.coverage - a.coverage);
  return near[0].name;
}

function cardsFromLines(lines, delimiter, ext, result) {
  const classified = lines.map(classifyLine);
  const content = classified.filter((c) => c.kind !== 'blank' && c.kind !== 'tableSep');

  const decorated = content.filter((c) => c.kind !== 'text').length;
  const markdownLike = ext === 'md' || ext === 'markdown' || (content.length > 0 && decorated / content.length >= 0.3);
  const tidy = (s) => (markdownLike ? stripInlineMarkdown(s) : s);

  // 问答体
  const texts = content.filter((c) => c.kind === 'text' || c.kind === 'item');
  const qCount = texts.filter((c) => QA_Q_RE.test(c.text)).length;
  const aCount = texts.filter((c) => QA_A_RE.test(c.text)).length;
  if (qCount >= 1 && aCount >= 1 && (qCount + aCount) / Math.max(1, texts.length) >= 0.5) {
    result.format = 'qa';
    result.delimiter = null;
    return cardsFromQa(texts.map((c) => tidy(c.text)));
  }

  result.format = 'lines';
  const structured = isStructured(classified);
  const cards = [];
  let heading = null;
  let firstHeading = null;
  let headingCount = 0;
  let tableRows = 0;
  /** 当前这张 Markdown 表格的列映射（表头认得出来时才有） */
  let tableMap = null;

  const flushHeading = () => {
    if (!heading) return;
    const { text, body, index } = heading;
    heading = null;
    if (!body.length) return;
    const avg = body.reduce((sum, l) => sum + l.length, 0) / body.length;
    if (body.length >= 8 || (body.length >= 4 && avg <= 15)) {
      // 标题下面是一长串短行：那是清单，不是这个标题的解释
      cards.splice(index, 0, ...body.map((front) => ({ front })));
    } else {
      cards.splice(index, 0, { front: text, back: body.join('\n'), fromHeading: true });
    }
  };

  for (const c of classified) {
    if (c.kind !== 'table' && c.kind !== 'tableSep') {
      tableRows = 0;
      tableMap = null;
    }
    switch (c.kind) {
      case 'blank':
        break;
      case 'heading':
        flushHeading();
        heading = { text: tidy(c.text), body: [], index: cards.length, level: c.level };
        headingCount++;
        if (!firstHeading) firstHeading = heading;
        break;
      case 'tableSep':
        // 分隔行上面那一行是表头：它不是卡片，但能告诉我们每一列是什么
        if (tableRows === 1) {
          const headerCells = cards.pop().cells;
          tableMap = headerMap(headerCells);
        }
        break;
      case 'table': {
        tableRows++;
        const cells = c.cells.map(tidy);
        cards.push(tableMap ? rowByMap(cells, tableMap) : { ...rowByPosition(cells), cells });
        break;
      }
      default: {
        const text = tidy(c.text);
        const parts = splitLine(text, delimiter);
        // 标题下面的普通行：切不出两段的是这个标题的正文；结构化文档里一律算正文
        if (c.kind === 'text' && heading && (structured || parts.length < 2)) {
          heading.body.push(text);
        } else {
          cards.push(rowByPosition(parts));
        }
      }
    }
  }
  const firstHadBody = firstHeading ? firstHeading.body.length > 0 : false;
  flushHeading();

  // 文档开头的一级标题且自己没有正文：当作词库名
  if (firstHeading && firstHeading.level === 1 && !firstHadBody && (cards.length > 0 || headingCount > 1)) {
    result.deckName = firstHeading.text;
  }
  return cards;
}

function cardsFromQa(lines) {
  const cards = [];
  let current = null;
  let field = 'front';
  for (const line of lines) {
    if (QA_Q_RE.test(line)) {
      if (current) cards.push(current);
      current = { front: line.replace(QA_Q_RE, ''), back: '' };
      field = 'front';
    } else if (QA_A_RE.test(line) && current) {
      current.back = current.back ? `${current.back}\n${line.replace(QA_A_RE, '')}` : line.replace(QA_A_RE, '');
      field = 'back';
    } else if (current) {
      current[field] += (field === 'front' ? ' ' : '\n') + line;
    }
  }
  if (current) cards.push(current);
  return cards;
}

/** RFC 4180 风格的分隔文本解析：支持引号包裹、引号内换行、"" 转义。 */
export function parseDelimited(text, delim) {
  const parse = (useQuotes) => {
    const rows = [];
    let row = [];
    let field = '';
    let inQuotes = false;
    let fieldStart = true;
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (inQuotes) {
        if (ch === '"') {
          if (text[i + 1] === '"') {
            field += '"';
            i++;
          } else {
            inQuotes = false;
          }
        } else {
          field += ch;
        }
      } else if (useQuotes && ch === '"' && fieldStart) {
        inQuotes = true;
        fieldStart = false;
      } else if (ch === delim) {
        row.push(field);
        field = '';
        fieldStart = true;
      } else if (ch === '\n') {
        row.push(field);
        rows.push(row);
        row = [];
        field = '';
        fieldStart = true;
      } else {
        field += ch;
        if (ch !== ' ') fieldStart = false;
      }
    }
    if (field !== '' || row.length) {
      row.push(field);
      rows.push(row);
    }
    return { rows, unbalanced: inQuotes };
  };
  const first = parse(true);
  // 引号没配对（比如某行只是恰好以引号开头）：把引号当普通字符重来
  return first.unbalanced ? parse(false).rows : first.rows;
}

// 表头里认不出来的格子最多这么长；再长就是一句话，不是列名
const MAX_UNKNOWN_HEADER_CELL = 20;
const CJK_NAME_RE = new RegExp(`[${CJK}]`);

/**
 * 这一行是不是表头。是的话返回每一列对应卡片的哪个字段，不是就返回 null。
 *
 * 算表头的条件：每一格都是认识的列名；或者认识的有两个以上、而且占多数（剩下的多半是「来源」「级别」
 * 这类卡片里没有对应字段的列）。另外要排除长得像表头的内容行：同一个字段既有英文列名又有中文列名，
 * 比如 "word,单词"、"answer,答案"——那是词汇表里的一行「单词 + 翻译」，只是这两个词碰巧都是列名。
 */
function headerMap(cells) {
  const names = cells.map((cell) => String(cell ?? '').trim());
  const roles = names.map((name) => (name ? roleOf(name) : null));
  const filled = names.filter(Boolean).length;
  const known = roles.filter(Boolean).length;
  if (!known || (known < filled && !(known >= 2 && known >= filled * 0.6))) return null;
  if (names.some((name, i) => !roles[i] && [...name].length > MAX_UNKNOWN_HEADER_CELL)) return null;

  const scripts = new Map();
  for (let i = 0; i < names.length; i++) {
    const role = roles[i];
    if (!role || role === 'skip') continue;
    const script = CJK_NAME_RE.test(names[i]) ? 'cjk' : 'latin';
    if (scripts.has(role) && scripts.get(role) !== script) return null;
    scripts.set(role, script);
  }

  const map = columnMap(roles);
  // 只有备注、序号列的「表头」导不出任何卡片：那就不是表头
  return map.front.length || map.back.length ? map : null;
}

/** 这一行是不是表头（PDF 表格还原时用它找表头）。 */
export function isHeaderRow(cells) {
  return headerMap(cells) !== null;
}

/**
 * 根据每一列的字段决定怎么取值。正面 / 背面没对上的话，从没认出来的列里按顺序补；再剩下的都并进备注。
 * 正面、读音各只要一列，多出来的同类列也放进备注；释义、例句有好几列时拼在一起。
 */
function columnMap(roles) {
  const map = { front: [], reading: [], pos: [], back: [], example: [], note: [], width: roles.length };
  const unclaimed = [];
  roles.forEach((role, index) => {
    if (role === 'skip') return;
    if (role) map[role].push(index);
    else unclaimed.push(index);
  });
  if (!map.front.length && unclaimed.length) map.front.push(unclaimed.shift());
  if (!map.back.length && unclaimed.length) map.back.push(unclaimed.shift());
  map.note.push(...unclaimed, ...map.front.splice(1), ...map.reading.splice(1));
  map.note.sort((a, b) => a - b);
  return map;
}

function rowByMap(row, map) {
  const pick = (columns, joiner) => columns.map((i) => row[i]).filter(Boolean).join(joiner);
  const pos = pick(map.pos, ' ');
  const back = pick(map.back, '；');
  // 比表头多出来的格子（多半是内容里有没加引号的分隔符）也别悄悄丢掉
  const extra = row.slice(map.width);
  return {
    front: pick(map.front, ' '),
    reading: pick(map.reading, ' '),
    // 词性放在释义前面："v. 放弃"
    back: pos && back ? `${pos} ${back}` : pos || back,
    example: pick(map.example, '\n'),
    note: [...map.note.map((i) => row[i]), ...extra].filter(Boolean).join(' · '),
  };
}

/** 没有表头时按位置来：第一列正面，第二列背面，其余并进备注。 */
function rowByPosition(row) {
  return { front: row[0], back: row[1], note: row.slice(2).filter(Boolean).join(' · ') };
}

function cardsFromRows(rows, headerOpt, dropColumns, result) {
  const table = rows
    .map((row) => row.filter((_, i) => !dropColumns.has(i)).map((cell) => cell.trim()))
    .filter((row) => row.some((cell) => cell !== ''));

  // 夹在表格里的 Markdown 标题行是分组名，不是卡片；它把表格分成一段一段（Excel 的每张工作表是一段）
  const sections = [[]];
  for (const row of table) {
    const heading = row.length === 1 ? HEADING_RE.exec(row[0]) : null;
    if (!heading) {
      sections.at(-1).push(row);
      continue;
    }
    if (!result.deckName && heading[1].length === 1) result.deckName = heading[2];
    sections.push([]);
  }

  const cards = [];
  let header = null;
  let map = null;
  let first = true;
  const sameAsHeader = (row) => row.length === header.length && row.every((cell, i) => cell === header[i]);
  for (const section of sections) {
    if (!section.length) continue;
    let body = section;
    const own = headerOpt === false ? null : headerMap(section[0]);
    // 整张表的第一行：认得出是表头，或者用户说它是表头（列名认不出来就跳过它，其余的按位置来）。
    // 后面每一段的开头要是又有一行认得出来的表头，就换成按它来；没有的话接着用前面的
    if (own || (first && headerOpt === true)) {
      header = section[0];
      map = own;
      body = section.slice(1);
    }
    first = false;
    // 多页的表格（比如 PDF）每页都会重复一遍表头，一并去掉
    if (header) body = body.filter((row) => !sameAsHeader(row));
    cards.push(...body.map(map ? (row) => rowByMap(row, map) : rowByPosition));
  }
  return cards;
}

// ───────────────────────── 规整 ─────────────────────────

function limit(s, max) {
  return s.length > max ? `${s.slice(0, max - 1)}…` : s;
}

function clean(value) {
  return String(value ?? '').replace(ODD_SPACES_RE, ' ').trim();
}

function normalizeCard(item, swap) {
  const multiline = (value) => clean(value).replace(/[ \t]+/g, ' ').replace(/\n{3,}/g, '\n\n');
  let front = clean(item.front).replace(/\s+/g, ' ');
  let reading = clean(item.reading).replace(/\s+/g, ' ');
  let back = multiline(item.back);
  const example = multiline(item.example);
  const note = multiline(item.note);
  if (!front && back) {
    front = back.replace(/\s+/g, ' ');
    back = '';
  }
  if (!front) return null;

  // "abandon [əˈbændən] v. 放弃"：紧跟在单词后面的音标是读音，不是释义
  if (!reading && !item.fromHeading && /^[A-Za-z]/.test(front)) {
    const m = /^(\[[^\]]{1,60}\]|\/[^/\s][^/]{0,58}\/)\s+(\S[\s\S]*)$/.exec(back);
    if (m && IPA_RE.test(m[1]) && !/^[[/][a-z]{1,6}\.[\]/]$/i.test(m[1])) {
      reading = m[1];
      back = m[2];
    }
  }
  if (swap && back) [front, back] = [back.replace(/\s+/g, ' '), front];
  const accent = cleanAccent(item.accent);
  return {
    front: limit(front, MAX_FRONT),
    reading: limit(reading, MAX_READING),
    back: limit(back, MAX_BACK),
    example: limit(example, MAX_EXAMPLE),
    note: limit(note, MAX_NOTE),
    ...(accent ? { accent } : {}),
  };
}

// ───────────────────────── 导出 ─────────────────────────

const EXPORT_FIELDS = ['front', 'reading', 'back', 'example', 'note'];

/** 带 BOM 的 UTF-8 CSV，Excel 直接打开不会乱码；表头能被上面的导入逻辑认出来。 */
export function cardsToCsv(cards) {
  const esc = (s) => (/[",\n\r]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s);
  const rows = cards.map((c) => EXPORT_FIELDS.map((field) => esc(c[field] || '')).join(','));
  return `${BOM}${[EXPORT_FIELDS.join(','), ...rows].join('\r\n')}\r\n`;
}

export function deckToJson(name, cards) {
  return JSON.stringify(
    {
      app: 'while-reader',
      version: 1,
      name,
      // 音调只有日语词才有，有的才写出来
      cards: cards.map((c) => ({ ...Object.fromEntries(EXPORT_FIELDS.map((field) => [field, c[field] || ''])), ...(c.accent ? { accent: c.accent } : {}) })),
    },
    null,
    2,
  );
}
