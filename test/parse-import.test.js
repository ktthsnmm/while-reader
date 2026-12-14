import assert from 'node:assert/strict';
import { test } from 'node:test';

import { cardsToCsv, deckToJson, decodeBytes, detectDelimiter, parseDelimited, parseImport } from '../src/shared/parse-import.js';

const pairs = (result) => result.cards.map((c) => [c.front, c.back]);

/** 一张完整的卡片：没给的字段都是空字符串 */
const card = (fields) => ({ front: '', reading: '', back: '', example: '', note: '', ...fields });

test('Tab 分隔', () => {
  const r = parseImport('abandon\tv. 放弃\nability\tn. 能力\n');
  assert.equal(r.delimiter, 'tab');
  assert.deepEqual(pairs(r), [['abandon', 'v. 放弃'], ['ability', 'n. 能力']]);
});

test('无分隔符的单词表：按 英文 + 词性/中文 切开', () => {
  const r = parseImport(['abandon v. 放弃, 抛弃', 'give up 放弃', 'be good at v. 擅长', 'well-known adj. 众所周知的'].join('\n'));
  assert.equal(r.delimiter, 'smart');
  assert.deepEqual(pairs(r), [
    ['abandon', 'v. 放弃, 抛弃'],
    ['give up', '放弃'],
    ['be good at', 'v. 擅长'],
    ['well-known', 'adj. 众所周知的'],
  ]);
});

test('单词后面的音标是读音，不是释义', () => {
  const r = parseImport('abandon [əˈbændən] v. 放弃\nability /əˈbɪləti/ n. 能力');
  assert.deepEqual(r.cards, [
    card({ front: 'abandon', reading: '[əˈbændən]', back: 'v. 放弃' }),
    card({ front: 'ability', reading: '/əˈbɪləti/', back: 'n. 能力' }),
  ]);
});

test('方括号里是词性或数组时不当成音标', () => {
  const r = parseImport('list\t[1, 2, 3] 是列表\nable\t[adj.] 能够的');
  assert.deepEqual(r.cards.map((c) => c.reading), ['', '']);
  assert.deepEqual(r.cards.map((c) => c.back), ['[1, 2, 3] 是列表', '[adj.] 能够的']);
});

test('中文知识点：破折号、冒号', () => {
  assert.deepEqual(pairs(parseImport('光速 — 约 3×10⁸ m/s\n勾股定理 — a² + b² = c²')), [
    ['光速', '约 3×10⁸ m/s'],
    ['勾股定理', 'a² + b² = c²'],
  ]);
  assert.deepEqual(pairs(parseImport('机会成本：放弃的选择里价值最高的那个\n幸存者偏差：只看到被筛选后留下的样本')), [
    ['机会成本', '放弃的选择里价值最高的那个'],
    ['幸存者偏差', '只看到被筛选后留下的样本'],
  ]);
  assert.deepEqual(pairs(parseImport('奥卡姆剃刀——如无必要，勿增实体')), [['奥卡姆剃刀', '如无必要，勿增实体']]);
});

test('切分位置靠前的分隔符优先', () => {
  const r = parseImport('TCP: 传输控制协议 - 可靠\nUDP: 用户数据报协议 - 不可靠');
  assert.equal(r.delimiter, 'colon');
  assert.deepEqual(pairs(r), [['TCP', '传输控制协议 - 可靠'], ['UDP', '用户数据报协议 - 不可靠']]);
});

test('网址和时间里的冒号不算分隔符', () => {
  const r = parseImport('官网 https://example.com\n开会 12:30');
  assert.equal(r.delimiter, 'none');
  assert.equal(r.cards.length, 2);
  assert.equal(r.cards[0].back, '');
});

test('CSV：引号、引号内逗号和换行、表头', () => {
  const csv = 'word,meaning,note\napple,苹果,\n"take off","起飞, 脱下","第一行\n第二行"\n"say ""hi""",打招呼,';
  const r = parseImport(csv, { fileName: 'words.csv' });
  assert.equal(r.format, 'table');
  assert.deepEqual(r.cards, [
    card({ front: 'apple', back: '苹果' }),
    card({ front: 'take off', back: '起飞, 脱下', note: '第一行\n第二行' }),
    card({ front: 'say "hi"', back: '打招呼' }),
  ]);
  assert.equal(r.deckName, 'words');
});

test('CSV 表头列顺序颠倒时按列名对应', () => {
  const r = parseImport('释义,单词\n苹果,apple\n香蕉,banana', { fileName: 'a.csv' });
  assert.deepEqual(pairs(r), [['apple', '苹果'], ['banana', '香蕉']]);
});

test('表头里的「发音 / 例句」列对应到读音和例句', () => {
  const csv = '单词,发音,释义,例句,备注\n生じる,しょうじる,产生,カビが生じる。/发霉,自动词\n一層,いっそう,更加,,';
  assert.deepEqual(parseImport(csv, { fileName: 'jp.csv' }).cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。/发霉', note: '自动词' }),
    card({ front: '一層', reading: 'いっそう', back: '更加' }),
  ]);
});

test('表头只认出一部分列时：正面、背面按顺序补，其余并进备注', () => {
  const tsv = 'word\tpinyin\t等级\t来源\nhello\tnǐ hǎo\tA1\t课本';
  assert.deepEqual(parseImport(tsv, { header: true }).cards, [card({ front: 'hello', back: 'nǐ hǎo', note: 'A1 · 课本' })]);
  // 列名全都认识时才自动当表头；这里「等级」「来源」不认识，自动模式下第一行就是普通数据
  assert.equal(parseImport(tsv).cards.length, 2);
});

test('表头带序号、词性这类额外的列：序号丢掉，词性放到释义前面', () => {
  const csv = '序号,单词,音标,词性,释义,例句\n1,abandon,/əˈbændən/,v.,放弃,abandon hope 放弃希望\n2,ability,,n.,能力,';
  assert.deepEqual(parseImport(csv, { fileName: 'cet4.csv' }).cards, [
    card({ front: 'abandon', reading: '/əˈbændən/', back: 'v. 放弃', example: 'abandon hope 放弃希望' }),
    card({ front: 'ability', back: 'n. 能力' }),
  ]);
});

test('表头里有一两列认不出来也算表头：认不出来的列进备注', () => {
  const tsv = '单词\t假名\t释义\t级别\n生じる\tしょうじる\t产生\tN2\n一層\tいっそう\t更加\tN3';
  assert.deepEqual(parseImport(tsv).cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '产生', note: 'N2' }),
    card({ front: '一層', reading: 'いっそう', back: '更加', note: 'N3' }),
  ]);
  // 第一列的列名认不出来时，它就是正面
  const byLanguage = '日语,假名,中文,例句\n生じる,しょうじる,产生,カビが生じる。';
  assert.deepEqual(parseImport(byLanguage, { fileName: 'a.csv' }).cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。' }),
  ]);
  assert.deepEqual(pairs(parseImport('英文,中文\napple,苹果', { fileName: 'a.csv' })), [['apple', '苹果']]);
});

test('日文、繁体界面导出的表头，以及带括号说明、带编号的列名', () => {
  const ja = '発音\t単語\t意味\t例文\nしょうじる\t生じる\t产生\tカビが生じる。';
  assert.deepEqual(parseImport(ja).cards, [card({ front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。' })]);

  const tw = '發音,單字,釋義,例句\nしょうじる,生じる,產生,カビが生じる。';
  assert.deepEqual(parseImport(tw, { fileName: 'a.csv' }).cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '產生', example: 'カビが生じる。' }),
  ]);

  const decorated = 'Word (JP),Reading,Meaning：,例句1,例句2\n生じる,しょうじる,产生,カビが生じる。,問題が生じた。';
  assert.deepEqual(parseImport(decorated, { fileName: 'a.csv' }).cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。\n問題が生じた。' }),
  ]);
});

test('内容行不会被误当成表头：单词和它的翻译碰巧都是列名', () => {
  // 英语词汇表里完全可能出现这样的行，而且可能就是第一行
  assert.deepEqual(pairs(parseImport('word,单词\nmeaning,意思\nanswer,答案', { fileName: 'a.csv' })), [
    ['word', '单词'],
    ['meaning', '意思'],
    ['answer', '答案'],
  ]);
  assert.deepEqual(pairs(parseImport('note\t备注\nhint\t提示')), [['note', '备注'], ['hint', '提示']]);
  assert.equal(parseImport('pronunciation,/prəˌnʌnsiˈeɪʃn/,发音\nexample,/ɪɡˈzɑːmpl/,例子', { fileName: 'a.csv' }).cards.length, 2);
  // 一格里是一整句话的也不是表头
  const long = '术语,解释,这一格是很长的一句话而不是列名因为它实在太长了\nTCP,传输控制协议,';
  assert.equal(parseImport(long, { fileName: 'a.csv' }).cards.length, 2);
  // 只有备注列的「表头」导不出卡片，不算表头
  assert.equal(parseImport('备注,笔记\n甲,乙', { fileName: 'a.csv' }).cards.length, 2);
});

test('某一行比表头多出格子时，多出来的内容进备注而不是丢掉', () => {
  // 例句里有个没加引号的逗号
  const csv = '单词,释义,例句\ntake off,起飞,The plane took off, finally.';
  assert.deepEqual(parseImport(csv, { fileName: 'a.csv' }).cards, [
    card({ front: 'take off', back: '起飞', example: 'The plane took off', note: 'finally.' }),
  ]);
});

test('JSON 对象里的词性和序号', () => {
  const json = JSON.stringify([
    { id: 1, word: 'abandon', pos: 'v.', meaning: '放弃' },
    { id: 2, jp: '生じる', cn: '产生' },
  ]);
  assert.deepEqual(pairs(parseImport(json)), [
    ['abandon', 'v. 放弃'],
    ['生じる', '产生'],
  ]);
});

test('从 PDF 还原出来的表格：开头的标题是词库名，每页重复的表头只算一次', () => {
  const tsv = [
    '# 我的日语词单',
    '发音\t单词\t释义\t例句',
    'しょうじる\t生じる\t产生\tカビが生じる。/发霉',
    '发音\t单词\t释义\t例句',
    'ずし\t厨子\t橱柜\t',
  ].join('\n');
  const r = parseImport(tsv, { fileName: 'mAzxH19lDa#1790830442159.pdf' });
  assert.equal(r.format, 'table');
  assert.equal(r.deckName, '我的日语词单');
  assert.deepEqual(r.cards, [
    card({ front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。/发霉' }),
    card({ front: '厨子', reading: 'ずし', back: '橱柜' }),
  ]);
});

test('Markdown 表格也按表头的列名对应', () => {
  const md = '| 发音 | 单词 | 释义 | 例句 |\n|---|---|---|---|\n| せつぞく | 接続 | 连接 | 接続できない。/接不上。 |';
  assert.deepEqual(parseImport(md).cards, [card({ front: '接続', reading: 'せつぞく', back: '连接', example: '接続できない。/接不上。' })]);
});

test('粘贴的简单 CSV 能自动认出逗号', () => {
  const r = parseImport('apple,苹果\nbanana,香蕉\ncherry,樱桃');
  assert.equal(r.delimiter, 'comma');
  assert.deepEqual(pairs(r), [['apple', '苹果'], ['banana', '香蕉'], ['cherry', '樱桃']]);
});

test('句子里的逗号不会被当成 CSV', () => {
  const text = [
    'Rome was not built in a day, but they were laying bricks every hour, every day',
    'Slow and steady wins the race',
    'When in Rome, do as the Romans do',
    'Easy come, easy go, they say, again and again',
  ].join('\n');
  const r = parseImport(text);
  assert.equal(r.delimiter, 'none');
  assert.equal(r.cards.length, 4);
});

test('引号不配对时把引号当普通字符', () => {
  const rows = parseDelimited('"hello\tworld\nfoo\tbar', '\t');
  assert.deepEqual(rows, [['"hello', 'world'], ['foo', 'bar']]);
});

test('Markdown 列表与编号', () => {
  const md = '# 第一章 单词\n\n- **abandon** - 放弃\n* ability - 能力\n1. able - 能够的\n2) about - 关于\n';
  const r = parseImport(md, { fileName: 'ch1.md' });
  assert.deepEqual(pairs(r), [['abandon', '放弃'], ['ability', '能力'], ['able', '能够的'], ['about', '关于']]);
  assert.equal(r.deckName, '第一章 单词');
});

test('小数开头的行不会被当成编号列表', () => {
  const r = parseImport('3.14 是圆周率的近似值\n2.718 是自然常数的近似值', { delimiter: 'none' });
  assert.deepEqual(r.cards.map((c) => c.front), ['3.14 是圆周率的近似值', '2.718 是自然常数的近似值']);
});

test('Markdown 表格：跳过表头和分隔行', () => {
  const md = '| 术语 | 解释 | 备注 |\n| --- | :---: | ---: |\n| HTTP 404 | 资源不存在 | 客户端错误 |\n| HTTP 500 | 服务器内部错误 | |\n';
  const r = parseImport(md);
  assert.deepEqual(r.cards, [
    card({ front: 'HTTP 404', back: '资源不存在', note: '客户端错误' }),
    card({ front: 'HTTP 500', back: '服务器内部错误' }),
  ]);
});

test('Markdown 标题 + 段落 = 一张卡片', () => {
  const md = [
    '# 计算机网络',
    '',
    '## TCP 三次握手',
    '客户端发送 SYN，服务端回 SYN+ACK。',
    '客户端再回 ACK。',
    '',
    '## HTTPS 默认端口',
    '443',
  ].join('\n');
  const r = parseImport(md, { fileName: 'net.md' });
  assert.deepEqual(pairs(r), [
    ['TCP 三次握手', '客户端发送 SYN，服务端回 SYN+ACK。\n客户端再回 ACK。'],
    ['HTTPS 默认端口', '443'],
  ]);
  assert.equal(r.deckName, '计算机网络');
});

test('Markdown 笔记混排：标题正文、列表项各得其所', () => {
  const md = [
    '# 计算机网络',
    '',
    '## TCP 三次握手',
    '客户端发送 SYN，服务端回 SYN+ACK，客户端再回 ACK。',
    '目的：同步双方的初始序列号。',
    '',
    '## 常见缩写',
    '- **DNS**：把域名解析成 IP 地址',
    '- **CDN**：把内容缓存到离用户近的节点',
    '- `TTL`：生存时间',
  ].join('\n');
  const r = parseImport(md);
  assert.equal(r.delimiter, 'colon');
  assert.deepEqual(pairs(r), [
    ['TCP 三次握手', '客户端发送 SYN，服务端回 SYN+ACK，客户端再回 ACK。\n目的：同步双方的初始序列号。'],
    ['DNS', '把域名解析成 IP 地址'],
    ['CDN', '把内容缓存到离用户近的节点'],
    ['TTL', '生存时间'],
  ]);
  assert.equal(r.deckName, '计算机网络');
});

test('标题下面是一串短行时，每行各算一张卡片', () => {
  const r = parseImport('# 成语\n画蛇添足\n守株待兔\n亡羊补牢\n刻舟求剑');
  assert.deepEqual(r.cards.map((c) => c.front), ['画蛇添足', '守株待兔', '亡羊补牢', '刻舟求剑']);
});

test('标题下面带分隔符的行各自成卡', () => {
  const r = parseImport('# Unit 1\nabandon v. 放弃\nability n. 能力');
  assert.deepEqual(pairs(r), [['abandon', 'v. 放弃'], ['ability', 'n. 能力']]);
});

test('问答体', () => {
  const r = parseImport('Q: 人体最大的器官是什么？\nA: 皮肤\n\n问：光速是多少\n答：约 3×10⁸ m/s\n补充一行');
  assert.equal(r.format, 'qa');
  assert.deepEqual(pairs(r), [['人体最大的器官是什么？', '皮肤'], ['光速是多少', '约 3×10⁸ m/s\n补充一行']]);
});

test('JSON：对象数组、字段别名、数组的数组、字符串数组', () => {
  assert.deepEqual(parseImport('[{"word":"apple","phonetic":"ˈæpl","meaning":"苹果","example":"an apple a day","tip":"水果"}]').cards, [
    card({ front: 'apple', reading: 'ˈæpl', back: '苹果', example: 'an apple a day', note: '水果' }),
  ]);
  assert.deepEqual(pairs(parseImport('[{"问题":"1+1","答案":2}]')), [['1+1', '2']]);
  assert.deepEqual(pairs(parseImport('[["a","甲"],["b","乙"]]')), [['a', '甲'], ['b', '乙']]);
  assert.deepEqual(pairs(parseImport('["只有正面"]')), [['只有正面', '']]);
});

test('JSON：对象映射、认不出的字段名、嵌套数组', () => {
  assert.deepEqual(pairs(parseImport('{"apple":"苹果","pear":["梨","梨子"]}')), [['apple', '苹果'], ['pear', '梨；梨子']]);
  assert.deepEqual(pairs(parseImport('[{"en":"cat","zh":"猫"}]')), [['cat', '猫']]);
});

test('本应用导出的 JSON / CSV 能原样导回', () => {
  const cards = [
    card({ front: 'take off', back: '起飞, 脱下', note: '多行\n备注' }),
    card({ front: '"引号"' }),
    card({ front: '見透かす', reading: 'みすかす', back: '看透，看穿', example: '相手の考えを見透かす。/看穿对方的想法。', note: '他动词' }),
  ];
  const fromJson = parseImport(deckToJson('我的词库', cards), { fileName: 'x.json' });
  assert.equal(fromJson.format, 'json');
  assert.equal(fromJson.deckName, '我的词库');
  assert.deepEqual(fromJson.cards, cards);
  assert.deepEqual(parseImport(cardsToCsv(cards), { fileName: 'x.csv' }).cards, cards);
});

test('Anki 导出文本：文件头、HTML、填空、标签列', () => {
  const anki = [
    '#separator:tab',
    '#html:true',
    '#tags column:3',
    'apple\t<div>苹果<br>水果</div>\ttag1 tag2',
    '{{c1::Paris}} is the capital\t<b>巴黎</b>&nbsp;是首都&amp;中心\t',
  ].join('\n');
  const r = parseImport(anki, { fileName: 'deck.txt' });
  assert.deepEqual(r.cards, [
    card({ front: 'apple', back: '苹果 水果' }),
    card({ front: 'Paris is the capital', back: '巴黎 是首都&中心' }),
  ]);
});

test('交换正反面、去重、空行', () => {
  const r = parseImport('a\t甲\n\n\na\t甲\nb\t乙\n\t\n', { swap: true });
  assert.deepEqual(pairs(r), [['甲', 'a'], ['乙', 'b']]);
  assert.equal(r.duplicates, 1);
});

test('列名前面带语言名：「英文释义」「日语例句」', () => {
  const tsv = '编号\t表达\t读音\t英文释义\t中文意思\t日语例句\t已掌握\n1\t楽勝\tらくしょう\tNo problem\t轻松搞定\t楽勝だよ。\t';
  assert.deepEqual(parseImport(tsv).cards, [card({ front: '楽勝', reading: 'らくしょう', back: 'No problem；轻松搞定', example: '楽勝だよ。' })]);
  // 单独的「英文」「中文」还是正面和背面
  assert.deepEqual(pairs(parseImport('英文,中文\napple,苹果', { fileName: 'a.csv' })), [['apple', '苹果']]);
});

test('表格被标题行分成几段时，每一段可以有自己的表头', () => {
  const tsv = ['## 惯用表达', '表达\t读音\t中文意思', '楽勝\tらくしょう\t轻松搞定', '## 一词多义', '编号\t词\t引申义\t备注', '1\t緑\t自然、草木\t常用', '## 没有表头的一段', '2\t熱い\t热情'].join('\n');
  assert.deepEqual(parseImport(tsv).cards, [
    card({ front: '楽勝', reading: 'らくしょう', back: '轻松搞定' }),
    card({ front: '緑', back: '自然、草木', note: '常用' }),
    // 这一段没有自己的表头：接着用上一段的
    card({ front: '熱い', back: '热情' }),
  ]);
  // 第一段没有表头、后面的段有：前面按位置来，后面按表头来
  assert.deepEqual(parseImport('apple\t苹果\n# 第二组\n释义\t单词\n香蕉\tbanana').cards, [card({ front: 'apple', back: '苹果' }), card({ front: 'banana', back: '香蕉' })]);
  // 勾了「第一行是表头」但列名认不出来：只跳过整张表的第一行，后面各段的第一行是内容
  const loose = '甲\t乙\na\t1\n## 第二组\nb\t2\nc\t3';
  assert.deepEqual(pairs(parseImport(loose, { header: true })), [['a', '1'], ['b', '2'], ['c', '3']]);
});

test('手动指定分隔方式', () => {
  assert.deepEqual(pairs(parseImport('a=1\nb=2', { delimiter: 'equals' })), [['a', '1'], ['b', '2']]);
  assert.deepEqual(pairs(parseImport('a;甲\nb；乙', { delimiter: 'semicolon' })), [['a', '甲'], ['b', '乙']]);
  assert.deepEqual(pairs(parseImport('hello world 你好', { delimiter: 'space' })), [['hello', 'world 你好']]);
  assert.deepEqual(pairs(parseImport('a - b', { delimiter: 'none' })), [['a - b', '']]);
  assert.deepEqual(parseImport('a | 甲 | 备注', { delimiter: 'pipe' }).cards, [card({ front: 'a', back: '甲', note: '备注' })]);
});

test('等号不会误切 == 和 =>', () => {
  assert.equal(detectDelimiter(['a == b 表示相等', 'x => y 是箭头函数']), 'none');
});

test('超长内容截断，空输入安全', () => {
  const r = parseImport(`${'x'.repeat(500)}\t${'y'.repeat(5000)}`);
  assert.equal(r.cards[0].front.length, 200);
  assert.equal(r.cards[0].back.length, 2000);
  assert.deepEqual(parseImport('').cards, []);
  assert.deepEqual(parseImport('   \n\n').cards, []);
  assert.deepEqual(parseImport(null).cards, []);
});

test('解码：UTF-8 BOM、UTF-16LE、GBK', () => {
  assert.equal(decodeBytes(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])), 'a');
  assert.equal(decodeBytes(new Uint8Array([0xff, 0xfe, 0x2d, 0x4e])), '中');
  // "中文" 的 GBK 编码
  assert.equal(decodeBytes(new Uint8Array([0xd6, 0xd0, 0xce, 0xc4])), '中文');
  assert.equal(decodeBytes(new TextEncoder().encode('中文 abc')), '中文 abc');
});
