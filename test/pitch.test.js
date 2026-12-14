import assert from 'node:assert/strict';
import { test } from 'node:test';

import { deckToJson, parseImport } from '../src/shared/parse-import.js';
import { accentLabel, cleanAccent, furigana, morae, pitchBeats } from '../src/shared/pitch.js';

test('音调：规整输入', () => {
  assert.equal(cleanAccent(3), '3');
  assert.equal(cleanAccent('3,0'), '3,0');
  assert.equal(cleanAccent(' 3 , 0 '), '3,0');
  assert.equal(cleanAccent('3，0'), '3,0');
  assert.equal(cleanAccent('0,0,2'), '0,2');
  for (const bad of ['', 'x', '-1', '1.5', '123', null, undefined, {}, '1,2,3,4,5']) assert.equal(cleanAccent(bad), '', String(bad));
});

test('音调：读音拆成拍，拗音算一拍，促音、拨音、长音各算一拍', () => {
  assert.deepEqual(morae('きょうしつ'), ['きょ', 'う', 'し', 'つ']);
  assert.deepEqual(morae('がっこう'), ['が', 'っ', 'こ', 'う']);
  assert.deepEqual(morae('ガイダンス'), ['ガ', 'イ', 'ダ', 'ン', 'ス']);
  assert.deepEqual(morae('モチベーション'), ['モ', 'チ', 'ベ', 'ー', 'ショ', 'ン']);
});

test('音调：每一拍的高低', () => {
  const shape = (reading, accent) => pitchBeats(reading, accent)?.map((b) => `${b.text}${b.high ? '‾' : '_'}${b.drop ? '↓' : ''}`).join(' ');
  assert.equal(shape('さきほど', '0'), 'さ_ き‾ ほ‾ ど‾'); // 平板型
  assert.equal(shape('がいだんす', 1), 'が‾↓ い_ だ_ ん_ す_'); // 頭高型
  assert.equal(shape('つとめる', '3'), 'つ_ と‾ め‾↓ る_'); // 中高型
  assert.equal(shape('はし', '2'), 'は_ し‾↓'); // 尾高型
  assert.equal(shape('よみかた', '3,0'), 'よ_ み‾ か‾↓ た_'); // 有几种读法时画最常用的
  // 画不了的：没有音调、读音不是纯假名、数字超过拍数
  assert.equal(pitchBeats('さきほど', ''), null);
  assert.equal(pitchBeats('/ɪˈstæblɪʃ/', '1'), null);
  assert.equal(pitchBeats('はし', '5'), null);
});

test('音调：圈码数字', () => {
  assert.equal(accentLabel('3,0'), '③⓪');
  assert.equal(accentLabel(0), '⓪');
  assert.equal(accentLabel('12'), '[12]');
  assert.equal(accentLabel(''), '');
});

test('音调：导出的 JSON 再导入，音调还在；没有音调的卡片上不多出字段', () => {
  const cards = [
    { front: '務める', reading: 'つとめる', back: '担任', example: '', note: '', accent: '3' },
    { front: 'apple', reading: '', back: '苹果', example: '', note: '' },
  ];
  const back = parseImport(deckToJson('词库', cards), { fileName: 'x.json' }).cards;
  assert.deepEqual(back, cards);
  assert.equal('accent' in back[1], false);
});

test('读音标在词上面：汉字标假名，和词一样的不标，英文整个词标一个', () => {
  assert.deepEqual(furigana('食べる', 'たべる'), [{ base: '食', rt: 'た' }, { base: 'べる', rt: '' }]);
  assert.deepEqual(furigana('取り扱い', 'とりあつかい'), [{ base: '取', rt: 'と' }, { base: 'り', rt: '' }, { base: '扱', rt: 'あつか' }, { base: 'い', rt: '' }]);
  assert.deepEqual(furigana('ご無沙汰する', 'ごぶさたする'), [{ base: 'ご', rt: '' }, { base: '無沙汰', rt: 'ぶさた' }, { base: 'する', rt: '' }]);
  assert.deepEqual(furigana('クチコミ', 'くちコミ'), null);
  assert.deepEqual(furigana('バタバタする', 'ばたばたする'), null);
  assert.deepEqual(furigana('journey', 'ˈdʒɜːni'), [{ base: 'journey', rt: 'ˈdʒɜːni' }]);
  assert.deepEqual(furigana('生じる', 'せいずる'), [{ base: '生じる', rt: 'せいずる' }]);
  assert.deepEqual(furigana('物の怪', 'もののけ'), [{ base: '物の怪', rt: 'もののけ' }]);
  assert.deepEqual(furigana('手に汗握る', 'てにあせにぎる'), [{ base: '手', rt: 'て' }, { base: 'に', rt: '' }, { base: '汗握', rt: 'あせにぎ' }, { base: 'る', rt: '' }]);
  assert.deepEqual(furigana('〜から行くと', 'からいくと'), [{ base: '〜から', rt: '' }, { base: '行', rt: 'い' }, { base: 'くと', rt: '' }]);
  assert.deepEqual(furigana('植栽する', 'しょくさい'), [{ base: '植栽', rt: 'しょくさい' }, { base: 'する', rt: '' }]);
  assert.deepEqual(furigana('～に飢える', '～にうえる'), [{ base: '～に', rt: '' }, { base: '飢', rt: 'う' }, { base: 'える', rt: '' }]);
  assert.deepEqual(furigana('你好', 'nǐ hǎo'), [{ base: '你好', rt: 'nǐ hǎo' }]);
  assert.deepEqual(furigana('上', 'うえ・かみ'), [{ base: '上', rt: 'うえ・かみ' }]);
  const started = Date.now();
  furigana(`${'漢あ'.repeat(30)}い`, 'あ'.repeat(39));
  assert.ok(Date.now() - started < 500);
  assert.equal(furigana('単語', ''), null);
});
