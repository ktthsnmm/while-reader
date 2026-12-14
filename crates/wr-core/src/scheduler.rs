//! 决定「下一条弹幕飘谁」（原 `src/shared/scheduler.js`）。纯逻辑，不碰窗口，方便单元测试。
//!
//! 一条内容只有两种状态：未眼熟、已眼熟。眼熟不眼熟由用户自己说了算（在弹幕的悬停卡片上、或者在词库页里标），
//! 应用不替用户判断——以前「飘够多少次就自动算眼熟」的做法、以及另外一档「已掌握」都去掉了。
//!
//! 「脸熟轮换」的思路：背一个大词库时，如果每次都在几千个词里均匀随机，同一个词要隔好几个小时
//! 才会再见一面，根本混不熟。所以未眼熟的里面只让一小批（轮换池）反复出现：
//!   - 刚进池的头几次出现得密一些，之后池里各条机会均等；
//!   - 用户把哪一条标成「已眼熟」，它就退出轮换，腾出的位置由还没轮到的补上；
//!   - 已眼熟的偶尔也会飘出来露个面（每次出词有一小部分机会抽到它们），状态不变，只是让人再瞟一眼；
//!     要是一条未眼熟的都没有了，就照常飘已眼熟的；
//!   - 已眼熟的会「返生」：眼熟了不等于记住了，按艾宾浩斯遗忘曲线上的复习点（隔 1、2、4、7、15、30 天……）
//!     变回未眼熟、回到轮换池里。还认识就再标一次已眼熟，下一次返生隔得更久；不认识了就让它接着飘。

use std::collections::HashSet;
use std::ops::{Deref, DerefMut};

use indexmap::IndexMap;
use serde::ser::{SerializeMap, SerializeSeq, SerializeStruct};
use serde::{Serialize, Serializer};

use crate::defaults::{state as STATE, Settings};
use crate::js;
use crate::library::{Card, Deck};
use crate::parse_import::js_extra::js_key_order;

/// `progress.cards[cardId]` 是一个数组，下标含义如下（用数组是为了让 progress.json 小一些）：
///   STATE 状态、SEEN 一共出现过几次、POOL 这一轮在池里出现过几次、LAST 上次出现的时刻、
///   STAGE 用户标过几次已眼熟、DUE 什么时候返生（只在「已眼熟」时有意义）。
/// 最早的版本存的只有前四项，后两项读不到时当 0。
pub struct P;

impl P {
    pub const STATE: usize = 0;
    pub const SEEN: usize = 1;
    pub const POOL: usize = 2;
    pub const LAST: usize = 3;
    pub const STAGE: usize = 4;
    pub const DUE: usize = 5;
}

/// progress.json 的版本。2 起只有未眼熟 / 已眼熟两种状态，老数据在载入时换算（见 [`migrate_entry`]）。
pub const PROGRESS_VERSION: i64 = 2;

const DAY: f64 = 24.0 * 3_600_000.0;

/// 刚进轮换池（或者刚返生回来）的头这么几次出现得密一些
const FRESH_VIEWS: f64 = 8.0;
/// 每次出词，有这么大的机会抽一条已眼熟的出来露个面（有已眼熟的才抽）
pub const FAMILIAR_CHANCE: f64 = 0.1;
/// 密多少：刚进池时被抽中的机会是池里老面孔的 1 + FRESH_BOOST 倍，之后一次次回落到一样
const FRESH_BOOST: f64 = 2.0;

/// 艾宾浩斯遗忘曲线上的复习点：一条内容标成已眼熟之后隔多少天返生。第一次隔 1 天，第二次隔 2 天……
/// 用完了就一直按最后一个来。曲线上更靠前的几个点（5 分钟、30 分钟、12 小时）不用单独安排：
/// 还在轮换池里的时候它本来就在反复出现。
pub const REVIVE_DAYS: [f64; 9] = [1.0, 2.0, 4.0, 7.0, 15.0, 30.0, 60.0, 120.0, 180.0];

/// 一张卡片的学习进度：6 个数，存进 progress.json 时是一个数组（整数不带小数点，和 JS 写出来的一样）。
/// 下标见 [`P`]。用 f64 是因为 JS 里都是 number，老文件里可能有小数，原样读进来、原样写回去。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entry(pub [f64; 6]);

impl Deref for Entry {
    type Target = [f64; 6];
    fn deref(&self) -> &[f64; 6] {
        &self.0
    }
}

impl DerefMut for Entry {
    fn deref_mut(&mut self) -> &mut [f64; 6] {
        &mut self.0
    }
}

impl From<[f64; 6]> for Entry {
    fn from(values: [f64; 6]) -> Self {
        Entry(values)
    }
}

impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(6))?;
        for n in self.0 {
            seq.serialize_element(&js::num_value(n))?;
        }
        seq.end()
    }
}

/// 一天的统计：飘了几条、用户标了几条已眼熟
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Daily {
    pub shown: i64,
    pub familiar: i64,
}

/// 整份学习进度（progress.json）：`{ version, cards: { 卡片 id: [6 个数] }, daily: { "2026-11-06": { shown, familiar } } }`
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub version: i64,
    pub cards: IndexMap<String, Entry>,
    pub daily: IndexMap<String, Daily>,
}

impl Default for Progress {
    fn default() -> Self {
        empty_progress()
    }
}

/// 写出来和 JS 的 `JSON.stringify(progress)` 一样：JS 对象里像数组下标的键（"12"）排在最前面、按数值从小到大，
/// 其余的按加进去的顺序。卡片 id 一般是随机串，只有手改过的 library.json 里才可能出现纯数字的 id。
impl Serialize for Progress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Ordered<'a, V>(&'a IndexMap<String, V>);
        impl<V: Serialize> Serialize for Ordered<'_, V> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let entries = js_key_order(self.0.iter());
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (k, v) in entries {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
        let mut s = serializer.serialize_struct("Progress", 3)?;
        s.serialize_field("version", &self.version)?;
        s.serialize_field("cards", &Ordered(&self.cards))?;
        s.serialize_field("daily", &Ordered(&self.daily))?;
        s.end()
    }
}

/// 第 stage 次标成已眼熟之后，隔多久返生（毫秒）。乱七八糟的输入（NaN、0、负数）当第一次。
pub fn revive_delay(stage: f64) -> f64 {
    let floored = stage.floor();
    // Math.floor(stage) || 1：NaN 和 0 都当 1
    let s = if floored.is_nan() || floored == 0.0 {
        1.0
    } else {
        floored
    };
    let index = s.max(1.0).min(REVIVE_DAYS.len() as f64) as usize - 1;
    REVIVE_DAYS[index] * DAY
}

/// 这条内容被标成已眼熟过几次（0 = 一次也没有）。
pub fn stage_of(entry: Option<&Entry>) -> f64 {
    let n = entry.map_or(f64::NAN, |e| e[P::STAGE]).floor();
    if n.is_nan() {
        0.0
    } else {
        n.max(0.0)
    }
}

/// 这个状态算不算已眼熟。未眼熟在内部分两种：正在轮换的（LEARNING）和还没轮到的（NEW）。
pub fn is_familiar(state: i64) -> bool {
    state == STATE::FAMILIAR
}

fn entry_state_is(entry: &Entry, state: i64) -> bool {
    entry[P::STATE] == state as f64
}

/// 已眼熟的这一条什么时候返生（毫秒时间戳）；不是已眼熟、或者没法安排时返回 0。
/// 没记这个时刻的（不该有，以防万一）按最后一次出现的时间往后推。
pub fn due_of(entry: Option<&Entry>) -> f64 {
    let Some(e) = entry else { return 0.0 };
    if !entry_state_is(e, STATE::FAMILIAR) {
        return 0.0;
    }
    if e[P::DUE] > 0.0 {
        return e[P::DUE];
    }
    if e[P::LAST] > 0.0 {
        let stage = stage_of(Some(e));
        e[P::LAST] + revive_delay(if stage == 0.0 { 1.0 } else { stage })
    } else {
        0.0
    }
}

/// 这一条是不是以前眼熟过、「返生」回来的（现在是未眼熟）。
pub fn is_returning(entry: Option<&Entry>) -> bool {
    entry.is_some_and(|e| entry_state_is(e, STATE::LEARNING) && stage_of(Some(e)) > 0.0)
}

pub fn empty_progress() -> Progress {
    Progress {
        version: PROGRESS_VERSION,
        cards: IndexMap::new(),
        daily: IndexMap::new(),
    }
}

fn ensure_entry<'a>(progress: &'a mut Progress, card_id: &str) -> &'a mut Entry {
    progress.cards.entry(card_id.to_string()).or_insert(Entry([
        STATE::NEW as f64,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
    ]))
}

pub fn state_of(progress: &Progress, card_id: &str) -> i64 {
    match progress.cards.get(card_id) {
        Some(e) if entry_state_is(e, STATE::FAMILIAR) => STATE::FAMILIAR,
        Some(e) if entry_state_is(e, STATE::LEARNING) => STATE::LEARNING,
        _ => STATE::NEW,
    }
}

/// 把老版本（版本 1）的一条进度换算成现在的两种状态。老版本里有四种：待轮换 0、轮换中 1、
/// 飘够次数自动判的「已眼熟」2、用户亲手标的「已掌握」3。
///   - 「已掌握」→ 已眼熟：这是用户自己说的。它原来的意思是「不再出现」，所以排到最长的那个间隔之后才返生；
///   - 自动判的「已眼熟」→ 未眼熟：那不是用户说的，留在轮换池里接着飘，由用户自己决定；
///   - 其余的本来就是未眼熟。以前自动返生攒下的次数不算数，清零。
///
/// `entry` 是已经规整过的 [状态, 出现次数, 池里次数, 上次出现, …]（可以只有前四项，缺的当 0）。
pub fn migrate_entry(entry: &[f64], now: i64) -> Entry {
    let get = |i: usize| entry.get(i).copied();
    let state = get(0);
    let seen = get(1).unwrap_or(0.0);
    let pool = get(2).unwrap_or(0.0);
    let last = get(3).unwrap_or(0.0);
    if state == Some(3.0) {
        let stage = REVIVE_DAYS.len() as f64;
        return Entry([
            STATE::FAMILIAR as f64,
            seen,
            0.0,
            last,
            stage,
            now as f64 + revive_delay(stage),
        ]);
    }
    if state == Some(2.0) {
        return Entry([STATE::LEARNING as f64, seen, 0.0, last, 0.0, 0.0]);
    }
    let s = if state == Some(1.0) {
        STATE::LEARNING
    } else {
        STATE::NEW
    };
    Entry([s as f64, seen, pool, last, 0.0, 0.0])
}

/// 用户改一条内容的状态：标成已眼熟、标回未眼熟，或者清掉记录（STATE::NEW）。
/// 返回有没有改动。
pub fn set_card_state(progress: &mut Progress, card_id: &str, state: i64, now: i64) -> bool {
    if state == STATE::NEW {
        return progress.cards.shift_remove(card_id).is_some();
    }
    let before = state_of(progress, card_id);
    if is_familiar(state) {
        if is_familiar(before) {
            return false;
        }
        let e = ensure_entry(progress, card_id);
        e[P::STATE] = STATE::FAMILIAR as f64;
        e[P::POOL] = 0.0;
        // 每确认一次眼熟，下一次返生隔得更久
        e[P::STAGE] = stage_of(Some(e)) + 1.0;
        e[P::DUE] = now as f64 + revive_delay(e[P::STAGE]);
        return true;
    }
    // 标成未眼熟。还没轮到的本来就是未眼熟，不用动；已眼熟的放回轮换池，遗忘曲线从头来
    if before == STATE::NEW {
        return false;
    }
    let e = ensure_entry(progress, card_id);
    let changed = is_familiar(before) || e[P::POOL] > 0.0 || stage_of(Some(e)) > 0.0;
    e[P::STATE] = STATE::LEARNING as f64;
    e[P::POOL] = 0.0;
    e[P::STAGE] = 0.0;
    e[P::DUE] = 0.0;
    changed
}

/// 一个词库里各有多少条。rotating：未眼熟的里面正在轮换的；returning：正在轮换的里面是返生回来的
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub total: usize,
    pub unfamiliar: usize,
    pub familiar: usize,
    pub rotating: usize,
    pub returning: usize,
}

pub fn count_states(cards: &[Card], progress: &Progress) -> Counts {
    let mut counts = Counts {
        total: cards.len(),
        ..Counts::default()
    };
    for card in cards {
        let state = state_of(progress, &card.id);
        if is_familiar(state) {
            counts.familiar += 1;
            continue;
        }
        counts.unfamiliar += 1;
        if state == STATE::LEARNING {
            counts.rotating += 1;
            if is_returning(progress.cards.get(&card.id)) {
                counts.returning += 1;
            }
        }
    }
    counts
}

/// 已眼熟的这一条要是到了返生的时候，就把它变回未眼熟、放回轮换（就地改）。返回返生了没有。
fn revive(entry: &mut Entry, now: f64) -> bool {
    let due = due_of(Some(entry));
    if due == 0.0 || due > now {
        return false;
    }
    entry[P::STATE] = STATE::LEARNING as f64;
    entry[P::POOL] = 0.0;
    entry[P::STAGE] = stage_of(Some(entry)).max(1.0);
    entry[P::DUE] = 0.0;
    true
}

/// [`Scheduler::pick`] 挑中的那一条
#[derive(Clone, Copy, Debug)]
pub struct Picked<'a> {
    pub deck: &'a Deck,
    pub card: &'a Card,
}

type Item<'a> = (&'a Deck, &'a Card);

fn weighted_pick<'a>(
    items: &[Item<'a>],
    weight_of: impl Fn(&Item<'a>) -> f64,
    rng: &mut dyn FnMut() -> f64,
) -> Item<'a> {
    let mut total = 0.0;
    let weights: Vec<f64> = items
        .iter()
        .map(|item| {
            let w = weight_of(item).max(0.0);
            total += w;
            w
        })
        .collect();
    if total <= 0.0 {
        return items[(rng() * items.len() as f64).floor() as usize];
    }
    let mut roll = rng() * total;
    for (i, w) in weights.iter().enumerate() {
        roll -= w;
        if roll < 0.0 {
            return items[i];
        }
    }
    items[items.len() - 1]
}

/// 随机数（返回 [0,1)）和时钟都可以换掉，测试里注入固定的。
pub struct Scheduler {
    rng: Box<dyn FnMut() -> f64 + Send>,
    now: Box<dyn FnMut() -> i64 + Send>,
    recent_size: usize,
    /// 最近飘过的卡片 id，用来避免同一条连着出现
    pub recent: Vec<String>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    /// 用系统的随机数和时钟，记最近 12 条。
    pub fn new() -> Self {
        use rand::Rng;
        Scheduler::with(|| rand::thread_rng().gen::<f64>(), js::now_ms, 12)
    }

    pub fn with(
        rng: impl FnMut() -> f64 + Send + 'static,
        now: impl FnMut() -> i64 + Send + 'static,
        recent_size: usize,
    ) -> Self {
        Scheduler {
            rng: Box::new(rng),
            now: Box::new(now),
            recent_size,
            recent: Vec::new(),
        }
    }

    /// 挑下一条。`progress` 会被就地修改（没轮到的进池、已眼熟的返生），但不会自己存盘——
    /// 和 JS 版一样，飘出来之后 [`Scheduler::mark_shown`] 加上 `Library::record_shown` 才存。
    /// 没有可飘的内容时返回 None。
    pub fn pick<'a>(
        &mut self,
        decks: &'a [Deck],
        progress: &mut Progress,
        settings: &Settings,
    ) -> Option<Picked<'a>> {
        let now = (self.now)() as f64;
        // 未眼熟、正在轮换的
        let mut pool: Vec<Item<'a>> = Vec::new();
        // 未眼熟、还没轮到的
        let mut fresh: Vec<Item<'a>> = Vec::new();
        // 已眼熟、还没到返生时候的
        let mut familiar: Vec<Item<'a>> = Vec::new();
        for deck in decks {
            if !deck.enabled {
                continue;
            }
            for card in &deck.cards {
                let mut state = state_of(progress, &card.id);
                if is_familiar(state) {
                    // 已眼熟的不出现，除非到了遗忘曲线上该复习的时候：返生，回到轮换里
                    let revived = settings.revive
                        && progress
                            .cards
                            .get_mut(&card.id)
                            .is_some_and(|e| revive(e, now));
                    if !revived {
                        familiar.push((deck, card));
                        continue;
                    }
                    state = STATE::LEARNING;
                }
                if state == STATE::LEARNING {
                    pool.push((deck, card));
                } else {
                    fresh.push((deck, card));
                }
            }
        }

        // 已眼熟的偶尔露个面：机会不大，状态也不动（它还是已眼熟，照样按遗忘曲线返生）
        // 一条未眼熟的都没有了（全标成已眼熟了）：那就照常飘已眼熟的，总比屏幕上什么都没有强
        let only_familiar = !familiar.is_empty() && pool.is_empty() && fresh.is_empty();
        let chosen = if only_familiar || (!familiar.is_empty() && (self.rng)() < FAMILIAR_CHANCE) {
            let seen = self.without_recent(familiar);
            seen[((self.rng)() * seen.len() as f64).floor() as usize]
        } else if settings.mode == "random" {
            pool.append(&mut fresh);
            let all = self.without_recent(pool);
            if all.is_empty() {
                return None;
            }
            all[((self.rng)() * all.len() as f64).floor() as usize]
        } else {
            let pool_seen = |progress: &Progress, item: &Item| {
                progress.cards.get(&item.1.id).map_or(0.0, |e| e[P::POOL])
            };
            let returning = |progress: &Progress, item: &Item| {
                u8::from(is_returning(progress.cards.get(&item.1.id)))
            };
            let pool_size = settings.pool_size.max(0) as usize;
            if pool.len() > pool_size {
                // 池子装不下（返生的回来了，或者用户把池子调小了）：返生的优先——复习拖不得，
                // 其余的按在池里出现过的次数排，老面孔留下。排在后面的先歇着，等用户把池里的标成已眼熟、有了空位再接着飘
                pool.sort_by(|a, b| {
                    returning(progress, b)
                        .cmp(&returning(progress, a))
                        .then_with(|| {
                            pool_seen(progress, b)
                                .partial_cmp(&pool_seen(progress, a))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                });
                pool.truncate(pool_size);
            }
            while pool.len() < pool_size && !fresh.is_empty() {
                let index = ((self.rng)() * fresh.len() as f64).floor() as usize;
                let item = fresh.remove(index);
                ensure_entry(progress, &item.1.id)[P::STATE] = STATE::LEARNING as f64;
                pool.push(item);
            }

            let pool_now = self.without_recent(pool);
            if pool_now.is_empty() {
                return None;
            }
            // 刚进池的头几次密一些，之后大家机会均等：不会因为总有新面孔进来，老是不眼熟的那几条反而见得少了
            let progress: &Progress = progress;
            weighted_pick(
                &pool_now,
                |item| 1.0 + FRESH_BOOST * (1.0 - pool_seen(progress, item) / FRESH_VIEWS).max(0.0),
                &mut *self.rng,
            )
        };

        self.recent.push(chosen.1.id.clone());
        if self.recent.len() > self.recent_size {
            self.recent.remove(0);
        }
        Some(Picked {
            deck: chosen.0,
            card: chosen.1,
        })
    }

    /// 弹幕确实飘出来之后调用：记一次出现。飘多少次都不会自动变成已眼熟，那由用户决定。
    pub fn mark_shown(&mut self, progress: &mut Progress, card_id: &str) {
        let now = (self.now)() as f64;
        let e = ensure_entry(progress, card_id);
        e[P::SEEN] += 1.0;
        e[P::LAST] = now;
        if !entry_state_is(e, STATE::FAMILIAR) {
            e[P::POOL] += 1.0;
        }
    }

    /// 从候选列表里去掉最近刚飘过的条目。要避开多少条按候选总数算（条目很少时没法避太多）。
    /// 去掉之后一条不剩的话，原样返回。
    fn without_recent<'a>(&self, list: Vec<Item<'a>>) -> Vec<Item<'a>> {
        let keep = self.recent_size.min(list.len() / 2);
        if keep == 0 {
            return list;
        }
        let blocked: HashSet<&str> = self.recent[self.recent.len().saturating_sub(keep)..]
            .iter()
            .map(String::as_str)
            .collect();
        let filtered: Vec<Item<'a>> = list
            .iter()
            .copied()
            .filter(|item| !blocked.contains(item.1.id.as_str()))
            .collect();
        if filtered.is_empty() {
            list
        } else {
            filtered
        }
    }
}
