import assert from 'node:assert/strict';
import { test } from 'node:test';

import { parseImport } from '../src/shared/parse-import.js';
import { fixRadicals, pdfPagesToText } from '../src/shared/pdf-table.js';

// 仿照词典 App 导出的词单 PDF 的版式来摆文字片段：
// 四列左对齐，单元格里的文字会折行（行距 13），单元格内容在行内垂直居中，行与行之间隔着留白。
const COLS = [25, 65, 130, 387];
const PITCH = 13;

/** 去掉结尾的换行再按行切开（不能用 trimEnd：最后一行可能以空单元格的 Tab 结尾） */
const linesOf = (text) => text.replace(/\n$/, '').split('\n');

const item = (str, x, y, size = 9) => ({ str, x, y, width: str.length * size, size });

/**
 * 摆一行表格。cells 的每一格是「折成几行的文字」数组；返回这一行的片段和它占用的高度。
 * 行高 = 最多的行数 × 行距 + 上下留白；每一格在行内垂直居中。
 */
function tableRow(top, cells) {
  const lines = Math.max(...cells.map((c) => c.length), 1);
  const items = [];
  cells.forEach((cell, col) => {
    const offset = ((lines - cell.length) * PITCH) / 2;
    cell.forEach((text, i) => items.push(item(text, COLS[col], top - offset - i * PITCH)));
  });
  return { items, height: lines * PITCH + 10 };
}

function page({ title, header = true, rows, pageNumber }) {
  const items = [];
  if (title) items.push(item(title, 20, 800, 10));
  let top = 774;
  if (header) {
    ['发音', '单词', '释义', '例句'].forEach((name, col) => items.push(item(name, COLS[col], top, 11)));
    // 真实的 PDF 里列与列之间还有只含空格的片段
    items.push({ str: ' ', x: 47, y: top, width: 18, size: 11 });
    top -= 24;
  }
  for (const cells of rows) {
    const row = tableRow(top, cells);
    items.push(...row.items);
    top -= row.height;
  }
  if (pageNumber) items.push(item(String(pageNumber), 553, 40, 10));
  return { items };
}

test('按表头分列、按行间空隙分行，折行的单元格拼回一段', () => {
  const { text, kind, rows } = pdfPagesToText([
    page({
      title: '词单：我的收藏',
      rows: [
        [['しょう', 'じる'], ['生じる'], ['生，长，发，长大；产生，出现产', '生原先未有的事物'], ['カビが生じる。/发霉']],
        [['いっそ', 'う'], ['一層'], ['一层；一楼；越发'], ['一層楼。/一层楼。']],
        [['こぼす'], ['零す'], ['洒，撒，泼'], ['手がすべってお茶をこぼしてしまった。/一失', '手把茶洒了。']],
        [['せんち', 'めんた', 'る'], ['センチメンタ', 'ル'], ['sentimental多情善感（的）'], ['センチメンタルな話。/感伤的话。']],
      ],
      pageNumber: 1,
    }),
  ]);
  assert.equal(kind, 'table');
  assert.equal(rows, 4);
  assert.deepEqual(linesOf(text), [
    '# 我的收藏',
    '发音\t单词\t释义\t例句',
    'しょうじる\t生じる\t生，长，发，长大；产生，出现产生原先未有的事物\tカビが生じる。/发霉',
    'いっそう\t一層\t一层；一楼；越发\t一層楼。/一层楼。',
    'こぼす\t零す\t洒，撒，泼\t手がすべってお茶をこぼしてしまった。/一失手把茶洒了。',
    'せんちめんたる\tセンチメンタル\tsentimental多情善感（的）\tセンチメンタルな話。/感伤的话。',
  ]);
});

test('多页：每页重复的表头只输出一次，页码不算一行，空着的单元格保留', () => {
  const pages = [
    page({ title: '词单：N1', rows: [[['ずし'], ['厨子'], ['橱柜；佛龛'], []]], pageNumber: 1 }),
    page({ title: '词单：N1', rows: [[['せつぞ', 'く'], ['接続'], ['连接；接续'], ['接続できない。/接不上。']]], pageNumber: 2 }),
  ];
  const { text } = pdfPagesToText(pages);
  assert.deepEqual(linesOf(text), [
    '# N1',
    '发音\t单词\t释义\t例句',
    'ずし\t厨子\t橱柜；佛龛\t',
    'せつぞく\t接続\t连接；接续\t接続できない。/接不上。',
  ]);
});

test('还原出来的文本交给导入解析，能得到完整的卡片', () => {
  const { text } = pdfPagesToText([
    page({
      title: '词单：我的收藏',
      rows: [
        [['みすか', 'す'], ['見透かす'], ['透过……看；看透，看穿'], ['目をこらして暗やみの向こうを見透かす。/睁', '大眼睛看向黑暗处。']],
        [['なび', 'げーと'], ['ナビゲート'], ['航行；领航，导航'], []],
      ],
      pageNumber: 1,
    }),
  ]);
  const r = parseImport(text, { fileName: 'export.pdf' });
  assert.equal(r.deckName, '我的收藏');
  assert.deepEqual(r.cards, [
    {
      front: '見透かす',
      reading: 'みすかす',
      back: '透过……看；看透，看穿',
      example: '目をこらして暗やみの向こうを見透かす。/睁大眼睛看向黑暗处。',
      note: '',
    },
    { front: 'ナビゲート', reading: 'なびげーと', back: '航行；领航，导航', example: '', note: '' },
  ]);
});

test('表格延续到没有表头的下一页', () => {
  const { text } = pdfPagesToText([
    page({ rows: [[['a'], ['甲'], ['一'], []]] }),
    page({ header: false, rows: [[['b'], ['乙'], ['二'], []]] }),
  ]);
  assert.deepEqual(linesOf(text), ['发音\t单词\t释义\t例句', 'a\t甲\t一\t', 'b\t乙\t二\t']);
});

test('西文折行时补空格，中日文不补', () => {
  const { text } = pdfPagesToText([page({ rows: [[['x'], ['term'], ['the quick', 'brown fox'], ['中文折', '行']]] })]);
  assert.equal(linesOf(text)[1], 'x\tterm\tthe quick brown fox\t中文折行');
});

test('表头多一列「序号」、列名是日文的词单也认得出来', () => {
  const cols = [25, 60, 110, 180, 387];
  const line = (y, cells, size = 9) => cells.map((text, i) => item(text, cols[i], y, size));
  const pages = [
    {
      items: [
        ...line(774, ['番号', '発音', '単語', '意味', '例文'], 11),
        ...line(750, ['1', 'しょうじる', '生じる', '产生', 'カビが生じる。']),
        ...line(722, ['2', 'ずし', '厨子', '橱柜', '']),
      ].filter((it) => it.str),
    },
  ];
  const { text, kind, rows } = pdfPagesToText(pages);
  assert.equal(kind, 'table');
  assert.equal(rows, 2);
  assert.deepEqual(parseImport(text, { fileName: 'list.pdf' }).cards, [
    { front: '生じる', reading: 'しょうじる', back: '产生', example: 'カビが生じる。', note: '' },
    { front: '厨子', reading: 'ずし', back: '橱柜', example: '', note: '' },
  ]);
});

test('正文里单独一行的「说明」「备注」是小标题，不会被当成表头', () => {
  const pages = [
    {
      items: [
        item('说明', 25, 780, 12),
        item('本词单收录了第一课的生词，共两个。', 25, 760),
        item('备注', 25, 730, 12),
        item('读音以课本为准。', 25, 710),
      ],
    },
  ];
  assert.equal(pdfPagesToText(pages).kind, 'lines');
});

test('没有表头的 PDF：按阅读顺序逐行输出，隔得很开的片段之间用 Tab', () => {
  const pages = [
    {
      items: [
        item('abandon', 50, 700, 10),
        item('放弃；抛弃', 220, 700, 10),
        item('ability', 50, 680, 10),
        item('能力', 220, 680, 10),
        // 同一行里挨着的两段（比如换了字体）应该连成一段
        { str: 'well-', x: 50, y: 660, width: 25, size: 10 },
        { str: 'known', x: 75, y: 660, width: 30, size: 10 },
        item('众所周知的', 220, 660, 10),
      ],
    },
  ];
  const { text, kind } = pdfPagesToText(pages);
  assert.equal(kind, 'lines');
  assert.deepEqual(linesOf(text), ['abandon\t放弃；抛弃', 'ability\t能力', 'well-known\t众所周知的']);
  assert.deepEqual(
    parseImport(text).cards.map((c) => [c.front, c.back]),
    [
      ['abandon', '放弃；抛弃'],
      ['ability', '能力'],
      ['well-known', '众所周知的'],
    ],
  );
});

test('没有文字的 PDF（扫描件）', () => {
  assert.deepEqual(pdfPagesToText([{ items: [] }, { items: [{ str: '   ', x: 0, y: 0, width: 10, size: 10 }] }]), {
    text: '',
    kind: 'empty',
    rows: 0,
  });
});

// 下面两个测试里的「部首」字符用码位来写：它们和正常的汉字长得一模一样，直接写在源码里没法分辨。
const radical = (...codePoints) => String.fromCodePoint(...codePoints);

test('PDF 里常见的「部首」码位换回正常的汉字', () => {
  // 康熙部首：⼀(2F00) ⾳(2FB3) ⽤(2F64) ⾃(2F83) ⾏(2F8F) ⽂(2F42)
  assert.equal(fixRadicals(radical(0x2f00, 0x2fb3, 0x2f64, 0x2f83, 0x2f8f, 0x2f42)), '一音用自行文');
  // 部首补充：⻓(2ED3) ⻔(2ED4) ⻢(2EE2) ⻅(2EC5) ⻉(2EC9) ⻋(2ECB) ⻛(2EDB) ⻜(2EDC) ⻥(2EE5) ⻦(2EE6) ⻰(2EF0) ⻳(2EF3)
  assert.equal(
    fixRadicals(radical(0x2ed3, 0x2ed4, 0x2ee2, 0x2ec5, 0x2ec9, 0x2ecb, 0x2edb, 0x2edc, 0x2ee5, 0x2ee6, 0x2ef0, 0x2ef3)),
    '长门马见贝车风飞鱼鸟龙龟',
  );
  assert.equal(fixRadicals('普通的文字 abc 不受影响（全角标点也不动）：'), '普通的文字 abc 不受影响（全角标点也不动）：');
});

test('一句话被拆成很多小片段（换字体、部首码位）时，表头和单元格照样能认出来', () => {
  // 仿照浏览器「打印成 PDF」的结果：「发音」被拆成两个片段，其中「音」还是部首码位
  const row = (y, cells) => cells.flatMap(([x, pieces]) => pieces.map(([dx, str]) => ({ str, x: x + dx, y, width: [...str].length * 9, size: 9 })));
  const pages = [
    {
      items: [
        ...row(787, [[45, [[0, '词单'], [18, '：'], [27, radical(0x2f83)], [36, '检'], [45, radical(0x2f64)], [54, '词单']]]]),
        ...row(756, [
          [52, [[0, '发'], [9, radical(0x2fb3)]]],
          [140, [[0, '单词']]],
          [229, [[0, '释义']]],
          [403, [[0, '例句']]],
        ]),
        { str: ' ', x: 70, y: 756, width: 70, size: 9 },
        ...row(720, [
          [52, [[0, 'しっちょう']]],
          [140, [[0, '失調']]],
          [229, [[0, '失'], [9, '调'], [18, '，很'], [36, radical(0x2ed3)]]],
          [403, [[0, '栄養失調。/营养失'], [72, '调。']]],
        ]),
      ],
    },
  ];
  const { text } = pdfPagesToText(pages);
  assert.deepEqual(linesOf(text), ['# 自检用词单', '发音\t单词\t释义\t例句', 'しっちょう\t失調\t失调，很长\t栄養失調。/营养失调。']);
});

test('明确给出的空格片段会保留成空格，单元格之间的大段填充不会', () => {
  const pages = [
    {
      items: [
        { str: '单词', x: 50, y: 700, width: 18, size: 9 },
        { str: ' ', x: 68, y: 700, width: 60, size: 9 },
        { str: '释义', x: 130, y: 700, width: 18, size: 9 },
        { str: 'gray', x: 50, y: 670, width: 18, size: 9 },
        { str: ' ', x: 68, y: 670, width: 2, size: 9 },
        { str: 'scale', x: 70, y: 670, width: 20, size: 9 },
        { str: ' ', x: 90, y: 670, width: 40, size: 9 },
        { str: '灰度', x: 130, y: 670, width: 18, size: 9 },
      ],
    },
  ];
  assert.deepEqual(linesOf(pdfPagesToText(pages).text), ['单词\t释义', 'gray scale\t灰度']);
});
