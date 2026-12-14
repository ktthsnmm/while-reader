// 生成 scheduler_picks.json：拿 JS 版的 Scheduler 用固定的随机数和时钟连着挑几百次，记下挑中的顺序和最后的学习进度，
// tests/scheduler.rs 拿 Rust 版逐个比。改了 src/shared/scheduler.js 之后重新生成：
//   node crates/wr-core/tests/fixtures/gen_scheduler_picks.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../../..');
const { Scheduler, setCardState } = await import(path.join(root, 'src/shared/scheduler.js'));
const { DEFAULT_SETTINGS } = await import(path.join(root, 'src/shared/defaults.js'));

const T0 = 1_700_000_000_000;
const STEP = 7 * 3_600_000;
const DAY = 86_400_000;

const deck = (id, ids, enabled = true) => ({ id, enabled, cards: ids.map((cid) => ({ id: cid })) });
const decks = [
  deck('a', ['10', '2', 'a1', 'a2', 'a3', 'a4', 'a5', 'a6']),
  deck('b', ['b1', 'b2', 'b3', '7', 'b4']),
  deck('off', ['x1', 'x2'], false),
  deck('c', ['c1', 'c2', 'c3', 'c4', 'c5', 'c6', 'c7', 'c8', 'c9']),
];
const initial = {
  version: 2,
  cards: {
    a1: [2, 5, 0, T0 - 3 * DAY, 1, T0 - DAY],
    a2: [2, 2, 0, T0 - DAY, 3, T0 + 5 * DAY],
    b1: [1, 4, 4, T0 - DAY, 0, 0],
    b2: [1, 1, 1, T0 - DAY, 2, 0],
    '7': [1, 9, 9, T0 - DAY, 0, 0],
    c1: [2, 1, 0, T0 - DAY, 9, T0 + 400 * DAY],
    x1: [1, 3, 3, T0 - DAY, 0, 0],
  },
  daily: {},
};

const variants = [
  { name: '眼熟模式、返生', settings: { mode: 'familiarize', poolSize: 3, revive: true }, seed: 7 },
  { name: '眼熟模式、不返生、池子大', settings: { mode: 'familiarize', poolSize: 6, revive: false }, seed: 99 },
  { name: '随机模式', settings: { mode: 'random', poolSize: 4, revive: true }, seed: 12345 },
];

const runs = variants.map(({ name, settings, seed }) => {
  let s = seed;
  const rng = () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
  let now = T0;
  const scheduler = new Scheduler({ rng, now: () => now });
  const progress = structuredClone(initial);
  const picks = [];
  for (let i = 0; i < 300; i++) {
    now = T0 + i * STEP;
    const picked = scheduler.pick(decks, progress, { ...DEFAULT_SETTINGS, ...settings });
    if (!picked) {
      picks.push(null);
      continue;
    }
    picks.push(`${picked.deck.id}/${picked.card.id}`);
    scheduler.markShown(progress, picked.card.id);
    if (i % 9 === 4) setCardState(progress, picked.card.id, 2, now);
    if (i % 31 === 30) setCardState(progress, picked.card.id, 1, now);
    if (i % 47 === 46) setCardState(progress, picked.card.id, 0, now);
  }
  return { name, settings, seed, picks, progress: JSON.stringify(progress) };
});

fs.writeFileSync(path.join(here, 'scheduler_picks.json'), `${JSON.stringify({ t0: T0, step: STEP, decks, initial, runs }, null, 1)}\n`);
console.log(runs.map((r) => `${r.name}: ${r.picks.filter(Boolean).length} picks`).join('\n'));
