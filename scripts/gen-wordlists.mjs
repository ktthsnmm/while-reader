// 生成内置词表 assets/wordlists/english.json 和 jlpt.json（应用本体 src-tauri/src/wordlists.rs 把它们编进去）。
//
// 来源见 scripts/wordlists/sources.mjs（ECDICT、JLPT 词表，都按固定的提交取）。JLPT 的中文释义是
// scripts/wordlists/translate-jlpt.mjs 事先通过 AI 网关翻好、存在 scripts/wordlists/jlpt-zh.json 里的。
//
// 两个文件的格式一样：
//   { "cards": [[正面, 读音, 背面, 备注], …], "lists": { "<词表>": [cards 里的下标, …] } }
// 一个词在好几个词表里时只存一份（四级的词多半也在六级、考研里）。
//
// 英语里一百多个只有专业释义的词（download：[计] 卸载），日常释义存在 scripts/wordlists/english-fix.json（fix-english.mjs 生成）。
//
// 用法：node scripts/gen-wordlists.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadEcdict, loadJlpt, needsFix } from './wordlists/sources.mjs';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const OUT_DIR = path.join(root, 'assets', 'wordlists');
const ENGLISH_TAGS = ['zk', 'gk', 'cet4', 'cet6', 'ky', 'ielts', 'toefl', 'gre'];

// ───────────────────────── 英语 ─────────────────────────

/**
 * ECDICT 的音标里「,」「.」既当次重音，也当两种读法之间的分隔（abuse：ә'bju:s.ә'bju:z）。
 * 当分隔的：后面跟空格、「'」、「-」或者在末尾；或者前后两段各有一个主重音「'」；或者后面那段是「-dәnsi」「jjә-」这种半截。
 * 分隔换成「; 」，剩下的留给 tidyPhonetic 当次重音。
 */
function splitAlternatives(p) {
  let out = '';
  let since = ''; // 上一个分隔之后的部分
  for (let i = 0; i < p.length; i++) {
    const ch = p[i];
    if (ch !== ',' && ch !== '.') {
      out += ch;
      since += ch;
      continue;
    }
    const rest = p.slice(i + 1);
    const next = rest.split(/[,.]/)[0];
    const separator =
      i > 0 &&
      (/^[\s'\-]|^$/.test(rest) || (since.includes("'") && next.includes("'")) || /-$/.test(next.trim()));
    if (separator) {
      out += '; ';
      since = '';
      i += rest.match(/^\s*/)[0].length;
    } else {
      out += ch;
      since += ch;
    }
  }
  return out;
}

/** ECDICT 的音标是金山词霸那套写法：ә（西里尔字母）当 ə，є 当 ɛ，^ 当 ɡ，\\ 当 ɜ，元音后面的 j 当 ʊ，' 当重音，: 当长音，ɒː 当 ɔː */
export function tidyPhonetic(p) {
  const s = splitAlternatives(
    p
      .trim()
      .replace(/\(\?@\)\s*/g, '')
      .replace(/^,\s+/, ','),
  )
    .replace(/\\+/g, 'ɜ')
    .replace(/\^/g, 'ɡ')
    .replace(/g/g, 'ɡ')
    .replace(/[єε]/g, 'ɛ')
    .replace(/ә/g, 'ə')
    // 「jj」是 jʊ（particularly：tikjjləli）；后面不跟元音的 j 是 ʊ（okay：әj'kei，woods：wjdz）
    .replace(/jj/g, 'jʊ')
    .replace(/j(?![aeiouəɔɑæʌɜɪʊɛː])/g, 'ʊ')
    .replace(/'+/g, "'")
    .replace(/'/g, 'ˈ')
    .replace(/[,.]/g, 'ˌ')
    .replace(/:/g, 'ː')
    .replace(/ɒː/g, 'ɔː')
    .replace(/;\s*/g, '; ')
    .replace(/^\/|\/$/g, '');
  return s ? `/${s}/` : '';
}

const POS_NAMES = { 'a.': 'adj.', 'ad.': 'adv.' };
const FORMS = '复数|过去式|过去分词|现在分词|第三人称单数|第三人称|比较级|最高级|ing形式|三单形式|变形';
/** 「（perk的复数）」这种括号说明 */
const FORM_NOTE_PAREN = new RegExp(`[(（][^()（）]*(${FORMS})[^()（）]*[)）]`, 'g');
/** 整个义项只是「far的比较级」 */
const FORM_NOTE = new RegExp(`^\\S*的(${FORMS})$`);
const MAX_SENSES = 4;
const MAX_LINES = 3;

/** 按逗号、分号切开，括号里的不切 */
function splitSenses(text) {
  const out = [];
  let depth = 0;
  let cur = '';
  for (const ch of text) {
    if ('(（[【'.includes(ch)) depth++;
    if (')）]】'.includes(ch)) depth = Math.max(0, depth - 1);
    if (depth === 0 && ',，;；'.includes(ch)) {
      if (cur.trim()) out.push(cur.trim());
      cur = '';
    } else cur += ch;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

/**
 * ECDICT 的中文释义一行一个词性，后面常跟着「[计] …」「[网络] …」「n. (Gate)人名」「…的过去式」这类行。
 * 只留正经的词性行，每个词性最多四个义项，最多三行，拼成「vt. 放弃；抛弃 n. 放任」这样一行。
 */
export function tidyTranslation(t) {
  const lines = t
    .split(/\\[rn]|\r?\n|\r/)
    .map((l) => l.trim())
    .filter(Boolean);
  const good = lines.filter(
    (l) =>
      !l.startsWith('[') &&
      // 「n. (Perks)人名；(英)珀克斯」
      !/^n\.\s*[(（][^)）]*[)）]\s*(人名|地名|姓氏)/.test(l) &&
      // 「pass的过去分词」这种只说是哪个词的变形的行（词性行里括号带的「（perk的复数）」在下面去掉）
      !/^[^.\s]*的(过去式|过去分词|现在分词|复数|第三人称|比较级|最高级)/.test(l),
  );
  // 只有「[计] 加速」「[网络] 下载」这类带标签的行：[网络] 那行多半是日常的意思，有就只用它，没有就用第一行
  const use = good.length ? good.slice(0, MAX_LINES) : [lines.find((l) => l.startsWith('[网络]')) || lines[0]];
  const parts = use.map((line) => {
    const m = line.match(/^((?:[a-z]+\.\s*(?:&|,)?\s*)+)(.*)$/);
    const pos = m ? m[1].trim().replace(/\s+/g, ' ') : '';
    const rest = (m ? m[2] : line)
      .replace(/\[[^\][]{1,6}\]\s*/g, '')
      .replace(/[[\]]/g, '')
      .replace(FORM_NOTE_PAREN, '');
    const senses = [...new Set(splitSenses(rest))]
      .filter((s) => !/人名|地名|姓氏/.test(s) && !FORM_NOTE.test(s))
      .slice(0, MAX_SENSES)
      .join('；');
    if (!senses) return '';
    return pos ? `${POS_NAMES[pos] || pos} ${senses}` : senses;
  });
  return parts.filter(Boolean).join(' ');
}

// ECDICT 里个别词的释义是别的东西混进来的，手工改正
const OVERRIDES = {
  a: 'art. 一；一个；每一',
  mills: 'n. 工厂；磨坊',
  oafishness: 'n. 愚笨；粗鲁',
};

async function buildEnglish() {
  // ECDICT 只有专业释义的那些词，用 scripts/wordlists/fix-english.mjs 补好的日常释义；AI 说「词形可能有误」的不是真词，不要
  const fixes = JSON.parse(fs.readFileSync(path.join(root, 'scripts', 'wordlists', 'english-fix.json'), 'utf8'));
  const rows = (await loadEcdict()).filter((r) => !/可能有误/.test(fixes[r.word] || ''));
  const unfixed = rows.filter((r) => needsFix(r.translation) && !fixes[r.word] && !OVERRIDES[r.word]);
  if (unfixed.length) throw new Error(`${unfixed.length} 个词只有专业释义，先跑 scripts/wordlists/fix-english.mjs：${unfixed.slice(0, 5).map((r) => r.word).join('、')}…`);
  rows.sort((a, b) => a.word.toLowerCase().localeCompare(b.word.toLowerCase()) || a.word.localeCompare(b.word));
  const cards = [];
  const lists = Object.fromEntries(ENGLISH_TAGS.map((t) => [t, []]));
  for (const row of rows) {
    const back = OVERRIDES[row.word] || (fixes[row.word] || '').replace(FORM_NOTE_PAREN, '') || tidyTranslation(row.translation);
    if (!back) continue;
    const tags = row.tag.split(/\s+/).filter((t) => lists[t]);
    if (!tags.length) continue;
    const index = cards.length;
    cards.push([row.word.trim(), tidyPhonetic(row.phonetic), back, '']);
    for (const t of tags) lists[t].push(index);
  }
  return { cards, lists };
}

// ───────────────────────── 日语 ─────────────────────────

const HAN = /\p{Script=Han}/u;

/** 写法里汉字以外的假名是不是都按顺序出现在读音里 */
function fitsReading(front, reading) {
  let at = 0;
  for (const ch of front.replace(/[\p{Script=Han}～〜()（）]/gu, '')) {
    at = reading.indexOf(ch, at);
    if (at < 0) return false;
    at += 1;
  }
  return true;
}

/** 几种读音里挑和写法对得上的那个；都对得上就要第一个 */
function bestReading(front, readings) {
  return readings.find((r) => fitsReading(front, r)) || readings[0];
}

const KANA_ONLY = /^[\p{Script=Hiragana}\p{Script=Katakana}ー～〜・／\s]+$/u;
/**
 * 原表的写法、读音里夹着说明：「しまった (かん)」（感叹词）、「けっこん (する)」、「こす (みずを～)」（用法）、
 * 「(かさを～) さす」。这些去掉；「スーパー (マーケット)」「～(て) しまう」这种可省略的部分留着，只去掉空格。
 * 几种写法（「;」「,」或空格隔开）用「／」连起来。
 */
export function tidyJapanese(s) {
  return s
    .replace(/\s*\((かん)\)/g, '')
    .replace(/([～〜])\s+/g, '$1')
    .replace(/^\([^)]*[～〜][^)]*\)\s*/, '')
    .replace(/\s*\(([^)]*)\)$/, (m, inner) => (/^[\p{Script=Katakana}ー]+$/u.test(inner) ? `(${inner})` : ''))
    .replace(/\)\s+/g, ')')
    .split(/\s*[;,、]\s*|\s+/)
    .filter(Boolean)
    .join('／');
}

/** 原表的英文释义：去掉 &nbsp;、末尾多出来的逗号 */
const tidyEnglish = (s) => s.replace(/&nbsp;/g, ' ').replace(/\s+/g, ' ').replace(/[\s,;]+$/, '').trim();

async function buildJlpt() {
  const zh = JSON.parse(fs.readFileSync(path.join(root, 'scripts', 'wordlists', 'jlpt-zh.json'), 'utf8'));
  const words = await loadJlpt();
  const cards = [];
  const lists = {};
  const missing = [];
  const seenTidy = new Set();
  for (const w of words) {
    let front = tidyJapanese(w.expr);
    let reading = tidyJapanese(w.reading);
    const hasKanji = HAN.test(front);
    // 有汉字的词要把读音标到汉字头上，写法、读音都只能有一个：
    //   读音有好几种（行く：いく／ゆく）时，挑和写法里的假名对得上的那个（お金持ち：おかねもち）；
    //   写法有好几种（足／脚）时只留第一种，别的写法补在中文释义后面
    let otherForms = [];
    if (hasKanji) {
      if (reading.includes('／')) reading = bestReading(front.split('／')[0], reading.split('／'));
      if (front.includes('／')) {
        // 写法里带的假名越多越好（堅／硬／固い：かたい → 固い），但得和读音对得上（回る、回す：まわる → 回る）
        const forms = front.split('／');
        const kanaCount = (f) => f.replace(/[\p{Script=Han}～〜()（）]/gu, '').length;
        const best = forms.filter((f) => bestReading(f, [reading]) === reading && fitsReading(f, reading)).sort((a, b) => kanaCount(b) - kanaCount(a))[0] || forms[0];
        front = best;
        otherForms = forms.filter((f) => f !== best);
      }
      // 全是汉字的名词，读音有时带着「する」（運動：うんどうする）
      if (/する$/.test(reading) && /^\p{Script=Han}+$/u.test(front)) reading = reading.slice(0, -2);
    }
    // 读音和写法一样（假名词、片假名外来语）就不标了
    if (reading === front || KANA_ONLY.test(front)) reading = '';
    // 去掉说明以后和前面的词一样了（「下品(な)」和「下品」、两级里的「はい」）
    const tidyKey = `${front}|${reading}`;
    if (seenTidy.has(tidyKey)) continue;
    seenTidy.add(tidyKey);
    const meaning = zh[w.key];
    if (!meaning) missing.push(w.key);
    (lists[w.level] ||= []).push(cards.length);
    const also = otherForms.length ? `（也写作 ${otherForms.join('、')}）` : '';
    cards.push([front, reading, meaning ? meaning + also : '', tidyEnglish(w.en)]);
  }
  if (missing.length) throw new Error(`还有 ${missing.length} 个词没有中文释义，先跑 scripts/wordlists/translate-jlpt.mjs：${missing.slice(0, 5).join('、')}…`);
  return { cards, lists };
}

// ───────────────────────── 写出 ─────────────────────────

function write(name, data) {
  // 一张卡片一行：好看 diff，也不比挤成一行大多少
  const body = [
    '{"cards":[',
    data.cards.map((c) => JSON.stringify(c)).join(',\n'),
    '],"lists":{',
    Object.entries(data.lists)
      .map(([k, v]) => `${JSON.stringify(k)}:${JSON.stringify(v)}`)
      .join(',\n'),
    '}}\n',
  ].join('\n');
  fs.mkdirSync(OUT_DIR, { recursive: true });
  fs.writeFileSync(path.join(OUT_DIR, name), body);
  const counts = Object.entries(data.lists).map(([k, v]) => `${k} ${v.length}`).join('，');
  console.log(`${name}：${data.cards.length} 个词，${(Buffer.byteLength(body) / 1024).toFixed(0)} KB（${counts}）`);
}

// 只重新生成其中一个：node scripts/gen-wordlists.mjs english（或 jlpt）
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const only = process.argv[2];
  if (!only || only === 'english') write('english.json', await buildEnglish());
  if (!only || only === 'jlpt') write('jlpt.json', await buildJlpt());
}
