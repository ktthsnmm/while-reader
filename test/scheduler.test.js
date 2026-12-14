import assert from 'node:assert/strict';
import { test } from 'node:test';

import { DEFAULT_SETTINGS, STATE, STATE_LABELS, sanitizeSettings } from '../src/shared/defaults.js';
import {
  P,
  PROGRESS_VERSION,
  REVIVE_DAYS,
  Scheduler,
  countStates,
  dueOf,
  emptyProgress,
  isFamiliar,
  isReturning,
  migrateEntry,
  reviveDelay,
  setCardState,
  stateOf,
} from '../src/shared/scheduler.js';

/** 可复现的伪随机数 */
function seeded(seed = 1) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 0x100000000;
  };
}

function makeDeck(id, count, enabled = true) {
  return { id, enabled, cards: Array.from({ length: count }, (_, i) => ({ id: `${id}-${i}` })) };
}

/** 飘 times 次，返回依次飘了谁 */
function run(scheduler, decks, progress, settings, times) {
  const shown = [];
  for (let i = 0; i < times; i++) {
    const picked = scheduler.pick(decks, progress, settings);
    if (!picked) break;
    scheduler.markShown(progress, picked.card.id);
    shown.push(picked.card.id);
  }
  return shown;
}

const DAY = 86_400_000;
const T0 = 1_700_000_000_000;
const settings = { ...DEFAULT_SETTINGS, poolSize: 5 };

/** 一个可以拨动时钟的调度器 */
function clocked(seed = 9) {
  const clock = { now: T0 };
  return { clock, scheduler: new Scheduler({ rng: seeded(seed), now: () => clock.now, recentSize: 0 }) };
}

test('状态只有两种：未眼熟、已眼熟', () => {
  assert.deepEqual(Object.keys(STATE), ['NEW', 'LEARNING', 'FAMILIAR']);
  // 未眼熟在内部分「还没轮到」和「正在轮换」，给用户看的是同一个名字
  assert.deepEqual(STATE_LABELS, ['未眼熟', '未眼熟', '已眼熟']);
  assert.equal(isFamiliar(STATE.FAMILIAR), true);
  assert.equal(isFamiliar(STATE.LEARNING), false);
  assert.equal(isFamiliar(STATE.NEW), false);
  // 以前靠出现次数自动判眼熟的那两项设置没有了；老设置文件里留着的会被丢掉
  assert.equal('graduateAfter' in DEFAULT_SETTINGS, false);
  assert.equal('reviewRatio' in DEFAULT_SETTINGS, false);
  const old = sanitizeSettings({ graduateAfter: 15, reviewRatio: 0.2, poolSize: 30 });
  assert.equal('graduateAfter' in old, false);
  assert.equal('reviewRatio' in old, false);
  assert.equal(old.poolSize, 30);
  assert.equal(emptyProgress().version, PROGRESS_VERSION);
});

test('没有可用条目时返回 null', () => {
  const s = new Scheduler({ rng: seeded() });
  assert.equal(s.pick([], emptyProgress(), settings), null);
  assert.equal(s.pick([makeDeck('a', 0)], emptyProgress(), settings), null);
  assert.equal(s.pick([makeDeck('a', 10, false)], emptyProgress(), settings), null);
});

test('脸熟轮换：未眼熟的里面同一时间只有一小批在轮换', () => {
  const decks = [makeDeck('a', 200)];
  const progress = emptyProgress();
  const shown = run(new Scheduler({ rng: seeded(7) }), decks, progress, settings, 300);
  assert.equal(new Set(shown).size, settings.poolSize, '只应该出现池子里的那几条');
  assert.deepEqual(countStates(decks[0].cards, progress), { total: 200, unfamiliar: 200, familiar: 0, rotating: 5, returning: 0 });
});

test('飘多少次都不会自动变成已眼熟：眼熟不眼熟由用户决定', () => {
  const decks = [makeDeck('a', 200)];
  const progress = emptyProgress();
  const shown = run(new Scheduler({ rng: seeded(3) }), decks, progress, settings, 3000);
  assert.equal(shown.length, 3000);
  // 飘了三千次，还是最初进池的那 5 条，一条也没有自己「毕业」
  assert.equal(new Set(shown).size, settings.poolSize);
  assert.equal(countStates(decks[0].cards, progress).familiar, 0);
  for (const id of new Set(shown)) {
    assert.equal(stateOf(progress, id), STATE.LEARNING);
    assert.ok(progress.cards[id][P.SEEN] > 400, `每条都飘了几百次，实际 ${progress.cards[id][P.SEEN]}`);
  }
});

test('用户标成已眼熟：退出轮换、只偶尔露个面，腾出的位置由还没轮到的补上', () => {
  const decks = [makeDeck('a', 20)];
  const progress = emptyProgress();
  const { scheduler, clock } = clocked(5);
  const before = new Set(run(scheduler, decks, progress, settings, 60));
  assert.equal(before.size, 5);
  const [known] = before;

  assert.equal(setCardState(progress, known, STATE.FAMILIAR, clock.now), true);
  assert.deepEqual(countStates(decks[0].cards, progress), { total: 20, unfamiliar: 19, familiar: 1, rotating: 4, returning: 0 });

  const picks = run(scheduler, decks, progress, settings, 400);
  const rare = picks.filter((id) => id === known).length;
  assert.ok(rare > 0 && rare < 400 * 0.2, `已眼熟的只偶尔出现：400 次里 ${rare} 次`);
  assert.equal(stateOf(progress, known), STATE.FAMILIAR, '露个面不改状态');
  const after = new Set(picks.filter((id) => id !== known));
  assert.equal(after.size, 5, '池子还是满的');
  assert.equal([...after].filter((id) => !before.has(id)).length, 1, '补进来一条新的');
  assert.deepEqual(countStates(decks[0].cards, progress), { total: 20, unfamiliar: 19, familiar: 1, rotating: 5, returning: 0 });
});

test('不会连着出现同一条', () => {
  const decks = [makeDeck('a', 50)];
  const shown = run(new Scheduler({ rng: seeded(11) }), decks, emptyProgress(), settings, 300);
  for (let i = 1; i < shown.length; i++) assert.notEqual(shown[i], shown[i - 1]);
});

test('停用的词库不出现；全都标成已眼熟的话照常飘已眼熟的，状态不变', () => {
  const decks = [makeDeck('a', 3), makeDeck('b', 50, false)];
  const progress = emptyProgress();
  const { scheduler, clock } = clocked(13);
  const shown = new Set(run(scheduler, decks, progress, settings, 100));
  assert.ok([...shown].every((id) => id.startsWith('a-')));
  for (const card of decks[0].cards) setCardState(progress, card.id, STATE.FAMILIAR, clock.now);
  const again = run(scheduler, decks, progress, settings, 60);
  assert.equal(again.length, 60, '每次都出得来');
  assert.deepEqual([...new Set(again)].sort(), ['a-0', 'a-1', 'a-2']);
  assert.equal(countStates(decks[0].cards, progress).familiar, 3);
  // 一张卡片都没有才是没有可飘的
  assert.equal(scheduler.pick([makeDeck('b', 5, false)], progress, settings), null);
});

test('刚进池的头几次出现得密一些，之后和老面孔机会均等', () => {
  const decks = [makeDeck('a', 2)];
  const progress = emptyProgress();
  const s = { ...settings, poolSize: 2 };
  const share = (seed) => {
    const rng = seeded(seed);
    let first = 0;
    // 每次用新的调度器，避开「最近出现过」的排除逻辑
    for (let i = 0; i < 4000; i++) if (new Scheduler({ rng, recentSize: 0 }).pick(decks, progress, s).card.id === 'a-0') first++;
    return first / 4000;
  };
  // 一条刚进池，一条在池里飘了很久：刚进池的机会是三倍
  progress.cards['a-0'] = [STATE.LEARNING, 0, 0, 0, 0, 0];
  progress.cards['a-1'] = [STATE.LEARNING, 400, 400, 0, 0, 0];
  assert.ok(Math.abs(share(4) - 0.75) < 0.03, `刚进池的应占四分之三左右，实际 ${share(4)}`);
  // 头几次过去之后就一样了：老是不眼熟的那一条不会因为飘得久而越来越少见
  progress.cards['a-0'] = [STATE.LEARNING, 8, 8, 0, 0, 0];
  assert.ok(Math.abs(share(6) - 0.5) < 0.03, `之后应各占一半左右，实际 ${share(6)}`);
});

test('把池子调小后只轮换其中几条，不补新的', () => {
  const decks = [makeDeck('a', 100)];
  const progress = emptyProgress();
  const scheduler = new Scheduler({ rng: seeded(2) });
  run(scheduler, decks, progress, { ...settings, poolSize: 10 }, 30);
  assert.equal(countStates(decks[0].cards, progress).rotating, 10);
  const shown = new Set(run(scheduler, decks, progress, { ...settings, poolSize: 3 }, 40));
  assert.ok(shown.size <= 3, `只应轮换 3 条，实际 ${shown.size}`);
  assert.equal(countStates(decks[0].cards, progress).rotating, 10);
});

test('纯随机模式：所有未眼熟的机会均等，已眼熟的只偶尔出现', () => {
  const decks = [makeDeck('a', 30)];
  const progress = emptyProgress();
  const { scheduler, clock } = clocked(8);
  const known = decks[0].cards.slice(0, 5).map((card) => card.id);
  for (const id of known) setCardState(progress, id, STATE.FAMILIAR, clock.now);
  const picks = run(scheduler, decks, progress, { ...settings, mode: 'random' }, 1000);
  assert.equal(new Set(picks.filter((id) => !known.includes(id))).size, 25, '25 条未眼熟的都飘到了');
  // 5 条已眼熟的加起来占一成左右；一条未眼熟的平均占 3.6%
  const rare = picks.filter((id) => known.includes(id)).length / picks.length;
  assert.ok(rare > 0.05 && rare < 0.16, `已眼熟的占 ${rare}`);
  assert.equal(countStates(decks[0].cards, progress).familiar, 5);
});

test('标成已眼熟、标回未眼熟、重置', () => {
  const progress = emptyProgress();
  // 还没出现过的也可以直接标成已眼熟：算第一次，隔 1 天返生
  assert.equal(setCardState(progress, 'x', STATE.FAMILIAR, T0), true);
  assert.deepEqual(progress.cards.x, [STATE.FAMILIAR, 0, 0, 0, 1, T0 + DAY]);
  // 已经是已眼熟的再标一次：不算数，返生的日子不往后推
  assert.equal(setCardState(progress, 'x', STATE.FAMILIAR, T0 + 5000), false);
  assert.deepEqual(progress.cards.x, [STATE.FAMILIAR, 0, 0, 0, 1, T0 + DAY]);

  // 标回未眼熟：放回轮换池，遗忘曲线从头来
  progress.cards.y = [STATE.FAMILIAR, 20, 0, 123, 3, T0 + 4 * DAY];
  assert.equal(setCardState(progress, 'y', STATE.LEARNING), true);
  assert.deepEqual(progress.cards.y, [STATE.LEARNING, 20, 0, 123, 0, 0]);
  // 正在轮换的再标一次未眼熟：池里的次数清零，重新密集出现几次
  progress.cards.z = [STATE.LEARNING, 30, 30, 123, 0, 0];
  assert.equal(setCardState(progress, 'z', STATE.LEARNING), true);
  assert.deepEqual(progress.cards.z, [STATE.LEARNING, 30, 0, 123, 0, 0]);
  assert.equal(setCardState(progress, 'z', STATE.LEARNING), false);
  // 还没轮到的本来就是未眼熟：不用动，也不会因此挤进轮换池
  assert.equal(setCardState(progress, 'never', STATE.LEARNING), false);
  assert.equal(progress.cards.never, undefined);

  // 重置：清掉记录
  assert.equal(setCardState(progress, 'x', STATE.NEW), true);
  assert.equal(progress.cards.x, undefined);
  assert.equal(stateOf(progress, 'x'), STATE.NEW);
  assert.equal(setCardState(progress, 'x', STATE.NEW), false);
});

test('sanitizeSettings：非法值回落默认值，数值夹到合法范围', () => {
  assert.deepEqual(sanitizeSettings(null), { ...DEFAULT_SETTINGS });
  assert.deepEqual(sanitizeSettings({}), { ...DEFAULT_SETTINGS });
  const s = sanitizeSettings({ speed: 99999, fontSize: 'abc', opacity: -1, region: 'nope', enabled: 'yes', poolSize: 0, extra: 1 });
  assert.equal(s.speed, 400);
  assert.equal(s.fontSize, DEFAULT_SETTINGS.fontSize);
  assert.equal(s.opacity, 0.1);
  assert.equal(s.region, DEFAULT_SETTINGS.region);
  assert.equal(s.enabled, DEFAULT_SETTINGS.enabled);
  assert.equal(s.poolSize, 3);
  assert.equal('extra' in s, false);
  // 出现频率：最稀可以到 180 秒一条
  assert.equal(sanitizeSettings({ intervalSec: 180 }).intervalSec, 180);
  assert.equal(sanitizeSettings({ intervalSec: 600 }).intervalSec, 180);
  assert.equal(sanitizeSettings({ intervalSec: 0 }).intervalSec, 1);
});

test('sanitizeSettings：快捷键只接受合法写法，空字符串表示不设', () => {
  for (const ok of ['Control+Alt+D', 'Command+Shift+F5', 'Alt+Space', 'Control+Alt+Shift+F12', 'Command+/', 'F9', '']) {
    assert.equal(sanitizeSettings({ shortcutToggle: ok }).shortcutToggle, ok);
  }
  for (const bad of ['Control+', 'Hyper+D', 'Control+Alt+dd', 'Control Alt D', 42, null, '+']) {
    assert.equal(sanitizeSettings({ shortcutToggle: bad }).shortcutToggle, DEFAULT_SETTINGS.shortcutToggle);
  }
});

// ───────────── 返生：已眼熟的按艾宾浩斯遗忘曲线变回未眼熟 ─────────────

test('返生的时间表：标一次已眼熟隔 1 天，之后 2、4、7、15、30 天……越来越久', () => {
  assert.deepEqual([...REVIVE_DAYS.slice(0, 6)], [1, 2, 4, 7, 15, 30]);
  assert.equal(reviveDelay(1), DAY);
  assert.equal(reviveDelay(2), 2 * DAY);
  assert.equal(reviveDelay(5), 15 * DAY);
  // 表用完了就一直按最后一个来；乱七八糟的输入当第一次
  assert.equal(reviveDelay(999), REVIVE_DAYS.at(-1) * DAY);
  assert.equal(reviveDelay(0), DAY);
  assert.equal(reviveDelay(undefined), DAY);
});

test('标成已眼熟之后到了时间就返生：变回未眼熟，要用户再标才算已眼熟，下一次隔得更久', () => {
  const decks = [makeDeck('a', 1)];
  const progress = emptyProgress();
  const { clock, scheduler } = clocked();
  run(scheduler, decks, progress, settings, 6);
  setCardState(progress, 'a-0', STATE.FAMILIAR, clock.now);
  assert.deepEqual(progress.cards['a-0'], [STATE.FAMILIAR, 6, 0, T0, 1, T0 + DAY]);
  assert.equal(dueOf(progress.cards['a-0']), T0 + DAY);

  // 还没到时间：只剩它一条，照常飘，但还是已眼熟
  clock.now = T0 + DAY - 1;
  assert.equal(scheduler.pick(decks, progress, settings).card.id, 'a-0');
  assert.equal(stateOf(progress, 'a-0'), STATE.FAMILIAR);

  // 到时间了：返生，变回未眼熟、回到轮换池
  clock.now = T0 + DAY;
  assert.equal(scheduler.pick(decks, progress, settings).card.id, 'a-0');
  assert.deepEqual(progress.cards['a-0'], [STATE.LEARNING, 6, 0, T0, 1, 0]);
  assert.equal(isReturning(progress.cards['a-0']), true);
  assert.deepEqual(countStates(decks[0].cards, progress), { total: 1, unfamiliar: 1, familiar: 0, rotating: 1, returning: 1 });
  assert.equal(dueOf(progress.cards['a-0']), 0);

  // 返生回来的飘多少次也不会自己变回已眼熟
  run(scheduler, decks, progress, settings, 100);
  assert.equal(stateOf(progress, 'a-0'), STATE.LEARNING);
  assert.equal(progress.cards['a-0'][P.SEEN], 106);

  // 用户看了觉得还认识，再标一次：第二次，隔 2 天
  setCardState(progress, 'a-0', STATE.FAMILIAR, clock.now);
  assert.deepEqual(progress.cards['a-0'].slice(4), [2, T0 + DAY + 2 * DAY]);

  // 一轮一轮下去：隔 4、7、15 天
  for (const days of [4, 7, 15]) {
    clock.now = dueOf(progress.cards['a-0']);
    assert.equal(scheduler.pick(decks, progress, settings).card.id, 'a-0');
    assert.equal(stateOf(progress, 'a-0'), STATE.LEARNING);
    setCardState(progress, 'a-0', STATE.FAMILIAR, clock.now);
    assert.equal(dueOf(progress.cards['a-0']) - clock.now, days * DAY);
  }
});

test('返生的优先进轮换池：先复习，池子装不下时别的等一等', () => {
  const decks = [makeDeck('a', 10)];
  const progress = emptyProgress();
  const s = { ...settings, poolSize: 3 };
  const { clock, scheduler } = clocked(31);
  progress.cards['a-0'] = [STATE.LEARNING, 1, 1, T0, 0, 0];
  progress.cards['a-1'] = [STATE.LEARNING, 2, 2, T0, 0, 0];
  progress.cards['a-2'] = [STATE.LEARNING, 3, 3, T0, 0, 0];
  progress.cards['a-3'] = [STATE.FAMILIAR, 9, 0, T0 - 2 * DAY, 1, T0 - DAY];

  const shown = run(scheduler, decks, progress, s, 200);
  assert.ok(shown.includes('a-3'), '返生的那条回到轮换里了');
  assert.ok(!shown.includes('a-0'), '池子满了：在池里待得最短的那条先让位');
  assert.deepEqual([...new Set(shown)].sort(), ['a-1', 'a-2', 'a-3'], '没有新的挤进来');
  assert.deepEqual(countStates(decks[0].cards, progress), { total: 10, unfamiliar: 10, familiar: 0, rotating: 4, returning: 1 });

  // 用户确认还认识：它离开池子，让位的那条接着飘，下一次返生隔 2 天
  setCardState(progress, 'a-3', STATE.FAMILIAR, clock.now);
  assert.equal(progress.cards['a-3'][P.STAGE], 2);
  const later = new Set(run(scheduler, decks, progress, s, 100).filter((id) => id !== 'a-3'));
  assert.deepEqual([...later].sort(), ['a-0', 'a-1', 'a-2']);
});

test('返生可以关掉：关掉后已眼熟的不会变回未眼熟；停用词库里的先不动', () => {
  const overdue = () => [STATE.FAMILIAR, 9, 0, T0 - 9 * DAY, 1, T0 - 8 * DAY];
  const { scheduler } = clocked();

  // 关掉：过了时间也还是已眼熟。只剩已眼熟的了，照常飘它，状态不变
  const off = emptyProgress();
  off.cards['a-0'] = overdue();
  assert.equal(scheduler.pick([makeDeck('a', 1)], off, { ...settings, revive: false }).card.id, 'a-0');
  assert.equal(stateOf(off, 'a-0'), STATE.FAMILIAR);

  // 停用的词库不动；重新启用后才返生
  const disabled = emptyProgress();
  disabled.cards['b-0'] = overdue();
  const deckB = makeDeck('b', 1, false);
  scheduler.pick([makeDeck('a', 1), deckB], disabled, settings);
  assert.equal(stateOf(disabled, 'b-0'), STATE.FAMILIAR);
  deckB.enabled = true;
  scheduler.pick([deckB], disabled, settings);
  assert.equal(stateOf(disabled, 'b-0'), STATE.LEARNING);

  // 纯随机模式不用轮换池，但一样按时返生
  const random = emptyProgress();
  random.cards['a-0'] = overdue();
  assert.equal(scheduler.pick([makeDeck('a', 1)], random, { ...settings, mode: 'random' }).card.id, 'a-0');
  assert.equal(stateOf(random, 'a-0'), STATE.LEARNING);

  assert.equal(DEFAULT_SETTINGS.revive, true);
  assert.equal(sanitizeSettings({ revive: false }).revive, false);
  assert.equal(sanitizeSettings({ revive: 'no' }).revive, true);
});

test('老版本的进度换算成两种状态：「已掌握」算已眼熟，自动判的「已眼熟」退回未眼熟', () => {
  const longest = REVIVE_DAYS.length;
  // 用户亲手标的「已掌握」（3）→ 已眼熟；原意是不再出现，所以排到最长的间隔之后才返生
  assert.deepEqual(migrateEntry([3, 20, 5, 1000, 0, 0], T0), [STATE.FAMILIAR, 20, 0, 1000, longest, T0 + REVIVE_DAYS.at(-1) * DAY]);
  // 飘够次数自动判的「已眼熟」（2）→ 未眼熟，留在轮换池里；以前自动攒下的返生次数不算数
  assert.deepEqual(migrateEntry([2, 15, 15, 5000, 1, 99_999], T0), [STATE.LEARNING, 15, 0, 5000, 0, 0]);
  assert.deepEqual(migrateEntry([2, 15, 15, 5000], T0), [STATE.LEARNING, 15, 0, 5000, 0, 0]);
  // 正在轮换的、还没轮到的照旧
  assert.deepEqual(migrateEntry([1, 9, 4, 3000, 2, 0], T0), [STATE.LEARNING, 9, 4, 3000, 0, 0]);
  assert.deepEqual(migrateEntry([0, 0, 0, 0], T0), [STATE.NEW, 0, 0, 0, 0, 0]);
  // 认不得的状态一律当未眼熟
  const progress = emptyProgress();
  progress.cards.odd = [7, 1, 1, 1, 0, 0];
  assert.equal(stateOf(progress, 'odd'), STATE.NEW);
});
