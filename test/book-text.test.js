import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  decodeEntities,
  emphasisLength,
  guessBookLang,
  htmlToBlocks,
  layoutPieces,
  plainText,
  ruby,
  segmentParagraph,
  splitSentences,
  spokenText,
  textWidth,
} from '../src/shared/book-text.js';

const WIDE_SPACE = String.fromCharCode(0x3000);
const texts = (blocks) => blocks.map((block) => (block.anchor ? `#${block.anchor}` : plainText(block.text)));
/** 排版结果写成一行好比对：词首加粗的用 *…*，留空的地方是 _，注音写在括号里 */
const drawn = (pieces) =>
  pieces
    .map((piece) => (piece.gap ? '_' : '') + piece.parts.map((part) => (part.b ? `*${part.t}*` : part.t) + (part.r ? `(${part.r})` : '')).join(''))
    .join('');

test('注音：一段正文里的「底字 + 读音」，显示时留底字，朗读时换成读音', () => {
  const text = `${ruby('宵山', 'よいやま')}の夜`;
  assert.equal(plainText(text), '宵山の夜');
  assert.equal(spokenText(text), 'よいやまの夜');
  // 宽度只算看得见的字
  assert.equal(textWidth(text), 4);
  assert.equal(textWidth('abcd，'), 3);
  assert.equal(ruby('字', ''), '字');
});

test('XHTML → 段落：块级标签分段，标题标出来，样式和脚注记号不要', () => {
  // 中文、日文书常用全角空格缩进、隔开章号和章名：这里用 WIDE_SPACE 写明，免得源码里藏着看不见的字符
  const blocks = htmlToBlocks(`<html><head><title>不要</title><style>p { color: red }</style></head><body>
    <h2>第一章${WIDE_SPACE}出发</h2>
    <p>${WIDE_SPACE}${WIDE_SPACE}这是<b>第一</b>段，&amp;符号&#8212;&mdash;。<sup>[1]</sup><sup>2</sup></p>
    <p>第二段<br/>换了一行&nbsp;</p>
    <div>嵌套的<div>里面的</div>外面的</div>
    <script>alert(1)</script><!-- 注释 -->
    <ul><li>一</li><li>二</li></ul>
  </body></html>`);
  assert.deepEqual(blocks[0], { text: '第一章 出发', head: true });
  assert.deepEqual(texts(blocks).slice(1), ['这是第一段，&符号——。', '第二段', '换了一行', '嵌套的', '里面的', '外面的', '一', '二']);
  assert.ok(blocks.slice(1).every((block) => !block.head));
});

test('XHTML → 段落：源文件里的折行，中日文直接接上，西文留一个空格', () => {
  const blocks = htmlToBlocks('<p>这是一段\n   折了行的中文，\n and some English\n words here.</p>');
  assert.deepEqual(texts(blocks), ['这是一段折了行的中文， and some English words here.']);
});

test('XHTML → 段落：日语书的注音留在正文里，括号（rp）不要', () => {
  const [block] = htmlToBlocks(
    '<p><ruby>宵山<rt>よいやま</rt></ruby>の<ruby>万<rt>まん</rt>華<rt>げ</rt>鏡<rt>きょう</rt></ruby>を<ruby><rb>覗</rb><rp>(</rp><rt>のぞ</rt><rp>)</rp></ruby>く。</p>',
  );
  assert.equal(plainText(block.text), '宵山の万華鏡を覗く。');
  assert.equal(spokenText(block.text), 'よいやまのまんげきょうをのぞく。');
});

test('XHTML → 段落：目录指到的位置放一个记号', () => {
  const blocks = htmlToBlocks('<p>前言</p><h1 id="c1">第一章</h1><p>正文</p><p id="other">不相干的 id</p>', { anchors: new Set(['c1']) });
  assert.deepEqual(texts(blocks), ['前言', '#c1', '第一章', '正文', '不相干的 id']);
});

test('命名字符和数字字符', () => {
  assert.equal(decodeEntities('caf&eacute; &lt;b&gt; &#x4E2D;&#25991; &hellip; &unknown; &amp;amp;'), 'café <b> 中文 … &unknown; &amp;');
});

test('分句：中文、日文按句末标点，右引号留在前一句', () => {
  assert.deepEqual(splitSentences('他说：“你好。”然后走了……真的吗？是的！“好吧，”她说，“我们走。”第二天；他又来了。'), [
    '他说：“你好。”',
    '然后走了……',
    '真的吗？',
    '是的！',
    '“好吧，”她说，“我们走。”',
    '第二天；他又来了。',
  ]);
  assert.deepEqual(splitSentences('吾輩は猫である。名前はまだ無い。「どこで生れたか」とんと見当がつかぬ。'), [
    '吾輩は猫である。',
    '名前はまだ無い。',
    '「どこで生れたか」とんと見当がつかぬ。',
  ]);
});

test('分句：英文的缩写、人名缩写、小数点不算句子结束', () => {
  assert.deepEqual(
    splitSentences('Mr. Smith went to Washington. He said, "Hello there." Then he left... J. K. Rowling wrote it. It cost $3.50 at approx. 5 p.m. yesterday. Done'),
    ['Mr. Smith went to Washington.', 'He said, "Hello there."', 'Then he left...', 'J. K. Rowling wrote it.', 'It cost $3.50 at approx. 5 p.m. yesterday.', 'Done'],
  );
});

test('分句：注音不会被拆开', () => {
  const text = `${ruby('今日', 'きょう')}は${ruby('晴', 'は')}れ。${ruby('明日', 'あした')}は雨。`;
  const sentences = splitSentences(text);
  assert.deepEqual(sentences.map(plainText), ['今日は晴れ。', '明日は雨。']);
  assert.deepEqual(sentences.map(spokenText), ['きょうははれ。', 'あしたは雨。']);
});

test('切成一条一条：碎句并到旁边，长句在逗号处拆开，每条都不超过上限', () => {
  const segments = segmentParagraph(
    '嗯。他……他来了。这是一句非常非常长的话，里面有很多逗号，为的是看看它会不会在合适的地方被拆开，而不是从中间硬生生地断掉，那样读起来就太难受了。',
    20,
  );
  assert.deepEqual(segments, [
    '嗯。他……他来了。',
    '这是一句非常非常长的话，',
    '里面有很多逗号，',
    '为的是看看它会不会在合适的地方被拆开，',
    '而不是从中间硬生生地断掉，',
    '那样读起来就太难受了。',
  ]);
  assert.ok(segments.every((segment) => textWidth(segment) <= 20));
  // 拆开再接起来还是原文
  assert.equal(segments.join(''), '嗯。他……他来了。这是一句非常非常长的话，里面有很多逗号，为的是看看它会不会在合适的地方被拆开，而不是从中间硬生生地断掉，那样读起来就太难受了。');
});

test('切成一条一条：只超出一点点的句子不拆', () => {
  const sentence = 'そうやって人間の日常生活や年中行事にどこまでも相乗りして遊ぶのが、';
  assert.deepEqual(segmentParagraph(sentence, 32, 'ja-JP'), [sentence]);
});

test('切成一条一条：没有逗号的长句，西文在空格处断，中日文在词和词之间断，各段差不多长', () => {
  const english = segmentParagraph(
    'The quick brown fox jumps over the lazy dog and keeps running through the forest until it finally reaches the river where it stops to drink.',
    20,
    'en-US',
  );
  assert.deepEqual(english, ['The quick brown fox jumps over the', 'lazy dog and keeps running through', 'the forest until it finally reaches', 'the river where it stops to drink.']);

  const chinese = segmentParagraph('这是一句完全没有任何标点符号的超级长的句子它一直写一直写一直写就是不肯停下来看看到底会被怎么切开才好呢', 16);
  assert.equal(chinese.length, 4);
  assert.ok(chinese.every((segment) => textWidth(segment) >= 10 && textWidth(segment) <= 17), JSON.stringify(chinese));
  // 不会把「标点符号」这样的词从中间切开
  assert.ok(chinese[0].endsWith('标点符号'), chinese[0]);

  // 日语：不在助词前面断
  const japanese = segmentParagraph('そうやって人間の日常生活や年中行事にどこまでも相乗りして遊ぶのがどうやら我々の性分なのである', 16, 'ja-JP');
  assert.ok(japanese.length >= 3);
  assert.ok(japanese.every((segment) => !/^[はがをにでとものへ]/.test(segment)), JSON.stringify(japanese));
});

test('排版：中文分词，词首加粗，词和词之间可以留空', () => {
  assert.equal(drawn(layoutPieces('我们今天去看书，Reading is fun。', 'zh-CN', { emphasis: true })), '*我*们_*今*天_去_*看*书，*Rea*ding *i*s *fu*n。');
  // 不加粗的时候一个词就是一截文字
  assert.equal(drawn(layoutPieces('我们今天去看书。', 'zh-CN')), '我们_今天_去_看书。');
  const pieces = layoutPieces('我们，Hello', 'zh-CN');
  assert.deepEqual(
    pieces.map(({ word, cjk }) => [word, cjk]),
    [
      [true, true],
      [false, false],
      [true, false],
    ],
  );
});

test('排版：日语的助词跟着前面的词，注音留在词里', () => {
  const text = `${ruby('宵山', 'よいやま')}の${ruby('万', 'まん')}${ruby('華', 'げ')}${ruby('鏡', 'きょう')}を${ruby('覗', 'のぞ')}く。名前はまだ無いのです。`;
  assert.equal(drawn(layoutPieces(text, 'ja-JP')), '宵山(よいやま)の_万(まん)華(げ)鏡(きょう)を_覗(のぞ)く。名前は_まだ_無いのです。');
  // 加粗碰上注音：整组一起加粗
  assert.equal(drawn(layoutPieces(`${ruby('宵山', 'よいやま')}の`, 'ja-JP', { emphasis: true })), '*宵山*(よいやま)の');
});

test('词首加粗几个字', () => {
  assert.deepEqual(['a', 'is', 'fun', 'read', 'reading', 'international'].map(emphasisLength), [1, 1, 2, 2, 3, 6]);
  assert.deepEqual(['去', '我们', '图书馆'].map(emphasisLength), [0, 1, 1]);
});

test('书的语言：正文是什么文字说了算，书里写的语言只在对得上时才信', () => {
  // 转换工具随手填的 en
  assert.equal(guessBookLang(['这是一本中文书。', '第二段也是中文。'], 'en'), 'zh-CN');
  assert.equal(guessBookLang(['繁體中文的書。'], 'zh-TW'), 'zh-TW');
  assert.equal(guessBookLang(['吾輩は猫である。'], 'ja'), 'ja-JP');
  assert.equal(guessBookLang(['Bonjour le monde.'], 'fr'), 'fr-FR');
  assert.equal(guessBookLang(['Colour and flavour.'], 'en-GB'), 'en-GB');
  assert.equal(guessBookLang(['Plain English text.'], ''), 'en-US');
});
