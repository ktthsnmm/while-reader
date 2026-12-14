import assert from 'node:assert/strict';
import { test } from 'node:test';

import { DEFAULT_CUES, DEFAULT_SETTINGS, sanitizeSettings } from '../src/shared/defaults.js';
import { JA_ONLY, ZH_ONLY } from '../src/shared/han-sets.js';
import {
  CUE_LANG,
  ONLINE_MAX_CHARS,
  cardLanguage,
  chunkSpeechText,
  cueLines,
  detectLanguage,
  isSpeechLang,
  languageRuns,
  onlineLang,
  pickCue,
  pickVoice,
  speechParts,
  splitExample,
} from '../src/shared/speech.js';

const fronts = (...list) => list.map((front) => ({ front }));

test('词库语言：日语词库里纯汉字的词很多，只要一部分带假名就按日语', () => {
  const japanese = [
    { front: '失調', reading: 'しっちょう' },
    { front: '接続', reading: 'せつぞく' },
    { front: '厨子' },
    { front: '一層' },
    { front: 'ストレス' },
    { front: '見透かす' },
  ];
  assert.equal(detectLanguage(japanese), 'ja-JP');
  // 正面全是汉字、但读音栏是假名：也是日语
  assert.equal(detectLanguage([{ front: '失調', reading: 'しっちょう' }, { front: '接続', reading: 'せつぞく' }]), 'ja-JP');
});

test('词库语言：英语、中文、韩语、俄语、空词库', () => {
  assert.equal(detectLanguage(fronts('abandon', 'ability', 'give up')), 'en-US');
  assert.equal(detectLanguage(fronts('机会成本', '幸存者偏差', 'TCP 三次握手', 'HTTP 404')), 'zh-CN');
  assert.equal(detectLanguage(fronts('안녕하세요', '감사합니다')), 'ko-KR');
  assert.equal(detectLanguage(fronts('привет', 'спасибо')), 'ru-RU');
  assert.equal(detectLanguage([]), 'en-US');
  assert.equal(detectLanguage(fronts('123', '…')), 'en-US');
});

test('单张卡片的语言：跟着词库走，个别夹杂的词条单独判断', () => {
  assert.equal(cardLanguage({ front: '厨子' }, 'ja-JP'), 'ja-JP');
  assert.equal(cardLanguage({ front: 'OK' }, 'ja-JP'), 'en-US');
  assert.equal(cardLanguage({ front: 'abandon' }, 'ja-JP'), 'en-US');
  assert.equal(cardLanguage({ front: 'Tシャツ' }, 'ja-JP'), 'ja-JP');
  assert.equal(cardLanguage({ front: '123' }, 'ja-JP'), 'ja-JP');
  assert.equal(cardLanguage({ front: 'abandon' }, 'en-GB'), 'en-GB');
  assert.equal(cardLanguage({ front: '放弃' }, 'en-US'), 'zh-CN');
  assert.equal(cardLanguage({ front: 'HTTP 404 / 500' }, 'zh-CN'), 'en-US');
  assert.equal(cardLanguage({ front: 'TCP 三次握手' }, 'zh-CN'), 'zh-CN');
  assert.equal(cardLanguage({ front: 'ありがとう' }, 'en-US'), 'ja-JP');
  assert.equal(cardLanguage({ front: 'bonjour' }, 'fr-FR'), 'fr-FR');
});

test('日语：有汉字又有假名读音时读假名，纯假名的词直接读', () => {
  assert.deepEqual(speechParts({ front: '厨子', reading: 'ずし' }, 'ja-JP'), [{ role: 'word', text: 'ずし', lang: 'ja-JP' }]);
  assert.deepEqual(speechParts({ front: '見透かす', reading: 'みすかす' }, 'ja-JP'), [{ role: 'word', text: 'みすかす', lang: 'ja-JP' }]);
  assert.deepEqual(speechParts({ front: 'ストレス', reading: 'すとれす' }, 'ja-JP'), [{ role: 'word', text: 'ストレス', lang: 'ja-JP' }]);
  assert.deepEqual(speechParts({ front: '失調' }, 'ja-JP'), [{ role: 'word', text: '失調', lang: 'ja-JP' }]);
  // 读音栏不是假名（比如写了罗马字）：读正面
  assert.deepEqual(speechParts({ front: '失調', reading: 'shicchou' }, 'ja-JP'), [{ role: 'word', text: '失調', lang: 'ja-JP' }]);
});

test('英语：音标不读，只读单词', () => {
  assert.deepEqual(speechParts({ front: 'abandon', reading: '[əˈbændən]' }, 'en-US'), [{ role: 'word', text: 'abandon', lang: 'en-US' }]);
});

test('例句只读原文，不读后面的翻译', () => {
  const ja = (example) => speechParts({ front: 'こそ', example }, 'ja-JP', { withExample: true })[1]?.text;
  assert.equal(ja('カビが生じる。/发霉'), 'カビが生じる。');
  assert.equal(ja('一層楼。/一层楼。'), '一層楼。');
  assert.equal(ja('作業マニュアル／操作指南。'), '作業マニュアル');
  assert.equal(ja('ことしこそがんばるぞ'), 'ことしこそがんばるぞ');
  // 斜杠两边都是日语：不是「原文/译文」，整句读
  assert.equal(ja('行く/行かない、どちらでもいい'), '行く/行かない、どちらでもいい');

  const en = (example) => speechParts({ front: 'abandon', example }, 'en-US', { withExample: true })[1]?.text;
  assert.equal(en('abandon hope 放弃希望'), 'abandon hope');
  assert.equal(en('He gave up smoking. / 他戒烟了。'), 'He gave up smoking.');
  assert.equal(en('He gave up smoking.（他戒烟了。）'), 'He gave up smoking.');
  assert.equal(en('and/or is common in contracts'), 'and/or is common in contracts');
  // 例句整个是中文：英语语音读不了，跳过
  assert.equal(en('放弃希望'), undefined);

  assert.equal(speechParts({ front: '机会成本', example: '时间也有机会成本。' }, 'zh-CN', { withExample: true })[1].text, '时间也有机会成本。');
});

test('不开「连例句一起读」时只有单词', () => {
  assert.deepEqual(speechParts({ front: 'abandon', example: 'abandon hope' }, 'en-US'), [{ role: 'word', text: 'abandon', lang: 'en-US' }]);
  assert.deepEqual(speechParts({ front: '' }, 'en-US'), []);
});

test('每一段都标着是单词还是例句：自动朗读时两段是分开读的（各自出现了才读）', () => {
  assert.deepEqual(speechParts({ front: '厨子', reading: 'ずし', example: '厨子を開ける。/打开橱柜。' }, 'ja-JP', { withExample: true }), [
    { role: 'word', text: 'ずし', lang: 'ja-JP' },
    { role: 'example', text: '厨子を開ける。', lang: 'ja-JP' },
  ]);
});

test('挑语音：地区对得上的优先，搞怪音色垫底，没有就同语种，都没有返回 null', () => {
  const voices = [
    { name: 'Albert', lang: 'en-US' },
    { name: 'Bad News', lang: 'en-US' },
    { name: 'Eddy (英语（美国）)', lang: 'en-US' },
    { name: 'Samantha', lang: 'en-US' },
    { name: 'Daniel', lang: 'en-GB' },
    { name: 'Eddy (日语（日本）)', lang: 'ja-JP' },
    { name: 'Kyoko', lang: 'ja-JP' },
    { name: '婷婷', lang: 'zh_CN' },
    { name: 'Grandma (德语（德国）)', lang: 'de-DE' },
  ];
  assert.equal(pickVoice(voices, 'en-US').name, 'Samantha');
  assert.equal(pickVoice(voices, 'en-GB').name, 'Daniel');
  assert.equal(pickVoice(voices, 'ja-JP').name, 'Kyoko');
  assert.equal(pickVoice(voices, 'zh-CN').name, '婷婷');
  // 没有澳大利亚英语：退而求其次用别的英语语音，但不挑搞怪的
  assert.equal(pickVoice(voices, 'en-AU').name, 'Samantha');
  // 只有搞怪音色时也总比读不出来强
  assert.equal(pickVoice(voices, 'de-DE').name, 'Grandma (德语（德国）)');
  assert.equal(pickVoice(voices, 'ko-KR'), null);
  assert.equal(pickVoice([], 'en-US'), null);
});

test('挑语音：装了高音质版本就用高音质的', () => {
  const voices = [
    { name: 'Kyoko', lang: 'ja-JP' },
    { name: 'Kyoko (Enhanced)', lang: 'ja-JP' },
    { name: 'Otoya (Premium)', lang: 'ja-JP' },
  ];
  assert.equal(pickVoice(voices, 'ja-JP').name, 'Otoya (Premium)');
  assert.equal(pickVoice(voices.slice(0, 2), 'ja-JP').name, 'Kyoko (Enhanced)');
});

test('语言代码校验', () => {
  assert.ok(isSpeechLang('auto') && isSpeechLang('ja-JP'));
  assert.ok(!isSpeechLang('xx-XX') && !isSpeechLang(undefined) && !isSpeechLang(''));
});

test('朗读相关的设置：默认都关着，数值夹到合法范围', () => {
  const d = sanitizeSettings({});
  assert.equal(d.speakOnAppear, false);
  assert.equal(d.speakOnHover, false);
  assert.equal(d.showReading, true);
  assert.equal(d.showExample, true);
  const s = sanitizeSettings({ speakOnAppear: true, speakOnHover: 'yes', speakRate: 9, speakVolume: -3, showExample: false });
  assert.equal(s.speakOnAppear, true);
  assert.equal(s.speakOnHover, DEFAULT_SETTINGS.speakOnHover);
  assert.equal(s.speakRate, 1.5);
  assert.equal(s.speakVolume, 0);
  assert.equal(s.showExample, false);
  assert.equal(sanitizeSettings({ speakRate: 0.87 }).speakRate, 0.85);
});

test('在线语音：朗读语言对应到接口的语言参数', () => {
  assert.equal(onlineLang('ja-JP'), 'ja');
  assert.equal(onlineLang('ko-KR'), 'ko');
  assert.equal(onlineLang('fr-FR'), 'fr');
  // 英语、中文、葡萄牙语分地区
  assert.equal(onlineLang('en-US'), 'en-US');
  assert.equal(onlineLang('en-GB'), 'en-GB');
  assert.equal(onlineLang('zh-CN'), 'zh-CN');
  assert.equal(onlineLang('zh-TW'), 'zh-TW');
  assert.equal(onlineLang('pt-BR'), 'pt-BR');
  // 粤语在接口里有自己的代码
  assert.equal(onlineLang('zh-HK'), 'yue');
  assert.equal(onlineLang('ja_JP'), 'ja');
  assert.equal(onlineLang(''), 'en');
});

test('在线语音：太长的文字在句子之间切开，每段都不超过接口的上限', () => {
  assert.deepEqual(chunkSpeechText('カビが生じる。'), ['カビが生じる。']);
  assert.deepEqual(chunkSpeechText('  多余的   空白\n压成一个  '), ['多余的 空白 压成一个']);
  assert.deepEqual(chunkSpeechText(''), []);

  const japanese = 'これは長い文章です。'.repeat(26);
  const pieces = chunkSpeechText(japanese);
  assert.ok(pieces.length >= 2);
  assert.ok(pieces.every((piece) => [...piece].length <= ONLINE_MAX_CHARS));
  // 切在句号后面，内容一个字不少
  assert.ok(pieces.every((piece) => piece.endsWith('。')));
  assert.equal(pieces.join(''), japanese);

  const english = 'This is a fairly long English sentence for testing, with commas, and more words to follow here. '.repeat(4).trim();
  const parts = chunkSpeechText(english);
  assert.ok(parts.every((part) => part.length <= ONLINE_MAX_CHARS && part.endsWith('.')));
  assert.equal(parts.join(' '), english);

  // 没有任何标点可切时硬切
  assert.deepEqual(chunkSpeechText('あ'.repeat(400)).map((piece) => [...piece].length), [180, 180, 40]);
  // 没有句号但有逗号：在逗号后面切
  const commas = '一二三四五六七八九，'.repeat(30);
  assert.ok(chunkSpeechText(commas).every((piece) => piece.endsWith('，') && [...piece].length <= ONLINE_MAX_CHARS));
});

test('「语音」这项设置：默认用系统语音，在线语音要自己打开', () => {
  assert.equal(DEFAULT_SETTINGS.voiceEngine, 'system');
  assert.equal(sanitizeSettings({ voiceEngine: 'online' }).voiceEngine, 'online');
  assert.equal(sanitizeSettings({ voiceEngine: 'cloud' }).voiceEngine, 'system');
});

test('提示语：一行一句，去掉空行和首尾空白；一句都没有就用默认的', () => {
  assert.deepEqual(cueLines(' 注意咯。 \n\n  听好咯。\n'), ['注意咯。', '听好咯。']);
  assert.deepEqual(cueLines(''), [...DEFAULT_CUES]);
  assert.deepEqual(cueLines('   \n  '), [...DEFAULT_CUES]);
  // 太长的一句截断
  assert.equal([...cueLines('长'.repeat(100))[0]].length, 40);
  assert.equal(CUE_LANG, 'zh-CN');
});

test('提示语：随机挑一句，不和上一次重复', () => {
  const text = '一\n二\n三';
  for (let i = 0; i < 20; i++) assert.notEqual(pickCue(text, '二', Math.random), '二');
  assert.equal(pickCue(text, null, () => 0), '一');
  assert.equal(pickCue(text, '一', () => 0), '二');
  // 只有一句时只能重复
  assert.equal(pickCue('只有这一句', '只有这一句'), '只有这一句');
});

test('「读之前先提示一句」默认关着，提示语默认是那几句', () => {
  assert.equal(DEFAULT_SETTINGS.speakCue, false);
  assert.equal(DEFAULT_SETTINGS.cueText, DEFAULT_CUES.join('\n'));
  assert.equal(sanitizeSettings({ speakCue: true }).speakCue, true);
  assert.equal(sanitizeSettings({ cueText: 42 }).cueText, DEFAULT_SETTINGS.cueText);
  assert.equal(sanitizeSettings({ cueText: 'x'.repeat(5000) }).cueText.length, 2000);
});

test('一段文字按文字体系切开：日语、中文、英文各用各的语音', () => {
  assert.deepEqual(languageRuns('sentimental多情善感（的），感伤（的）'), [
    { text: 'sentimental', lang: 'en-US' },
    { text: '多情善感（的），感伤（的）', lang: 'zh-CN' },
  ]);
  assert.deepEqual(languageRuns('（英）gray scale；灰色标度'), [
    { text: '（英）', lang: 'zh-CN' },
    { text: 'gray scale；', lang: 'en-US' },
    { text: '灰色标度', lang: 'zh-CN' },
  ]);
  // 有假名的是日语
  assert.deepEqual(languageRuns('手がすべってお茶をこぼした'), [{ text: '手がすべってお茶をこぼした', lang: 'ja-JP' }]);
  // 太短的西文片段（单位、OK）跟着前后的中文一起读；乘号不算字母
  assert.deepEqual(languageRuns('真空中约 3×10⁸ m/s'), [{ text: '真空中约 3×10⁸ m/s', lang: 'zh-CN' }]);
  assert.deepEqual(languageRuns('OK，没问题'), [{ text: 'OK，没问题', lang: 'zh-CN' }]);
  assert.deepEqual(languageRuns('TCP 三次握手'), [{ text: 'TCP', lang: 'en-US' }, { text: '三次握手', lang: 'zh-CN' }]);
  // 法语词库：夹着的西文按法语读
  assert.deepEqual(languageRuns('bonjour 你好', 'fr-FR'), [{ text: 'bonjour', lang: 'fr-FR' }, { text: '你好', lang: 'zh-CN' }]);
  assert.deepEqual(languageRuns('안녕하세요 你好'), [{ text: '안녕하세요', lang: 'ko-KR' }, { text: '你好', lang: 'zh-CN' }]);
  assert.deepEqual(languageRuns(''), []);
});

test('中文释义里夹着日语词：只有那个日语词用日语读，其余用中文读', () => {
  assert.deepEqual(languageRuns('动词する的尊敬语；补助动词，表敬意'), [
    { text: '动词', lang: 'zh-CN' },
    { text: 'する', lang: 'ja-JP' },
    { text: '的尊敬语；补助动词，表敬意', lang: 'zh-CN' },
  ]);
  assert.deepEqual(languageRuns('“タメ口”一词的意思是：不使用敬语说话'), [
    { text: '“タメ口”', lang: 'ja-JP' },
    { text: '一词的意思是：不使用敬语说话', lang: 'zh-CN' },
  ]);
  // 日语词里的汉字跟着日语读：日文专用的字（様）、引号括号里的整段
  assert.deepEqual(languageRuns('童话青蛙王子「カエルの王様」，故事里青蛙变成王子'), [
    { text: '童话青蛙王子「', lang: 'zh-CN' },
    { text: 'カエルの王様」，', lang: 'ja-JP' },
    { text: '故事里青蛙变成王子', lang: 'zh-CN' },
  ]);
  assert.deepEqual(languageRuns('「カエルの王子」的故事'), [
    { text: '「カエルの王子」', lang: 'ja-JP' },
    { text: '的故事', lang: 'zh-CN' },
  ]);
  assert.deepEqual(languageRuns('我喜欢食べ物的味道'), [
    { text: '我喜欢', lang: 'zh-CN' },
    { text: '食べ物', lang: 'ja-JP' },
    { text: '的味道', lang: 'zh-CN' },
  ]);
  // 假名后面直接跟「的」：是中文句子
  assert.deepEqual(languageRuns('～ている的形式'), [
    { text: '～ている', lang: 'ja-JP' },
    { text: '的形式', lang: 'zh-CN' },
  ]);
  assert.deepEqual(speechParts({ front: 'なされる', back: '动词する的尊敬语' }, 'ja-JP', { withBack: true }), [
    { role: 'word', text: 'なされる', lang: 'ja-JP' },
    { role: 'back', text: '动词', lang: 'zh-CN' },
    { role: 'back', text: 'する', lang: 'ja-JP' },
    { role: 'back', text: '的尊敬语', lang: 'zh-CN' },
  ]);
});

test('日文的解释整段用日语读；没有假名的繁体中文还是用中文读', () => {
  // 平假名不多，但有日文专用的汉字（電 気 鉄 線）
  assert.deepEqual(languageRuns('所在地：京都府(京阪電気鉄道本線ほか)'), [{ text: '所在地：京都府(京阪電気鉄道本線ほか)', lang: 'ja-JP' }]);
  assert.deepEqual(languageRuns('思考回路・精神的安定性などが切れる'), [{ text: '思考回路・精神的安定性などが切れる', lang: 'ja-JP' }]);
  // 只有片假名注音、拿不准的句子跟着整段走
  assert.deepEqual(languageRuns('〔「お鳴らし」の略〕 屁(ヘ)。放屁(ホウヒ)。'), [{ text: '〔「お鳴らし」の略〕 屁(ヘ)。放屁(ホウヒ)。', lang: 'ja-JP' }]);
  // 日文里引用的中文词
  assert.deepEqual(languageRuns('中国語で「你好」と言う'), [
    { text: '中国語で「', lang: 'ja-JP' },
    { text: '你好」', lang: 'zh-CN' },
    { text: 'と言う', lang: 'ja-JP' },
  ]);
  assert.deepEqual(languageRuns('放棄；拋棄'), [{ text: '放棄；拋棄', lang: 'zh-CN' }]);
});

test('简体专用字和日文专用字的表', () => {
  for (const ch of '动词语们说这') assert.ok(ZH_ONLY.includes(ch), ch);
  for (const ch of '動詞語様気込働') assert.ok(JA_ONLY.includes(ch), ch);
  // 中日通用的字两边都不算
  for (const ch of '的人大学王子') assert.ok(!ZH_ONLY.includes(ch) && !JA_ONLY.includes(ch), ch);
});

test('例句拆成原文和翻译', () => {
  assert.deepEqual(splitExample('カビが生じる。/发霉', 'ja-JP'), { original: 'カビが生じる。', translation: '发霉' });
  assert.deepEqual(splitExample('作業マニュアル／操作指南。', 'ja-JP'), { original: '作業マニュアル', translation: '操作指南。' });
  // 斜杠两边都是日语：没有翻译
  assert.deepEqual(splitExample('行く/行かない', 'ja-JP'), { original: '行く/行かない', translation: '' });
  assert.deepEqual(splitExample('abandon hope 放弃希望', 'en-US'), { original: 'abandon hope', translation: '放弃希望' });
  assert.deepEqual(splitExample('He gave up smoking.（他戒烟了。）', 'en-US'), { original: 'He gave up smoking.', translation: '他戒烟了。' });
  // 整句是中文：没有原文
  assert.deepEqual(splitExample('放弃希望', 'en-US'), { original: '', translation: '放弃希望' });
  assert.deepEqual(splitExample('时间也有机会成本。', 'zh-CN'), { original: '时间也有机会成本。', translation: '' });
});

test('连释义、例句翻译一起读：每一段用它自己的语言', () => {
  const all = { withBack: true, withExample: true, withTranslation: true };
  assert.deepEqual(speechParts({ front: '失調', reading: 'しっちょう', back: '失调，不调和', example: '栄養失調。/营养失调。' }, 'ja-JP', all), [
    { role: 'word', text: 'しっちょう', lang: 'ja-JP' },
    { role: 'back', text: '失调，不调和', lang: 'zh-CN' },
    { role: 'example', text: '栄養失調。', lang: 'ja-JP' },
    { role: 'translation', text: '营养失调。', lang: 'zh-CN' },
  ]);
  // 词性标记不读
  assert.deepEqual(speechParts({ front: 'ability', back: 'n. 能力；v. 使能够' }, 'en-US', all), [
    { role: 'word', text: 'ability', lang: 'en-US' },
    { role: 'back', text: '能力；使能够', lang: 'zh-CN' },
  ]);
  // 释义太长：只读弹幕上显示得下的那么长，在分隔处截断
  const long = speechParts({ front: '溺れる', reading: 'おぼれる', back: '溺水，淹没溺死，淹死；沉溺，沉湎，沉迷，迷恋；专心致志；临渴掘井' }, 'ja-JP', { ...all, backChars: 20 });
  // 弹幕上显示的是「溺水，淹没溺死，淹死；沉溺，沉湎，沉迷…」
  assert.equal(long[1].text, '溺水，淹没溺死，淹死；沉溺，沉湎，沉迷');
  // 不开就不读
  assert.deepEqual(
    speechParts({ front: 'abandon', back: 'v. 放弃', example: 'abandon hope 放弃希望' }, 'en-US', { withExample: true }).map((p) => p.role),
    ['word', 'example'],
  );
});

test('读完之后把单词再读几遍', () => {
  const all = { withBack: true, withExample: true, withTranslation: true };
  const card = { front: '失調', reading: 'しっちょう', back: '失调，不调和', example: '栄養失調。/营养失调。' };
  // 排在释义、例句、翻译的后面；读的和开头那一遍一样（日语汉字词读假名）
  assert.deepEqual(
    speechParts(card, 'ja-JP', { ...all, repeatWord: 2 }).map((p) => [p.role, p.text, p.lang]),
    [
      ['word', 'しっちょう', 'ja-JP'],
      ['back', '失调，不调和', 'zh-CN'],
      ['example', '栄養失調。', 'ja-JP'],
      ['translation', '营养失调。', 'zh-CN'],
      ['repeat', 'しっちょう', 'ja-JP'],
      ['repeat', 'しっちょう', 'ja-JP'],
    ],
  );
  // 只读单词的时候：单词连着多读几遍
  assert.deepEqual(
    speechParts({ front: 'abandon', back: 'v. 放弃' }, 'en-US', { repeatWord: 3 }).map((p) => [p.role, p.text]),
    [
      ['word', 'abandon'],
      ['repeat', 'abandon'],
      ['repeat', 'abandon'],
      ['repeat', 'abandon'],
    ],
  );
  // 不开就不重复；没有单词可读的卡片没什么可重复的
  assert.deepEqual(speechParts(card, 'ja-JP', all).some((p) => p.role === 'repeat'), false);
  assert.deepEqual(speechParts({ front: '', back: '放弃' }, 'en-US', { withBack: true, repeatWord: 2 }).map((p) => p.role), ['back']);

  assert.equal(DEFAULT_SETTINGS.speakRepeat, false);
  assert.equal(DEFAULT_SETTINGS.speakRepeatTimes, 2);
  assert.equal(sanitizeSettings({ speakRepeat: true }).speakRepeat, true);
  assert.equal(sanitizeSettings({ speakRepeatTimes: 3 }).speakRepeatTimes, 3);
  assert.equal(sanitizeSettings({ speakRepeatTimes: 99 }).speakRepeatTimes, 5);
  assert.equal(sanitizeSettings({ speakRepeatTimes: 0 }).speakRepeatTimes, 1);
  assert.equal(sanitizeSettings({ speakRepeatTimes: 2.6 }).speakRepeatTimes, 3);
  assert.equal(sanitizeSettings({ speakRepeatTimes: 'x' }).speakRepeatTimes, 2);
});
