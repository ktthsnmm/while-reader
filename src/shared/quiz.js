// 自测：从词库里抽题。纯逻辑，不依赖 Electron 或 DOM（管理窗口的自测页用它出题，单元测试里直接用）。
//
// 两种题型：
//   - 回想（recall）：只给正面，自己想一想，看了答案再说记得不记得；
//   - 选择（choice）：给正面，从四个释义里挑对的那个。干扰项优先从同一个词库里找（语言、写法差不多，不会一眼看出来）。

import { STATE } from './defaults.js';

export const QUIZ_SCOPES = ['unfamiliar', 'familiar', 'all'];
export const QUIZ_MODES = ['recall', 'choice'];
/** 选择题有几个选项 */
export const CHOICES = 4;

export function shuffle(list, random = Math.random) {
  const out = [...list];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

const inScope = (card, scope) => scope === 'all' || (card.state === STATE.FAMILIAR) === (scope === 'familiar');
const meaning = (card) => String(card.back ?? '').trim();

/**
 * @param {Array<{ id: string, deckId: string, front: string, back?: string, state: number }>} cards 可以出题的全部卡片
 * @param {{ scope?: 'unfamiliar' | 'familiar' | 'all', mode?: 'recall' | 'choice', count?: number, random?: () => number }} [options]
 *   count：最多出几道，0 = 有多少出多少
 * @returns {{ questions: Array<{ card: object, options?: string[], answer?: number }>, reason?: 'empty' | 'few' }}
 *   reason：一道都出不了的原因——empty 这个范围里没有卡片；few 选择题凑不够四个不一样的释义
 */
export function buildQuiz(cards, { scope = 'unfamiliar', mode = 'recall', count = 20, random = Math.random } = {}) {
  let pool = cards.filter((card) => inScope(card, scope));
  if (mode === 'choice') pool = pool.filter(meaning);
  if (!pool.length) return { questions: [], reason: 'empty' };
  const picked = shuffle(pool, random).slice(0, count > 0 ? count : pool.length);
  if (mode !== 'choice') return { questions: picked.map((card) => ({ card })) };

  // 干扰项从所有卡片里找（不管眼熟没眼熟），释义一样的只算一个
  const questions = [];
  for (const card of picked) {
    const right = meaning(card);
    const seen = new Set([right]);
    const wrong = [];
    const candidates = shuffle(cards, random);
    for (const sameDeck of [true, false]) {
      for (const other of candidates) {
        if (wrong.length >= CHOICES - 1) break;
        const text = meaning(other);
        if (!text || seen.has(text) || (other.deckId === card.deckId) !== sameDeck) continue;
        seen.add(text);
        wrong.push(text);
      }
    }
    if (wrong.length < CHOICES - 1) return { questions: [], reason: 'few' };
    const options = shuffle([right, ...wrong], random);
    questions.push({ card, options, answer: options.indexOf(right) });
  }
  return { questions };
}
