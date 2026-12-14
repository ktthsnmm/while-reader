// 决定「下一条弹幕飘谁」。纯逻辑，不依赖 Electron，方便单元测试。
//
// 一条内容只有两种状态：未眼熟、已眼熟。眼熟不眼熟由用户自己说了算（在弹幕的悬停卡片上、或者在词库页里标），
// 应用不替用户判断——以前「飘够多少次就自动算眼熟」的做法、以及另外一档「已掌握」都去掉了。
//
// 「脸熟轮换」的思路：背一个大词库时，如果每次都在几千个词里均匀随机，同一个词要隔好几个小时
// 才会再见一面，根本混不熟。所以未眼熟的里面只让一小批（轮换池）反复出现：
//   - 刚进池的头几次出现得密一些，之后池里各条机会均等；
//   - 用户把哪一条标成「已眼熟」，它就退出轮换，腾出的位置由还没轮到的补上；
//   - 已眼熟的偶尔也会飘出来露个面（每次出词有一小部分机会抽到它们），状态不变，只是让人再瞟一眼；
//     要是一条未眼熟的都没有了，就照常飘已眼熟的；
//   - 已眼熟的会「返生」：眼熟了不等于记住了，按艾宾浩斯遗忘曲线上的复习点（隔 1、2、4、7、15、30 天……）
//     变回未眼熟、回到轮换池里。还认识就再标一次已眼熟，下一次返生隔得更久；不认识了就让它接着飘。

import { STATE } from './defaults.js';

// progress.cards[cardId] 是一个数组，下标含义如下（用数组是为了让 progress.json 小一些）：
//   STATE 状态、SEEN 一共出现过几次、POOL 这一轮在池里出现过几次、LAST 上次出现的时刻、
//   STAGE 用户标过几次已眼熟、DUE 什么时候返生（只在「已眼熟」时有意义）。
// 最早的版本存的只有前四项，后两项读不到时当 0。
export const P = Object.freeze({ STATE: 0, SEEN: 1, POOL: 2, LAST: 3, STAGE: 4, DUE: 5 });

/** progress.json 的版本。2 起只有未眼熟 / 已眼熟两种状态，老数据在载入时换算（见 migrateEntry）。 */
export const PROGRESS_VERSION = 2;

const DAY = 24 * 3600_000;

/** 刚进轮换池（或者刚返生回来）的头这么几次出现得密一些 */
const FRESH_VIEWS = 8;
/** 每次出词，有这么大的机会抽一条已眼熟的出来露个面（有已眼熟的才抽） */
export const FAMILIAR_CHANCE = 0.1;
/** 密多少：刚进池时被抽中的机会是池里老面孔的 1 + FRESH_BOOST 倍，之后一次次回落到一样 */
const FRESH_BOOST = 2;

/**
 * 艾宾浩斯遗忘曲线上的复习点：一条内容标成已眼熟之后隔多少天返生。第一次隔 1 天，第二次隔 2 天……
 * 用完了就一直按最后一个来。曲线上更靠前的几个点（5 分钟、30 分钟、12 小时）不用单独安排：
 * 还在轮换池里的时候它本来就在反复出现。
 */
export const REVIVE_DAYS = Object.freeze([1, 2, 4, 7, 15, 30, 60, 120, 180]);

/** 第 stage 次标成已眼熟之后，隔多久返生（毫秒）。 */
export function reviveDelay(stage) {
  const index = Math.min(Math.max(1, Math.floor(stage) || 1), REVIVE_DAYS.length) - 1;
  return REVIVE_DAYS[index] * DAY;
}

/** 这条内容被标成已眼熟过几次（0 = 一次也没有）。 */
export function stageOf(entry) {
  return Math.max(0, Math.floor(entry?.[P.STAGE]) || 0);
}

/** 这个状态算不算已眼熟。未眼熟在内部分两种：正在轮换的（LEARNING）和还没轮到的（NEW）。 */
export function isFamiliar(state) {
  return state === STATE.FAMILIAR;
}

/**
 * 已眼熟的这一条什么时候返生（毫秒时间戳）；不是已眼熟、或者没法安排时返回 0。
 * 没记这个时刻的（不该有，以防万一）按最后一次出现的时间往后推。
 */
export function dueOf(entry) {
  if (!entry || entry[P.STATE] !== STATE.FAMILIAR) return 0;
  if (entry[P.DUE] > 0) return entry[P.DUE];
  return entry[P.LAST] > 0 ? entry[P.LAST] + reviveDelay(stageOf(entry) || 1) : 0;
}

/** 这一条是不是以前眼熟过、「返生」回来的（现在是未眼熟）。 */
export function isReturning(entry) {
  return !!entry && entry[P.STATE] === STATE.LEARNING && stageOf(entry) > 0;
}

export function emptyProgress() {
  return { version: PROGRESS_VERSION, cards: {}, daily: {} };
}

function ensureEntry(progress, cardId) {
  return (progress.cards[cardId] ||= [STATE.NEW, 0, 0, 0, 0, 0]);
}

export function stateOf(progress, cardId) {
  const state = progress.cards[cardId]?.[P.STATE];
  return state === STATE.FAMILIAR || state === STATE.LEARNING ? state : STATE.NEW;
}

/**
 * 把老版本（版本 1）的一条进度换算成现在的两种状态。老版本里有四种：待轮换 0、轮换中 1、
 * 飘够次数自动判的「已眼熟」2、用户亲手标的「已掌握」3。
 *   - 「已掌握」→ 已眼熟：这是用户自己说的。它原来的意思是「不再出现」，所以排到最长的那个间隔之后才返生；
 *   - 自动判的「已眼熟」→ 未眼熟：那不是用户说的，留在轮换池里接着飘，由用户自己决定；
 *   - 其余的本来就是未眼熟。以前自动返生攒下的次数不算数，清零。
 * @param {number[]} entry 已经规整过的 [状态, 出现次数, 池里次数, 上次出现, …]
 */
export function migrateEntry(entry, now = Date.now()) {
  const [state, seen = 0, pool = 0, last = 0] = entry;
  if (state === 3) {
    const stage = REVIVE_DAYS.length;
    return [STATE.FAMILIAR, seen, 0, last, stage, now + reviveDelay(stage)];
  }
  if (state === 2) return [STATE.LEARNING, seen, 0, last, 0, 0];
  return [state === 1 ? STATE.LEARNING : STATE.NEW, seen, pool, last, 0, 0];
}

/**
 * 用户改一条内容的状态：标成已眼熟、标回未眼熟，或者清掉记录（STATE.NEW）。
 * @returns {boolean} 有没有改动
 */
export function setCardState(progress, cardId, state, now = Date.now()) {
  if (state === STATE.NEW) {
    if (!(cardId in progress.cards)) return false;
    delete progress.cards[cardId];
    return true;
  }
  const before = stateOf(progress, cardId);
  if (isFamiliar(state)) {
    if (isFamiliar(before)) return false;
    const e = ensureEntry(progress, cardId);
    e[P.STATE] = STATE.FAMILIAR;
    e[P.POOL] = 0;
    // 每确认一次眼熟，下一次返生隔得更久
    e[P.STAGE] = stageOf(e) + 1;
    e[P.DUE] = now + reviveDelay(e[P.STAGE]);
    return true;
  }
  // 标成未眼熟。还没轮到的本来就是未眼熟，不用动；已眼熟的放回轮换池，遗忘曲线从头来
  if (before === STATE.NEW) return false;
  const e = ensureEntry(progress, cardId);
  const changed = isFamiliar(before) || e[P.POOL] > 0 || stageOf(e) > 0;
  e[P.STATE] = STATE.LEARNING;
  e[P.POOL] = 0;
  e[P.STAGE] = 0;
  e[P.DUE] = 0;
  return changed;
}

/**
 * 一个词库里各有多少条。
 * @returns {{ total: number, unfamiliar: number, familiar: number, rotating: number, returning: number }}
 *   rotating：未眼熟的里面正在轮换的；returning：正在轮换的里面是返生回来的
 */
export function countStates(cards, progress) {
  const counts = { total: cards.length, unfamiliar: 0, familiar: 0, rotating: 0, returning: 0 };
  for (const card of cards) {
    const state = stateOf(progress, card.id);
    if (isFamiliar(state)) {
      counts.familiar++;
      continue;
    }
    counts.unfamiliar++;
    if (state === STATE.LEARNING) {
      counts.rotating++;
      if (isReturning(progress.cards[card.id])) counts.returning++;
    }
  }
  return counts;
}

/**
 * 已眼熟的这一条要是到了返生的时候，就把它变回未眼熟、放回轮换（就地改）。
 * @returns {boolean} 返生了没有
 */
function revive(entry, now) {
  const due = dueOf(entry);
  if (!due || due > now) return false;
  entry[P.STATE] = STATE.LEARNING;
  entry[P.POOL] = 0;
  entry[P.STAGE] = Math.max(1, stageOf(entry));
  entry[P.DUE] = 0;
  return true;
}

function weightedPick(items, weightOf, rng) {
  let total = 0;
  const weights = items.map((item) => {
    const w = Math.max(0, weightOf(item));
    total += w;
    return w;
  });
  if (total <= 0) return items[Math.floor(rng() * items.length)];
  let roll = rng() * total;
  for (let i = 0; i < items.length; i++) {
    roll -= weights[i];
    if (roll < 0) return items[i];
  }
  return items[items.length - 1];
}

export class Scheduler {
  /**
   * @param {{ rng?: () => number, now?: () => number, recentSize?: number }} [deps]
   */
  constructor({ rng = Math.random, now = Date.now, recentSize = 12 } = {}) {
    this.rng = rng;
    this.now = now;
    this.recentSize = recentSize;
    /** 最近飘过的卡片 id，用来避免同一条连着出现 */
    this.recent = [];
  }

  /**
   * @param {Array<{ id: string, enabled: boolean, cards: Array<{ id: string }> }>} decks
   * @param {{ cards: Record<string, number[]> }} progress 会被就地修改（没轮到的进池、已眼熟的返生）
   * @param {{ mode: string, poolSize: number, revive?: boolean }} settings
   * @returns {{ deck: object, card: object } | null} 没有未眼熟的内容可飘时返回 null
   */
  pick(decks, progress, settings) {
    const now = this.now();
    /** 未眼熟、正在轮换的 */
    let pool = [];
    /** 未眼熟、还没轮到的 */
    const fresh = [];
    /** 已眼熟、还没到返生时候的 */
    const familiar = [];
    for (const deck of decks) {
      if (!deck.enabled) continue;
      for (const card of deck.cards) {
        let state = stateOf(progress, card.id);
        if (isFamiliar(state)) {
          // 已眼熟的不出现，除非到了遗忘曲线上该复习的时候：返生，回到轮换里
          if (settings.revive === false || !revive(progress.cards[card.id], now)) {
            familiar.push({ deck, card });
            continue;
          }
          state = STATE.LEARNING;
        }
        (state === STATE.LEARNING ? pool : fresh).push({ deck, card });
      }
    }

    let chosen;
    // 已眼熟的偶尔露个面：机会不大，状态也不动（它还是已眼熟，照样按遗忘曲线返生）
    // 一条未眼熟的都没有了（全标成已眼熟了）：那就照常飘已眼熟的，总比屏幕上什么都没有强
    const onlyFamiliar = familiar.length > 0 && !pool.length && !fresh.length;
    if (onlyFamiliar || (familiar.length && this.rng() < FAMILIAR_CHANCE)) {
      const [seen] = this.#withoutRecent(familiar);
      chosen = seen[Math.floor(this.rng() * seen.length)];
    } else if (settings.mode === 'random') {
      const [all] = this.#withoutRecent([...pool, ...fresh]);
      if (!all.length) return null;
      chosen = all[Math.floor(this.rng() * all.length)];
    } else {
      const poolSeen = (item) => progress.cards[item.card.id]?.[P.POOL] ?? 0;
      const returning = (item) => (isReturning(progress.cards[item.card.id]) ? 1 : 0);
      if (pool.length > settings.poolSize) {
        // 池子装不下（返生的回来了，或者用户把池子调小了）：返生的优先——复习拖不得，
        // 其余的按在池里出现过的次数排，老面孔留下。排在后面的先歇着，等用户把池里的标成已眼熟、有了空位再接着飘
        pool.sort((a, b) => returning(b) - returning(a) || poolSeen(b) - poolSeen(a));
        pool = pool.slice(0, settings.poolSize);
      }
      while (pool.length < settings.poolSize && fresh.length) {
        const [item] = fresh.splice(Math.floor(this.rng() * fresh.length), 1);
        ensureEntry(progress, item.card.id)[P.STATE] = STATE.LEARNING;
        pool.push(item);
      }

      const [poolNow] = this.#withoutRecent(pool);
      if (!poolNow.length) return null;
      // 刚进池的头几次密一些，之后大家机会均等：不会因为总有新面孔进来，老是不眼熟的那几条反而见得少了
      chosen = weightedPick(poolNow, (item) => 1 + FRESH_BOOST * Math.max(0, 1 - poolSeen(item) / FRESH_VIEWS), this.rng);
    }

    this.recent.push(chosen.card.id);
    if (this.recent.length > this.recentSize) this.recent.shift();
    return chosen;
  }

  /** 弹幕确实飘出来之后调用：记一次出现。飘多少次都不会自动变成已眼熟，那由用户决定。 */
  markShown(progress, cardId) {
    const e = ensureEntry(progress, cardId);
    e[P.SEEN]++;
    e[P.LAST] = this.now();
    if (!isFamiliar(e[P.STATE])) e[P.POOL]++;
  }

  /**
   * 从若干候选列表里去掉最近刚飘过的条目。要避开多少条按候选总数算（条目很少时没法避太多）。
   */
  #withoutRecent(...lists) {
    const total = lists.reduce((sum, list) => sum + list.length, 0);
    const keep = Math.min(this.recentSize, Math.floor(total / 2));
    if (keep <= 0) return lists;
    const blocked = new Set(this.recent.slice(-keep));
    const filtered = lists.map((list) => list.filter((item) => !blocked.has(item.card.id)));
    return filtered.some((list) => list.length) ? filtered : lists;
  }
}
