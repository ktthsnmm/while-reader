import { DEFAULT_CUES } from './defaults.js';
import { IS_EN, L } from './i18n.js';
import { JA_ONLY, ZH_ONLY } from './han-sets.js';

// 朗读相关的纯逻辑：一个词库是什么语言、一张卡片该读哪些文字、用系统里的哪个语音、在线语音怎么请求。
// 真正发声在一个不显示的朗读窗口里（renderer/speech），由 main/speech.js 调度；这里不碰任何平台接口。

export const SPEECH_LANGS = [
  { code: 'auto', label: L('自动识别', 'Auto-detect') },
  { code: 'en-US', label: L('英语（美式）', 'English (US)') },
  { code: 'en-GB', label: L('英语（英式）', 'English (UK)') },
  { code: 'ja-JP', label: L('日语', 'Japanese') },
  { code: 'zh-CN', label: L('中文（普通话）', 'Chinese (Mandarin)') },
  { code: 'zh-TW', label: L('中文（台湾）', 'Chinese (Taiwan)') },
  { code: 'zh-HK', label: L('中文（粤语）', 'Chinese (Cantonese)') },
  { code: 'ko-KR', label: L('韩语', 'Korean') },
  { code: 'fr-FR', label: L('法语', 'French') },
  { code: 'de-DE', label: L('德语', 'German') },
  { code: 'es-ES', label: L('西班牙语', 'Spanish') },
  { code: 'it-IT', label: L('意大利语', 'Italian') },
  { code: 'pt-BR', label: L('葡萄牙语', 'Portuguese') },
  { code: 'ru-RU', label: L('俄语', 'Russian') },
];

export const isSpeechLang = (code) => SPEECH_LANGS.some((l) => l.code === code);
export const speechLangLabel = (code) => SPEECH_LANGS.find((l) => l.code === code)?.label ?? code;

// 码位区间用字符串里的转义来写，交给 RegExp 构造函数解释
const KANA = '\\u3040-\\u30FF\\u31F0-\\u31FF\\uFF66-\\uFF9F';
const HAN = '\\u3400-\\u9FFF\\uF900-\\uFAFF';
const HANGUL = '\\uAC00-\\uD7AF\\u1100-\\u11FF';
const KANA_RE = new RegExp(`[${KANA}]`);
const HAN_RE = new RegExp(`[${HAN}]`);
const HANGUL_RE = new RegExp(`[${HANGUL}]`);
const CYRILLIC_RE = new RegExp('[\\u0400-\\u04FF]');
const LATIN_RE = /[A-Za-z]/;
const KANA_ONLY_RE = new RegExp(`^[${KANA}\\s]+$`);
const CJK_RE = new RegExp(`[${KANA}${HAN}${HANGUL}]`);

const MAX_WORD_CHARS = 120;
const MAX_EXAMPLE_CHARS = 300;
const MAX_BACK_CHARS = 300;
// 用拉丁字母书写的语言：释义、翻译里夹着的西文词按词库的语言读，其它词库按英语读
const LATIN_LANG_RE = /^(en|fr|de|es|it|pt)/;
// 释义里的词性标记（v. n. adj. …）不读
const POS_RE = /(?<![A-Za-z])(?:n|v|vt|vi|adj|adv|prep|conj|pron|num|art|int|interj|aux|abbr|pl|det)\.\s*/g;

/**
 * 猜一个词库的正面是什么语言。
 * @param {Array<{ front: string, reading?: string }>} cards
 * @returns {string} BCP 47 语言代码
 */
export function detectLanguage(cards) {
  const counts = { ja: 0, ko: 0, zh: 0, ru: 0, latin: 0 };
  const step = Math.max(1, Math.floor(cards.length / 300));
  let total = 0;
  for (let i = 0; i < cards.length; i += step) {
    const { front, reading = '' } = cards[i];
    total++;
    if (KANA_RE.test(front) || KANA_RE.test(reading)) counts.ja++;
    else if (HANGUL_RE.test(front)) counts.ko++;
    else if (HAN_RE.test(front)) counts.zh++;
    else if (CYRILLIC_RE.test(front)) counts.ru++;
    else if (LATIN_RE.test(front)) counts.latin++;
  }
  if (!total) return 'en-US';
  // 日语里纯汉字的词很常见（失調、接続），所以只要有一部分词带假名，整个词库就按日语读
  if (counts.ja / total >= 0.15) return 'ja-JP';
  const [top, hits] = Object.entries(counts).sort((a, b) => b[1] - a[1])[0];
  if (!hits) return 'en-US';
  return { ja: 'ja-JP', ko: 'ko-KR', zh: 'zh-CN', ru: 'ru-RU', latin: 'en-US' }[top];
}

/** 这张卡片的正面用什么语言读。大多数时候就是词库的语言，个别夹杂的词条单独判断。 */
export function cardLanguage(card, deckLang) {
  const front = card.front || '';
  const hasLatin = LATIN_RE.test(front);
  // 中日韩词库里夹着的纯西文词条（混合词库、或者 "OK" 这类外来词）：用英语读比用日语语音硬读自然
  if (!CJK_RE.test(front)) return hasLatin && /^(ja|zh|ko)/.test(deckLang) ? 'en-US' : deckLang;
  // 日语词库：汉字词也按日语读，这正是需要词库级语言的原因
  if (deckLang.startsWith('ja')) return deckLang;
  if (KANA_RE.test(front)) return 'ja-JP';
  if (HANGUL_RE.test(front)) return deckLang.startsWith('ko') ? deckLang : 'ko-KR';
  // 英语词库里夹着的纯中文词条
  if (!hasLatin && !deckLang.startsWith('zh')) return 'zh-CN';
  return deckLang;
}

function tidy(text, max) {
  const s = String(text || '').replace(/\s+/g, ' ').trim();
  return s.length > max ? s.slice(0, max) : s;
}

function spokenWord(card, lang) {
  // 日语：词里有汉字、又给了假名读音时读假名，免得多音的汉字被读错（厨子＝ずし）
  if (lang.startsWith('ja') && HAN_RE.test(card.front) && card.reading && KANA_ONLY_RE.test(card.reading)) {
    return tidy(card.reading, MAX_WORD_CHARS);
  }
  return tidy(card.front, MAX_WORD_CHARS);
}

/**
 * 例句拆成原文和翻译。词典导出的例句常是「原文/译文」或「原文 译文」。
 * @returns {{ original: string, translation: string }}
 */
export function splitExample(example, lang) {
  const text = tidy(example, MAX_EXAMPLE_CHARS);
  if (!text) return { original: '', translation: '' };

  if (/^(ja|ko)/.test(lang)) {
    // 斜杠右边没有假名（谚文）的话，右边就是翻译
    const script = lang.startsWith('ja') ? KANA_RE : HANGUL_RE;
    const at = text.search(/[/／]/);
    if (at > 0 && !script.test(text.slice(at + 1))) {
      return { original: text.slice(0, at).trim(), translation: text.slice(at + 1).trim() };
    }
    return { original: text, translation: '' };
  }
  if (lang.startsWith('zh')) return { original: text, translation: '' };

  // 西文：例句后面常直接跟着中文翻译，从第一个汉字处分开
  const firstCjk = text.search(CJK_RE);
  if (firstCjk < 0) return { original: text, translation: '' };
  const head = text.slice(0, firstCjk).replace(/[\s/／—–\-:：(（[【「『"“]+$/, '');
  const tail = text
    .slice(firstCjk)
    .replace(/[\s)）\]】」』"”]+$/, '')
    .trim();
  // 前面没几个字母：整句其实是中文（没有原文）
  return /[A-Za-z]{2}/.test(head) ? { original: head, translation: tail } : { original: '', translation: text };
}

// 西文字母（含带重音的），不含乘号 × 和除号 ÷
const LATIN_LETTER_SET = '[A-Za-z\\u00C0-\\u00D6\\u00D8-\\u00F6\\u00F8-\\u024F]';
const LATIN_LETTER_RE = new RegExp(LATIN_LETTER_SET);
const LATIN_LETTERS_RE = new RegExp(LATIN_LETTER_SET, 'g');

// ───────────── 中文和日文分开读 ─────────────
// 中文释义里常夹着日语词（「动词する的尊敬语」「“タメ口”一词」），日文的解释又是汉字和假名混排，
// 只看「有没有假名」会把整句中文交给日语语音。所以先按句子定底色，再按词来分。

const ZH_ONLY_CHARS = new Set(ZH_ONLY);
const JA_ONLY_CHARS = new Set(JA_ONLY);
// 假名字母：平假名、片假名（不含「・」「゠」这样的标点）、长音、半角片假名
const KANA_LETTER_RE = new RegExp('[\\u3041-\\u309F\\u30A1-\\u30FA\\u30FC-\\u30FF\\u31F0-\\u31FF\\uFF66-\\uFF9F]');
const HIRAGANA_RE = new RegExp('[\\u3041-\\u309F]');
// 只有日文用的符号：々 〆
const JA_MARK_RE = new RegExp('[\\u3005\\u3006]');
const SENTENCE_ENDS = new Set([...'。．！？!?；;']);
const CLOSING_QUOTES = new Set([...'」』”’）)】〕］]〉》']);
const BRACKET_PAIRS = new Map('「」『』“”‘’（）()【】〔〕［］[]〈〉《》'.match(/../g).map(([open, close]) => [open, close]));

/** 一个字是什么：'hira' 平假名、'kata' 片假名、'ja' 日文专用的汉字、'zh' 简体专用的汉字、'han' 中日通用的汉字、null 不是中日文。 */
function cjkClass(ch) {
  if (KANA_LETTER_RE.test(ch)) return HIRAGANA_RE.test(ch) ? 'hira' : 'kata';
  if (JA_MARK_RE.test(ch) || JA_ONLY_CHARS.has(ch)) return 'ja';
  if (ZH_ONLY_CHARS.has(ch)) return 'zh';
  if (HAN_RE.test(ch)) return 'han';
  return null;
}

const isKana = (cls) => cls === 'hira' || cls === 'kata';

/** 第 i 个字紧跟在假名后面（中间隔着引号、括号也算）。 */
function followsKana(chars, classes, i) {
  let k = i - 1;
  while (k >= 0 && CLOSING_QUOTES.has(chars[k])) k--;
  return k >= 0 && isKana(classes[k]);
}

/**
 * 一句话的底色：'zh' 中文（里面可能夹着日语词）、'ja' 日文、null 拿不准。
 * 简体专用的字是中文最可靠的证据；平假名多、或者有日文专用的汉字，是日文。
 */
function baseLanguage(chars, classes, from, to) {
  let cjk = 0;
  let kana = 0;
  let hira = 0;
  let ja = 0;
  let zh = 0;
  for (let i = from; i < to; i++) {
    const cls = classes[i];
    if (!cls) continue;
    cjk++;
    if (isKana(cls)) {
      kana++;
      if (cls === 'hira') hira++;
    } else if (cls === 'ja') {
      ja++;
    } else if (cls === 'zh') {
      zh++;
    } else if (chars[i] === '的' && followsKana(chars, classes, i)) {
      // 「する的」「“タメ口”的」：假名后面直接跟「的」，日文里不会这样写
      zh++;
    }
  }
  if (!kana) return zh ? 'zh' : null;
  if (zh > ja && hira < cjk * 0.6) return 'zh';
  if (ja || hira >= cjk * 0.2) return 'ja';
  return zh ? 'zh' : null;
}

let wordSegmenter;

/** 按词切开（ICU 的分词，中日文混排也分得开：动词｜する｜的｜尊敬｜语）；没有分词器的环境里一个字一个词。 */
function segmentWords(text) {
  if (wordSegmenter === undefined) {
    try {
      wordSegmenter = new Intl.Segmenter('ja', { granularity: 'word' });
    } catch {
      wordSegmenter = null;
    }
  }
  return wordSegmenter ? Array.from(wordSegmenter.segment(text), (s) => s.segment) : [...text];
}

/** 分词没把假名和简体字分开的词（很少见）：逐字定，通用的汉字跟着后面的字。 */
function mixedWordLang(classes, word, i, fallback) {
  for (let k = i; k < word.to; k++) {
    const cls = classes[k];
    if (isKana(cls) || cls === 'ja') return 'ja';
    if (cls === 'zh') return 'zh';
  }
  return fallback;
}

/**
 * 每个字用哪种语音读：'ja' | 'zh'，不是中日文的字是 null。
 * 每句话先定底色（拿不准的跟着整段，整段也拿不准就当中文）。再按词定：带假名的词是日语，带简体专用字的词是中文，
 * 其余的词跟着句子的底色。中文句子里，紧挨着日语词的日文专用汉字词（カエルの｜王様）、夹在两个日语词中间的词算日语；
 * 括号、引号里带假名又没有简体字的一整段（「カエルの王子」）都算日语。
 */
function cjkLanguages(text) {
  const chars = [...text];
  const classes = chars.map(cjkClass);
  const result = new Array(chars.length).fill(null);
  if (!classes.some(Boolean)) return result;

  const overall = baseLanguage(chars, classes, 0, chars.length) ?? 'zh';
  const base = new Array(chars.length).fill(overall);
  for (let from = 0, i = 0; i <= chars.length; i++) {
    if (i < chars.length && !SENTENCE_ENDS.has(chars[i])) continue;
    base.fill(baseLanguage(chars, classes, from, i) ?? overall, from, i);
    from = i + 1;
  }

  const words = [];
  let at = 0;
  for (const segment of segmentWords(text)) {
    const word = { from: at, to: at + [...segment].length, lang: null };
    at = word.to;
    words.push(word);
    const kinds = classes.slice(word.from, word.to).filter(Boolean);
    if (!kinds.length) continue;
    const hasKana = kinds.some(isKana);
    const hasZh = kinds.includes('zh');
    const hasJa = kinds.includes('ja');
    if (hasKana && hasZh) word.lang = 'mixed';
    else if (hasKana) word.lang = 'ja';
    else if (hasZh && !hasJa) word.lang = 'zh';
    else if (base[word.from] === 'ja') word.lang = 'ja';
    else word.lang = hasJa && !hasZh ? 'ja?' : '?';
  }

  // 中文句子里待定的词看紧挨着的词（中间隔着标点、空格的不算）
  const neighbors = (k) => [words[k - 1], words[k + 1]].map((w) => (w?.lang ? w.lang : null));
  words.forEach((word, k) => {
    if (word.lang === 'ja?') word.lang = neighbors(k).includes('ja') ? 'ja' : 'zh';
  });
  words.forEach((word, k) => {
    if (word.lang === '?') word.lang = neighbors(k).every((lang) => lang === 'ja') ? 'ja' : 'zh';
  });

  for (const word of words) {
    if (!word.lang) continue;
    for (let i = word.from; i < word.to; i++) {
      if (classes[i]) result[i] = word.lang === 'mixed' ? mixedWordLang(classes, word, i, base[i]) : word.lang;
    }
  }

  // 括号、引号里带假名、又没有简体字：整段是一个日语词，里面的汉字也用日语读
  chars.forEach((ch, i) => {
    const close = BRACKET_PAIRS.get(ch);
    const end = close ? chars.indexOf(close, i + 1) : -1;
    if (end < 0) return;
    const inner = classes.slice(i + 1, end);
    if (!inner.some(isKana) || inner.includes('zh')) return;
    for (let k = i + 1; k < end; k++) if (classes[k]) result[k] = 'ja';
  });
  return result;
}

/**
 * 一段文字按语言切开，各用各的语音读：日文用日语、中文用中文（中文里夹着的日语词单独用日语）、
 * 连续的字母是西文、谚文是韩语。
 * 太短的西文片段（比如「m/s」「OK」）不单独切出来，跟着前后的文字一起读。
 * @param {string} latinLang 西文片段用什么语言读
 * @returns {Array<{ text: string, lang: string }>}
 */
export function languageRuns(text, latinLang = 'en-US') {
  const source = String(text ?? '');
  const cjk = cjkLanguages(source);
  const classify = (ch, i) => {
    if (cjk[i]) return cjk[i];
    if (HANGUL_RE.test(ch)) return 'hangul';
    if (CYRILLIC_RE.test(ch)) return 'cyrillic';
    if (LATIN_LETTER_RE.test(ch)) return 'latin';
    return 'other';
  };

  // 先按语言分段；标点、数字、空格跟着前一段（开头的跟着后一段）
  const runs = [];
  let leading = '';
  for (const [i, ch] of [...source].entries()) {
    const kind = classify(ch, i);
    const last = runs.at(-1);
    if (kind === 'other') {
      if (last) last.text += ch;
      else leading += ch;
    } else if (last && last.kind === kind) {
      last.text += ch;
    } else {
      runs.push({ kind, text: leading + ch });
      leading = '';
    }
  }

  // 太短的西文片段并进前一段；它要是打头的，就并进后一段
  const merged = [];
  let carry = '';
  for (const run of runs) {
    const letters = run.text.match(LATIN_LETTERS_RE)?.length ?? 0;
    const weak = run.kind === 'latin' && letters < 3 && runs.length > 1;
    if (weak && merged.length) {
      merged.at(-1).text += run.text;
      continue;
    }
    if (weak) {
      carry += run.text;
      continue;
    }
    merged.push({ ...run, text: carry + run.text });
    carry = '';
  }
  if (carry) merged.push({ kind: 'latin', text: carry });

  const langOf = (run) => ({ ja: 'ja-JP', zh: 'zh-CN', hangul: 'ko-KR', cyrillic: 'ru-RU' })[run.kind] ?? latinLang;
  const out = [];
  for (const run of merged) {
    const piece = { text: run.text.replace(/\s+/g, ' ').trim(), lang: langOf(run) };
    if (!piece.text) continue;
    const last = out.at(-1);
    if (last && last.lang === piece.lang) last.text = `${last.text} ${piece.text}`;
    else out.push(piece);
  }
  return out;
}

/** 释义里读出来的部分：去掉词性标记，只读弹幕上显示得下的那么长（尽量在分隔处截断）。 */
function spokenBack(back, maxChars) {
  const text = tidy(String(back || '').replace(POS_RE, ''), MAX_BACK_CHARS);
  const chars = [...text];
  if (chars.length <= maxChars) return text;
  const head = chars.slice(0, maxChars).join('');
  const cut = Math.max(...['；', ';', '，', ',', '。', '、'].map((mark) => head.lastIndexOf(mark)));
  return (cut >= head.length * 0.4 ? head.slice(0, cut) : head).trim();
}

/**
 * 一张卡片要读的内容，按顺序读：单词，（开了的话）释义、例句原文、例句翻译，最后（开了的话）把单词再读几遍。
 * 每一段都用它自己的语言读：日语词库里，单词和例句原文用日语，中文释义和翻译用中文，夹着的英文单词用英语。
 * @param {{ front: string, reading?: string, back?: string, example?: string }} card
 * @param {string} deckLang 词库的语言（BCP 47）
 * @param {{ withBack?: boolean, withExample?: boolean, withTranslation?: boolean, backChars?: number, repeatWord?: number }} [options]
 *   backChars：释义最多读多长（跟弹幕上「背面最多显示」一致）；repeatWord：全部读完之后把单词再读几遍
 * @returns {Array<{ role: 'word' | 'back' | 'example' | 'translation' | 'repeat', text: string, lang: string }>}
 */
export function speechParts(card, deckLang, { withBack = false, withExample = false, withTranslation = false, backChars = 60, repeatWord = 0 } = {}) {
  const lang = cardLanguage(card, deckLang || 'en-US');
  const latinLang = LATIN_LANG_RE.test(lang) ? lang : 'en-US';
  const parts = [];
  const word = spokenWord(card, lang);
  if (word) parts.push({ role: 'word', text: word, lang });
  if (withBack && card.back) {
    for (const run of languageRuns(spokenBack(card.back, backChars), latinLang)) parts.push({ role: 'back', ...run });
  }
  if (withExample && card.example) {
    const { original, translation } = splitExample(card.example, lang);
    if (original) parts.push({ role: 'example', text: original, lang });
    if (withTranslation && translation) {
      for (const run of languageRuns(translation, latinLang)) parts.push({ role: 'translation', ...run });
    }
  }
  // 都读完了，把单词再读几遍：听完释义和例句，回头再听一下这个词
  if (word) for (let i = 0; i < repeatWord; i++) parts.push({ role: 'repeat', text: word, lang });
  return parts;
}

// macOS 自带的一批搞怪 / 机械音色，谁也不想让它们来读单词
const ODD_VOICE_RE =
  /^(Albert|Bad News|Bahh|Bells|Boing|Bubbles|Cellos|Good News|Jester|Junior|Kathy|Organ|Ralph|Fred|Superstar|Trinoids|Whisper|Wobble|Zarvox|Eddy|Flo|Grandma|Grandpa|Reed|Rocko|Sandy|Shelley)\b/;

function voiceRank(voice) {
  if (ODD_VOICE_RE.test(voice.name)) return 0;
  if (/premium|高品质|优质/i.test(voice.name)) return 3;
  if (/enhanced|优化|增强/i.test(voice.name)) return 2;
  return 1;
}

/**
 * 从系统语音里给某种语言挑一个：先要地区完全对得上的，没有就同语种的；高音质的优先，搞怪音色垫底。
 * @param {Array<{ name: string, lang: string }>} voices
 * @param {string} lang
 */
export function pickVoice(voices, lang) {
  const norm = (code) => String(code).replace('_', '-').toLowerCase();
  const want = norm(lang);
  const base = want.split('-')[0];
  const exact = voices.filter((v) => norm(v.lang) === want);
  const pool = exact.length ? exact : voices.filter((v) => norm(v.lang).split('-')[0] === base);
  if (!pool.length) return null;
  return [...pool].sort((a, b) => voiceRank(b) - voiceRank(a))[0];
}

// ───────────────────────── 在线语音 ─────────────────────────

// 朗读语言 → 在线接口的语言参数。没列出来的直接用语种部分（'fr-FR' → 'fr'）
const ONLINE_LANGS = { 'en-US': 'en-US', 'en-GB': 'en-GB', 'zh-CN': 'zh-CN', 'zh-TW': 'zh-TW', 'zh-HK': 'yue', 'pt-BR': 'pt-BR' };

export function onlineLang(lang) {
  const code = String(lang || '').replace('_', '-');
  return ONLINE_LANGS[code] ?? (code.split('-')[0].toLowerCase() || 'en');
}

/** 在线接口一次最多收这么多字，再长会被拒绝 */
export const ONLINE_MAX_CHARS = 180;

/**
 * 太长的文字切成几段分别请求。尽量在句子之间切，其次在逗号、空格处切，实在不行才硬切。
 * @returns {string[]}
 */
export function chunkSpeechText(text, max = ONLINE_MAX_CHARS) {
  const source = String(text ?? '').replace(/\s+/g, ' ').trim();
  if (!source) return [];
  const chunks = [];
  let rest = [...source];
  while (rest.length > max) {
    const head = rest.slice(0, max).join('');
    // 从后往前找最靠后的断句处：先找句末标点，再找逗号顿号，最后找空格
    let cut = -1;
    for (const breaks of [/[.!?。！？；;]/g, /[,，、:：]/g, / /g]) {
      for (const match of head.matchAll(breaks)) cut = Math.max(cut, [...head.slice(0, match.index)].length + 1);
      if (cut >= max * 0.4) break;
      cut = -1;
    }
    if (cut < 0) cut = max;
    chunks.push(rest.slice(0, cut).join('').trim());
    rest = rest.slice(cut);
  }
  const tail = rest.join('').trim();
  if (tail) chunks.push(tail);
  return chunks.filter(Boolean);
}

// ───────────────────────── 提示语 ─────────────────────────

/** 提示语用什么语言读（中文界面下提示语是中文；英文界面下见 cueLang） */
export const CUE_LANG = 'zh-CN';
const MAX_CUES = 50;
const MAX_CUE_CHARS = 40;

/** 英文界面下的默认提示语（中文默认在 defaults.js 的 DEFAULT_CUES） */
export const DEFAULT_CUES_EN = Object.freeze([
  'Heads up.',
  'Listen up.',
  'Do you know this next word?',
  'Remember this one?',
  'Think first, then listen.',
  'Okay, look at this.',
  'Quiz time.',
  'How do you say this?',
]);

/** 当前界面语言下的默认提示语 */
export const defaultCues = () => (IS_EN ? DEFAULT_CUES_EN : DEFAULT_CUES);

/** 设置里的提示语（一行一句）→ 能用的那些句子。一句都没有的话用默认的。 */
export function cueLines(text) {
  const lines = String(text ?? '')
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => [...line].slice(0, MAX_CUE_CHARS).join(''))
    .slice(0, MAX_CUES);
  if (!lines.length) return [...defaultCues()];
  // 英文界面下，设置里还是原来的中文默认提示语（用户没改过）：换成英文的
  if (IS_EN && lines.length === DEFAULT_CUES.length && lines.every((line, i) => line === DEFAULT_CUES[i])) return [...DEFAULT_CUES_EN];
  return lines;
}

/** 提示语用什么语言读：英文界面下提示语里没有中日文字就用英语，其余照旧 */
export function cueLang(text) {
  if (!IS_EN) return CUE_LANG;
  return /[\u3040-\u30FF\u3400-\u9FFF]/.test(cueLines(text).join('')) ? CUE_LANG : 'en-US';
}

/**
 * 随机挑一句提示语；有两句以上时不和上一次重复。
 * @param {string} text 设置里的提示语
 * @param {string | null} last 上一次说的那句
 */
export function pickCue(text, last = null, random = Math.random) {
  const lines = cueLines(text);
  const choices = lines.length > 1 ? lines.filter((line) => line !== last) : lines;
  return choices[Math.floor(random() * choices.length)] ?? lines[0];
}
