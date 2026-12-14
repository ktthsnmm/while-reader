// 生成 header_rows.json：一些行交给 JS 版的 isHeaderRow（shared/parse-import.js），记下它说是不是表头。
// tests/xlsx.rs 拿 Rust 版的 is_header_row 对照。重新生成：node crates/wr-core/tests/fixtures/gen_header_rows.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { isHeaderRow } from '../../../../src/shared/parse-import.js';

const rows = [
  ['单词', '释义'],
  ['word', 'meaning'],
  ['word', '单词'],
  ['answer', '答案'],
  ['序号', '释义', '单词', '发音', '例句'],
  ['编号', '表达', '读音', '英文释义', '中文意思', '已掌握'],
  ['编号', '词', '读音', '引申义', '备注'],
  ['表达', '读音', '中文意思'],
  ['apple', '苹果'],
  ['Word (JP)', '释义：', '例句1'],
  ['Word', 'Meaning', 'Source', 'Level'],
  ['Word', 'Source', 'Level', 'Page'],
  ['No.', 'Note'],
  ['#', 'id'],
  ['日语例句', '中文翻译', '单词'],
  ['  Front ', ' Back*'],
  ['单词', '这是一句很长很长的说明文字，绝对不是列名而是一句话'],
  ['单词', '', '释义'],
  ['', ''],
  ['Kanji', 'Kana', 'English'],
  ['term', 'definition', 'example sentence', 'part of speech'],
  ['見出し語', '読み方', '意味'],
  ['单词 (英)', '释义（中）'],
  ['单词12', '释义3'],
  ['单词123', '释义'],
  ['q', 'a'],
  ['词', '词性', '释义'],
];
const out = rows.map((cells) => ({ cells, header: isHeaderRow(cells) }));
const here = path.dirname(fileURLToPath(import.meta.url));
fs.writeFileSync(path.join(here, 'header_rows.json'), `${JSON.stringify(out, null, 1)}\n`);
