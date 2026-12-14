import assert from 'node:assert/strict';
import { test } from 'node:test';

import { STATE } from '../src/shared/defaults.js';
import { buildQuiz, shuffle } from '../src/shared/quiz.js';

/** 固定的「随机」：结果可以重复 */
const seeded = (seed = 1) => () => {
  seed = (seed * 16807) % 2147483647;
  return seed / 2147483647;
};
const cards = [
  ...Array.from({ length: 6 }, (_, i) => ({ id: `a${i}`, deckId: 'a', front: `word${i}`, back: `意思${i}`, state: i < 2 ? STATE.FAMILIAR : STATE.LEARNING })),
  ...Array.from({ length: 6 }, (_, i) => ({ id: `b${i}`, deckId: 'b', front: `単語${i}`, back: `释义${i}`, state: STATE.NEW })),
];

test('打乱不丢不重', () => {
  assert.deepEqual(shuffle([1, 2, 3, 4, 5], seeded()).sort(), [1, 2, 3, 4, 5]);
});

test('回想：按范围抽、不超过题数、不重复', () => {
  const unfamiliar = buildQuiz(cards, { scope: 'unfamiliar', count: 0, random: seeded() }).questions;
  assert.equal(unfamiliar.length, 10);
  assert.ok(unfamiliar.every((q) => q.card.state !== STATE.FAMILIAR));
  assert.deepEqual(buildQuiz(cards, { scope: 'familiar', count: 20, random: seeded() }).questions.map((q) => q.card.id).sort(), ['a0', 'a1']);
  const five = buildQuiz(cards, { scope: 'all', count: 5, random: seeded() }).questions;
  assert.equal(new Set(five.map((q) => q.card.id)).size, 5);
  assert.equal(buildQuiz([], {}).reason, 'empty');
  assert.equal(buildQuiz(cards.slice(2), { scope: 'familiar' }).reason, 'empty');
});

test('选择题：四个不一样的选项，对的那个在里面，干扰项优先来自同一个词库', () => {
  const { questions } = buildQuiz(cards, { scope: 'all', mode: 'choice', count: 0, random: seeded(7) });
  assert.equal(questions.length, 12);
  for (const q of questions) {
    assert.equal(q.options.length, 4);
    assert.equal(new Set(q.options).size, 4);
    assert.equal(q.options[q.answer], q.card.back);
    const prefix = q.card.deckId === 'a' ? '意思' : '释义';
    assert.ok(q.options.every((o) => o.startsWith(prefix)), JSON.stringify(q.options));
  }
});

test('选择题：同一个词库凑不够就从别的词库借；没有释义的不出题；释义一样的只算一个；实在不够就说不够', () => {
  const small = [cards[0], cards[1], { id: 'x', deckId: 'a', front: '没释义', back: '', state: STATE.NEW }, ...cards.slice(6)];
  const { questions } = buildQuiz(small, { scope: 'familiar', mode: 'choice', random: seeded(3) });
  assert.equal(questions.length, 2);
  assert.ok(questions.every((q) => q.options.includes(q.card.back) && q.options.some((o) => o.startsWith('释义'))));
  assert.ok(buildQuiz(small, { scope: 'all', mode: 'choice', count: 0, random: seeded() }).questions.every((q) => q.card.id !== 'x'));
  const same = Array.from({ length: 8 }, (_, i) => ({ id: `s${i}`, deckId: 's', front: `w${i}`, back: i < 6 ? '一样' : `不同${i}`, state: STATE.NEW }));
  assert.equal(buildQuiz(same, { scope: 'all', mode: 'choice' }).reason, 'few');
});
