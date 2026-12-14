// 生成 parse_import_json.json：拿 JS 版的 parseImport / cardsToCsv / deckToJson 跑一批 JSON 输入，记下标准答案，
// tests/parse_import.rs 拿 Rust 版的结果和它逐个比。改了 src/shared/parse-import.js 之后重新生成：
//   node crates/wr-core/tests/fixtures/gen_parse_import.mjs
// expected 为 null 的，是 JS 版不当 JSON、而是按文本去猜的输入（Rust 版只管 JSON，应该返回 None）。

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../../..');
const { parseImport, cardsToCsv, deckToJson } = await import(path.join(root, 'src/shared/parse-import.js'));

const j = (value) => JSON.stringify(value);
const long = (ch, n) => ch.repeat(n);

/** [说明, 文字, 文件名] */
const inputs = [
  ['对象数组、字段别名', '[{"word":"apple","phonetic":"ˈæpl","meaning":"苹果","example":"an apple a day","tip":"水果"}]', ''],
  ['中文字段名、数字值', '[{"问题":"1+1","答案":2}]', ''],
  ['数组的数组', '[["a","甲"],["b","乙","丙",""," 丁 "],[],[null,{"x":1}]]', ''],
  ['字符串数组', '["只有正面"]', ''],
  ['对象映射、嵌套数组', '{"apple":"苹果","pear":["梨","梨子"]}', ''],
  ['认不出的字段名', '[{"en":"cat","zh":"猫"}]', ''],
  ['词性和序号', j([{ id: 1, word: 'abandon', pos: 'v.', meaning: '放弃' }, { id: 2, jp: '生じる', cn: '产生' }]), ''],
  ['decks：词库名退回文件名', j({ name: '外层', decks: [{ name: 'A', cards: [{ front: 'a' }] }, { name: 'B', cards: ['b'] }, { foo: 'bar' }, 'str', [['c', 'C']]] }), 'dir/multi.json'],
  ['name 去空白', j({ name: '  我的  ', cards: [{ front: 'x' }] }), 'x.json'],
  ['title + items', j({ title: 'T', items: [{ term: 't' }] }), 'f.json'],
  ['deck + words', j({ deck: 'D', words: ['w'] }), 'f.json'],
  ['name 是 null 时看 title', j({ name: null, title: 'T2', data: ['d'] }), 'f.json'],
  ['name 不是字符串：不看 title，退回文件名', j({ name: 5, title: 'X', list: ['l'] }), 'g.json'],
  ['空 name 退回文件名', j({ name: '   ', entries: ['e'] }), 'C:\\dir\\sub/我的词库.JSON'],
  ['notes 列表', j({ notes: [{ question: 'q', answer: 'a' }] }), ''],
  ['cards 不是数组：当成映射', j({ cards: {}, other: 'x' }), 'm.json'],
  ['空对象', '{}', 'empty.json'],
  ['音调', j([{ front: '務める', accent: 3 }, { front: 'x', accent: '3，0' }, { front: 'y', accent: [3, 0] }, { front: 'z', accent: '1.5' }, { front: 'w', Accent: '2' }, { front: 'v', accent: ' 0 , 0 ' }]), 'a.json'],
  ['超长字段截断', j([{ front: long('x', 500), back: long('y', 5000), reading: long('r', 300), example: long('e', 1500), note: long('n', 2500) }]), ''],
  ['截断处是 emoji（整个留下）', j([{ front: `${long('a', 199)}😀b` }]), ''],
  ['空白规整', j([{ front: '  look  \u3000 forward\tto ', back: 'line1\n\n\n\nline2   x\t\ty', example: '\u00a0nbsp\u00a0', note: ' a \n\n\n b ' }]), ''],
  ['单词后面的音标是读音', j([
    { front: 'abandon', back: '[əˈbændən] v. 放弃' },
    { front: 'take', back: '/teɪk/ v. 拿' },
    { front: 'bad', back: '[v.] 放弃' },
    { front: '中文', back: '[ab] x' },
    { front: 'x', reading: 'r', back: '[ab] y' },
    { front: 'y', back: '[ab]' },
    { front: 'z', back: '[ab]\n第二行' },
    { front: 'w', back: '/a b/c/ d' },
  ]), ''],
  ['去重', j([{ front: 'a', back: '1' }, { front: 'a', back: '1' }, { front: 'a', back: '2' }, { front: ' a ', back: '1' }]), ''],
  ['只有背面', j([{ back: 'only back' }, { meaning: 'm   m' }]), ''],
  ['数字键的顺序', '[{"2":"two","1":"one","x":"ex"}]', ''],
  ['映射里的数字键', '{"10":"ten","9":"nine","b":"bee","01":"zero-one"}', ''],
  ['嵌套对象拍平', j([{ word: { a: 1, b: [2, 3] }, meaning: true }]), ''],
  ['数字', '[1, 2.5, 1e21, -0, 12345678901234567890, 1e-7, 0.000001, 123456789012345680000, -1.5e-10]', ''],
  ['布尔值和 null', '[true, null, false, "x"]', ''],
  ['顶层是字符串', '"hello"', 'a.json'],
  ['顶层是数字', '42', 'n.json'],
  ['顶层是 null', 'null', 'null.json'],
  ['CRLF', '[\r\n{"front":"a"}\r\n]', ''],
  ['BOM', '\ufeff[{"front":"a"}]', ''],
  ['开头有空白', '  \n [ "x" ]', ''],
  ['重复的键', '[{"front":"a","front":"b"}]', ''],
  ['大小写不同的键', '[{"Word":"A","word":"B"}]', ''],
  ['认不出时丢掉序号列', j([{ id: 5, no: 3, foo: 'F', bar: 'B', baz: 'Z', qux: 'Q' }]), ''],
  ['只有词性', j([{ word: 'x', pos: 'n.' }]), ''],
  ['空串、null 的字段不算', j([{ front: 'a', back: '', meaning: 'm', note: null, memo: 'mm' }]), ''],
  ['键名大写、带空白', '[{"WORD":"x"},{" Meaning ":"m","Term":"t"}]', ''],
  ['例句多行', j([{ front: 'a', example: 'l1\n\n\n\nl2' }]), ''],
  ['从对象里取不到正面、背面用剩下的', j([{ reading: 'よみ', foo: 'F', meaning: 'M', bar: 'B' }]), ''],
  ['文件名的几种写法', j(['x']), 'a.b.c.json'],
  ['文件名只有扩展名', j(['x']), '.json'],
  ['导出再导入', deckToJson('我的词库', [
    { front: 'take off', reading: '', back: '起飞, 脱下', example: '', note: '多行\n备注' },
    { front: '"引号"', reading: '', back: '', example: '', note: '' },
    { front: '見透かす', reading: 'みすかす', back: '看透，看穿', example: '相手の考えを見透かす。/看穿对方的想法。', note: '他动词', accent: '0' },
  ]), 'x.json'],
  ['不是 JSON（按文本猜）', 'hello\tworld', ''],
  ['坏 JSON（按文本猜）', '{ bad', 'bad.json'],
  ['开头不是括号的 JSON 没文件名（按文本猜）', '"just text"', ''],
];

const cases = inputs.map(([name, text, fileName]) => {
  const result = parseImport(text, { fileName });
  return { name, text, fileName, expected: result.format === 'json' ? result : null };
});

for (const sample of fs.readdirSync(path.join(root, 'assets', 'samples')).sort()) {
  const text = fs.readFileSync(path.join(root, 'assets', 'samples', sample), 'utf8');
  cases.push({ name: `示例词库 ${sample}`, sample, fileName: sample, expected: parseImport(text, { fileName: sample }) });
}

const exportCards = [
  { front: 'take off', reading: '', back: '起飞, 脱下', example: '', note: '多行\n备注' },
  { front: '"引号"', reading: 'r,', back: 'a\rb', example: '', note: '' },
  { front: '見透かす', reading: 'みすかす', back: '看透，看穿', example: 'x', note: '他动词', accent: '3,0' },
  { front: 'plain', reading: '', back: '', example: '', note: '', accent: '' },
];
const exports = {
  cards: exportCards,
  csv: cardsToCsv(exportCards),
  json: deckToJson('词库 "名"', exportCards),
  emptyCsv: cardsToCsv([]),
  emptyJson: deckToJson('', []),
};

fs.writeFileSync(path.join(here, 'parse_import_json.json'), `${JSON.stringify({ cases, exports }, null, 1)}\n`);
console.log(`${cases.length} cases`);
