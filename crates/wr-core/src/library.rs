//! 词库内容（library.json）和学习进度（progress.json）（原 `src/main/library.js`）。
//!
//! 两者分开存：内容很少变，进度每飘一条弹幕就变一次。
//! JS 版在内容或状态变化时发出 'change' 事件；这里改成攒一个标记，由应用用 [`Library::take_changed`] 取走后去刷新界面。
//! 「稍后保存」也不自己开定时器：应用的事件循环看 [`Library::due`]，到点调 [`Library::flush_due`]，退出前调 [`Library::flush`]。

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use chrono::{Local, LocalResult, TimeZone};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::defaults::{state as STATE, DECK_COLORS};
use crate::js;
use crate::parse_import::js_extra::{js_string, number_to_string, truthy};
use crate::pitch::clean_accent;
use crate::scheduler::{
    count_states, due_of, empty_progress, is_returning, migrate_entry, set_card_state, stage_of,
    state_of, Counts, Daily, Entry, Progress, P, PROGRESS_VERSION,
};
use crate::speech_text::{detect_language, is_speech_lang};
use crate::store::JsonFile;

/// 一个词库最多这么多张卡片
pub const MAX_CARDS_PER_DECK: usize = 200_000;
/// 每日统计留多少天
const DAILY_KEEP_DAYS: i64 = 120;
const DAY_MS: i64 = 86_400_000;

static HEX_COLOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").expect("color regex"));
static DAY_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$").expect("day regex"));

/// 词库颜色的写法：`#34d399`（不分大小写）
pub fn is_hex_color(value: &str) -> bool {
    HEX_COLOR_RE.is_match(value)
}

/// 一张卡片。没有音调的卡片上不留 accent 这个字段。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Card {
    pub id: String,
    pub front: String,
    pub reading: String,
    pub back: String,
    pub example: String,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

/// 一个词库。字段名和 library.json 里的一样。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deck {
    pub id: String,
    pub name: String,
    pub color: String,
    pub enabled: bool,
    /// 朗读语言：'auto'（按内容猜）或者 speech_text::SPEECH_LANGS 里的一个
    pub lang: String,
    #[serde(serialize_with = "js::ser_num")]
    pub created_at: f64,
    pub cards: Vec<Card>,
}

/// [`clean_card_input`] 规整出来的卡片内容（不带 id）
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CardInput {
    pub front: String,
    pub reading: String,
    pub back: String,
    pub example: String,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

impl CardInput {
    fn into_card(self, id: String) -> Card {
        Card {
            id,
            front: self.front,
            reading: self.reading,
            back: self.back,
            example: self.example,
            note: self.note,
            accent: self.accent,
        }
    }
}

/// 来自界面、导入文件或磁盘的卡片内容，规整成合法的 { front, reading, back, example, note }；
/// 没有正面就返回 None。老版本存下来的卡片没有 reading / example，读出来就是空字符串。
/// 日语词还可以带 accent（音调，见 pitch.rs）；没有音调的卡片上不留这个字段。
pub fn clean_card_input(input: &Value) -> Option<CardInput> {
    let front = js::text(input.get("front"), 200);
    if front.is_empty() {
        return None;
    }
    let accent = clean_accent(input.get("accent"));
    Some(CardInput {
        front,
        reading: js::text(input.get("reading"), 200),
        back: js::text(input.get("back"), 2000),
        example: js::text(input.get("example"), 1000),
        note: js::text(input.get("note"), 2000),
        accent: (!accent.is_empty()).then_some(accent),
    })
}

/// 本地时间的日期：`2026-11-06`（每日统计的键）
pub fn day_key(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms) {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => t.format("%Y-%m-%d").to_string(),
        LocalResult::None => String::from("1970-01-01"),
    }
}

/// 给页面的词库列表里的一项
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeckSummary {
    pub id: String,
    pub name: String,
    pub color: String,
    pub enabled: bool,
    pub lang: String,
    pub speech_lang: String,
    pub counts: Counts,
}

/// 给页面的卡片列表里的一项：卡片内容加上学习进度。
/// state：已眼熟 / 未眼熟（未眼熟分正在轮换的和还没轮到的）；stage：标过几次已眼熟；
/// due：已眼熟的什么时候返生；returning：是以前眼熟过、返生回来的
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CardView {
    #[serde(flatten)]
    pub card: Card,
    pub state: i64,
    #[serde(serialize_with = "js::ser_num")]
    pub seen: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub last: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub stage: f64,
    #[serde(serialize_with = "js::ser_num")]
    pub due: f64,
    pub returning: bool,
}

/// `add_cards` 的结果
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AddResult {
    pub added: usize,
    pub skipped: usize,
    pub cards: Vec<Card>,
}

/// `move_cards` 的结果。moved：离开原词库的有几张；merged：其中几张是和目标词库里已有的并成了一张
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MoveResult {
    pub moved: usize,
    pub merged: usize,
}

#[derive(Serialize)]
struct LibraryData<'a> {
    version: i64,
    decks: &'a [Deck],
}

type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

pub struct Library {
    lib_file: JsonFile,
    prog_file: JsonFile,
    decks: Vec<Deck>,
    progress: Progress,
    /// library.json 原来不存在（第一次运行）
    pub is_first_run: bool,
    changed: bool,
    /// 「自动」语言的词库猜出来的语言：词库 id → (当时的卡片数, 语言)。卡片数变了就重猜
    lang_cache: Mutex<HashMap<String, (usize, String)>>,
    clock: Clock,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("dir", &self.lib_file.path.parent())
            .field("decks", &self.decks.len())
            .field("is_first_run", &self.is_first_run)
            .finish()
    }
}

impl Library {
    /// 数据目录下的 library.json、progress.json。还没读，读要调 [`Library::load`]。
    pub fn new(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Library {
            lib_file: JsonFile::new(dir.join("library.json"), true),
            prog_file: JsonFile::new(dir.join("progress.json"), false),
            decks: Vec::new(),
            progress: empty_progress(),
            is_first_run: false,
            changed: false,
            lang_cache: Mutex::new(HashMap::new()),
            clock: Box::new(js::now_ms),
        }
    }

    /// 换掉时钟（毫秒时间戳）。测试用。
    pub fn set_clock(&mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        self.clock = Box::new(clock);
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    pub fn load(&mut self) {
        self.is_first_run = !self.lib_file.exists();

        let raw_lib = self
            .lib_file
            .load()
            .unwrap_or_else(|| serde_json::json!({ "version": 1, "decks": [] }));
        let empty = Vec::new();
        let raw_decks = match raw_lib.get("decks") {
            Some(Value::Array(list)) => list,
            _ => &empty,
        };
        let now = self.now();
        let decks: Vec<Deck> = raw_decks
            .iter()
            .filter(|d| d.is_object() || d.is_array())
            .enumerate()
            .map(|(i, d)| Deck {
                id: non_empty(js::text(d.get("id"), 40)).unwrap_or_else(js::new_id),
                name: non_empty(js::text(d.get("name"), 80))
                    .unwrap_or_else(|| tr("未命名词库", "Untitled deck").to_string()),
                color: match d.get("color") {
                    Some(Value::String(c)) if is_hex_color(c) => c.clone(),
                    _ => DECK_COLORS[i % DECK_COLORS.len()].to_string(),
                },
                enabled: d.get("enabled") != Some(&Value::Bool(false)),
                lang: match d.get("lang") {
                    Some(Value::String(l)) if is_speech_lang(l) => l.clone(),
                    _ => "auto".to_string(),
                },
                created_at: match d.get("createdAt") {
                    Some(Value::Number(n)) => n.as_f64().unwrap_or(now as f64),
                    _ => now as f64,
                },
                cards: match d.get("cards") {
                    Some(Value::Array(cards)) => cards
                        .iter()
                        .filter_map(|c| {
                            let card = clean_card_input(c)?;
                            let id =
                                non_empty(js::text(c.get("id"), 40)).unwrap_or_else(js::new_id);
                            Some(card.into_card(id))
                        })
                        .collect(),
                    _ => Vec::new(),
                },
            })
            .collect();
        self.decks = decks;

        // 文件不存在、或者坏了被挪到一边：和 JS 版一样当它是一份空的新版本进度
        let raw_prog = self.prog_file.load().unwrap_or_else(
            || serde_json::json!({ "version": PROGRESS_VERSION, "cards": {}, "daily": {} }),
        );
        let mut progress = empty_progress();
        let alive: HashSet<&str> = self
            .decks
            .iter()
            .flat_map(|d| d.cards.iter().map(|c| c.id.as_str()))
            .collect();
        // 版本 1 的进度里有四种状态（还有自动判的「已眼熟」和「已掌握」），载入时换算成现在的两种
        let old_version = match js::number(raw_prog.get("version")) {
            Some(n) if n != 0.0 => n,
            _ => 1.0,
        };
        let outdated = old_version < PROGRESS_VERSION as f64;
        if outdated && self.prog_file.exists() {
            // 换算是单向的：先把老文件原样留一份（已经留过就不覆盖），万一想找回原来的状态还有据可查
            let backup = backup_path(&self.prog_file.path, old_version);
            if !backup.exists() {
                if let Err(err) = fs::copy(&self.prog_file.path, &backup) {
                    eprintln!("[library] 备份老的学习进度失败：{err}");
                }
            }
        }
        let raw_cards = raw_prog.get("cards");
        for (id, e) in object_entries(raw_cards) {
            // 顺手清掉已删除卡片留下的记录
            let Value::Array(e) = e else { continue };
            if !alive.contains(id.as_str()) {
                continue;
            }
            // 后两项（标过几次已眼熟、什么时候返生）是后来加的，最早的数据里没有：当 0
            let state = match e.first().and_then(Value::as_f64) {
                Some(s) if [0.0, 1.0, 2.0, 3.0].contains(&s) => s,
                _ => STATE::NEW as f64,
            };
            let nonneg_int = |i: usize| f64::from(js::to_int32(e.get(i)).max(0));
            let or_zero = |i: usize| match js::number(e.get(i)) {
                Some(n) if n != 0.0 => n,
                _ => 0.0,
            };
            let mut entry = Entry([
                state,
                nonneg_int(P::SEEN),
                nonneg_int(P::POOL),
                or_zero(P::LAST),
                nonneg_int(P::STAGE),
                or_zero(P::DUE).max(0.0),
            ]);
            if outdated {
                entry = migrate_entry(&entry.0, now);
            } else if entry[P::STATE] == 3.0 {
                // 现在的版本里不该有 3 了；万一有，当已眼熟
                entry[P::STATE] = STATE::FAMILIAR as f64;
            }
            progress.cards.insert(id, entry);
        }
        let raw_daily = raw_prog.get("daily");
        let cutoff = day_key(now - DAILY_KEEP_DAYS * DAY_MS);
        for (day, v) in object_entries(raw_daily) {
            let is_object = v.is_object() || v.is_array();
            if !DAY_KEY_RE.is_match(&day) || day < cutoff || !is_object {
                continue;
            }
            // familiar：这一天用户标了多少条已眼熟（老数据里叫 mastered，是当时标的「已掌握」）
            let familiar = match js::to_int32(v.get("familiar")) {
                0 => js::to_int32(v.get("mastered")),
                n => n,
            };
            progress.daily.insert(
                day,
                Daily {
                    shown: i64::from(js::to_int32(v.get("shown"))),
                    familiar: i64::from(familiar),
                },
            );
        }
        self.progress = progress;
        // 换算过的尽快存下来，免得每次启动都重新换算（「已掌握」换成已眼熟时返生的日子是按当时算的）
        if outdated && raw_cards.is_some_and(truthy) {
            self.prog_file.save_soon(1000);
        }
    }

    pub fn decks(&self) -> &[Deck] {
        &self.decks
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// 调度器要直接改进度（进池、返生、记一次出现）。改完记一次出现之后调 [`Library::record_shown`] 才会存盘。
    pub fn progress_mut(&mut self) -> &mut Progress {
        &mut self.progress
    }

    /// 调度器挑词时同时要读词库、改进度：`scheduler.pick(decks, progress, settings)`
    pub fn decks_and_progress_mut(&mut self) -> (&[Deck], &mut Progress) {
        (&self.decks, &mut self.progress)
    }

    /// 有没有发生过变化（内容或学习状态），取走后清零。JS 版的 'change' 事件。
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    // ───────── 读取 ─────────

    pub fn summaries(&self) -> Vec<DeckSummary> {
        self.decks
            .iter()
            .map(|d| DeckSummary {
                id: d.id.clone(),
                name: d.name.clone(),
                color: d.color.clone(),
                enabled: d.enabled,
                lang: d.lang.clone(),
                speech_lang: self.speech_lang(d),
                counts: count_states(&d.cards, &self.progress),
            })
            .collect()
    }

    /// 这个词库朗读时用什么语言：用户指定的，或者（「自动」时）按内容猜的。
    pub fn speech_lang(&self, deck: &Deck) -> String {
        if deck.lang != "auto" {
            return deck.lang.clone();
        }
        // 猜一次要扫一遍卡片；卡片数量没变就沿用上次的结果
        let mut cache = self
            .lang_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((count, lang)) = cache.get(&deck.id) {
            if *count == deck.cards.len() {
                return lang.clone();
            }
        }
        let pairs: Vec<(&str, &str)> = deck
            .cards
            .iter()
            .map(|c| (c.front.as_str(), c.reading.as_str()))
            .collect();
        let lang = detect_language(&pairs);
        cache.insert(deck.id.clone(), (deck.cards.len(), lang.clone()));
        lang
    }

    pub fn deck(&self, deck_id: &str) -> Option<&Deck> {
        self.decks.iter().find(|d| d.id == deck_id)
    }

    fn deck_index(&self, deck_id: &str) -> Option<usize> {
        self.decks.iter().position(|d| d.id == deck_id)
    }

    /// 词库里的卡片，带上学习进度。没有这个词库返回空列表。
    pub fn cards(&self, deck_id: &str) -> Vec<CardView> {
        let Some(deck) = self.deck(deck_id) else {
            return Vec::new();
        };
        deck.cards
            .iter()
            .map(|c| {
                let e = self.progress.cards.get(&c.id);
                CardView {
                    card: c.clone(),
                    state: state_of(&self.progress, &c.id),
                    seen: e.map_or(0.0, |e| e[P::SEEN]),
                    last: e.map_or(0.0, |e| e[P::LAST]),
                    stage: stage_of(e),
                    due: due_of(e),
                    returning: is_returning(e),
                }
            })
            .collect()
    }

    pub fn find_card(&self, card_id: &str) -> Option<(&Deck, &Card)> {
        self.decks
            .iter()
            .find_map(|d| d.cards.iter().find(|c| c.id == card_id).map(|c| (d, c)))
    }

    /// 今天飘了几条、标了几条已眼熟
    pub fn today(&self) -> Daily {
        self.progress
            .daily
            .get(&day_key(self.now()))
            .copied()
            .unwrap_or_default()
    }

    // ───────── 词库 ─────────

    /// 新建词库。input：`{ name, color }`（页面传来的，可能是坏的）。
    pub fn create_deck(&mut self, input: &Value) -> &Deck {
        let used: HashSet<&str> = self.decks.iter().map(|d| d.color.as_str()).collect();
        let color = match input.get("color") {
            Some(Value::String(c)) if is_hex_color(c) => c.clone(),
            _ => DECK_COLORS
                .iter()
                .find(|c| !used.contains(**c))
                .unwrap_or(&DECK_COLORS[self.decks.len() % DECK_COLORS.len()])
                .to_string(),
        };
        let deck = Deck {
            id: js::new_id(),
            name: non_empty(js::text(input.get("name"), 80))
                .unwrap_or_else(|| tr("未命名词库", "Untitled deck").to_string()),
            color,
            enabled: true,
            lang: "auto".to_string(),
            created_at: self.now() as f64,
            cards: Vec::new(),
        };
        self.decks.push(deck);
        self.content_changed();
        self.decks.last().expect("just pushed")
    }

    /// 改词库的名字、颜色、开关、朗读语言。patch 里不合法的项不理。没有这个词库返回 None。
    pub fn update_deck(&mut self, deck_id: &str, patch: &Value) -> Option<&Deck> {
        let index = self.deck_index(deck_id)?;
        let deck = &mut self.decks[index];
        if let Some(Value::String(_)) = patch.get("name") {
            let name = js::text(patch.get("name"), 80);
            if !name.is_empty() {
                deck.name = name;
            }
        }
        if let Some(Value::String(c)) = patch.get("color") {
            if is_hex_color(c) {
                deck.color = c.clone();
            }
        }
        if let Some(Value::Bool(b)) = patch.get("enabled") {
            deck.enabled = *b;
        }
        if let Some(Value::String(l)) = patch.get("lang") {
            if is_speech_lang(l) {
                deck.lang = l.clone();
            }
        }
        self.content_changed();
        Some(&self.decks[index])
    }

    pub fn delete_deck(&mut self, deck_id: &str) -> bool {
        let Some(index) = self.deck_index(deck_id) else {
            return false;
        };
        let deck = self.decks.remove(index);
        let ids: HashSet<&str> = deck.cards.iter().map(|c| c.id.as_str()).collect();
        self.progress.cards.retain(|k, _| !ids.contains(k.as_str()));
        self.lang_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&deck.id);
        self.prog_file.save_soon(1000);
        self.content_changed();
        true
    }

    // ───────── 卡片 ─────────

    /// 往词库里加卡片。inputs 是卡片内容的数组（页面传来的，可能是坏的）。
    /// skip_existing：跳过正面与已有条目相同的（不区分大小写）
    pub fn add_cards(&mut self, deck_id: &str, inputs: &Value, skip_existing: bool) -> AddResult {
        let (Some(index), Value::Array(inputs)) = (self.deck_index(deck_id), inputs) else {
            return AddResult::default();
        };
        let deck = &mut self.decks[index];
        let mut existing: Option<HashSet<String>> =
            skip_existing.then(|| deck.cards.iter().map(|c| c.front.to_lowercase()).collect());
        let mut created = Vec::new();
        let mut skipped = 0;
        for input in inputs {
            let Some(card) = clean_card_input(input) else {
                skipped += 1;
                continue;
            };
            if deck.cards.len() >= MAX_CARDS_PER_DECK {
                skipped += 1;
                continue;
            }
            if let Some(existing) = existing.as_mut() {
                let key = card.front.to_lowercase();
                if existing.contains(&key) {
                    skipped += 1;
                    continue;
                }
                existing.insert(key);
            }
            let full = card.into_card(js::new_id());
            deck.cards.push(full.clone());
            created.push(full);
        }
        if !created.is_empty() {
            self.content_changed();
        }
        AddResult {
            added: created.len(),
            skipped,
            cards: created,
        }
    }

    /// 改一张卡片的内容。patch 盖在原来的内容上再规整一遍；规整后没有正面、或者没有这张卡片返回 None。
    pub fn update_card(&mut self, deck_id: &str, card_id: &str, patch: &Value) -> Option<&Card> {
        let index = self.deck_index(deck_id);
        let position = index.and_then(|i| self.decks[i].cards.iter().position(|c| c.id == card_id));
        // { ...card, ...patch }
        let mut merged = match position {
            Some(p) => match serde_json::to_value(&self.decks[index?].cards[p]) {
                Ok(Value::Object(map)) => map,
                _ => Map::new(),
            },
            None => Map::new(),
        };
        if let Value::Object(patch) = patch {
            for (k, v) in patch {
                merged.insert(k.clone(), v.clone());
            }
        }
        let next = clean_card_input(&Value::Object(merged));
        let (Some(index), Some(position), Some(next)) = (index, position, next) else {
            return None;
        };
        let card = &mut self.decks[index].cards[position];
        card.front = next.front;
        card.reading = next.reading;
        card.back = next.back;
        card.example = next.example;
        card.note = next.note;
        // 音调被清掉了（或者换成了不合法的）：字段不留
        card.accent = next.accent;
        self.content_changed();
        Some(&self.decks[index].cards[position])
    }

    /// 删卡片（连同学习进度）。card_ids 是页面传来的 id 数组。返回删了几张。
    pub fn delete_cards(&mut self, deck_id: &str, card_ids: &Value) -> usize {
        let Value::Array(ids) = card_ids else {
            return 0;
        };
        let matching: HashSet<String> = ids
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        // JS 里 `delete progress.cards[id]` 会把 id 转成字符串
        let keys: HashSet<String> = ids.iter().map(js_string).collect();
        self.delete_cards_inner(deck_id, &matching, &keys)
    }

    /// 同 [`Library::delete_cards`]，给 Rust 这边的调用者（收件箱）用。
    pub fn delete_card_ids(&mut self, deck_id: &str, card_ids: &[String]) -> usize {
        let ids: HashSet<String> = card_ids.iter().cloned().collect();
        self.delete_cards_inner(deck_id, &ids, &ids)
    }

    fn delete_cards_inner(
        &mut self,
        deck_id: &str,
        matching: &HashSet<String>,
        progress_keys: &HashSet<String>,
    ) -> usize {
        let Some(index) = self.deck_index(deck_id) else {
            return 0;
        };
        let deck = &mut self.decks[index];
        let before = deck.cards.len();
        deck.cards.retain(|c| !matching.contains(&c.id));
        let removed = before - deck.cards.len();
        // 和 JS 一样：点了名的 id 的进度都删掉（哪怕那张卡片不在这个词库里）
        if !progress_keys.is_empty() {
            self.progress
                .cards
                .retain(|k, _| !progress_keys.contains(k));
        }
        if removed > 0 {
            self.prog_file.save_soon(1000);
            self.content_changed();
        }
        removed
    }

    /// 把卡片从一个词库挪到另一个词库。卡片还是那一张（id 不变），所以学习进度跟着它走。
    /// 目标词库里已经有正面相同的（不区分大小写）：两张并成一张，留学得久的那张
    /// （标过已眼熟的次数多的；一样多就看谁出现得多；还一样就留目标词库里原来那张），另一张连同它的进度删掉。
    /// 目标词库满了的话，剩下的留在原来的词库里。
    pub fn move_cards(
        &mut self,
        from_deck_id: &str,
        to_deck_id: &str,
        card_ids: &[String],
    ) -> MoveResult {
        let (Some(from), Some(to)) = (self.deck_index(from_deck_id), self.deck_index(to_deck_id))
        else {
            return MoveResult::default();
        };
        if from == to {
            return MoveResult::default();
        }
        let wanted: HashSet<&str> = card_ids.iter().map(String::as_str).collect();
        let entries = &self.progress.cards;
        // 并掉的那一张的进度最后一起删（一张一张删的话，进度很多时太慢）；删之前查到它就当没有
        let mut losers: HashSet<String> = HashSet::new();
        let rank = |losers: &HashSet<String>, id: &str| {
            let e = if losers.contains(id) {
                None
            } else {
                entries.get(id)
            };
            let seen = e.map_or(0.0, |e| e[P::SEEN]);
            (stage_of(e), if seen.is_nan() { 0.0 } else { seen })
        };
        let from_cards = std::mem::take(&mut self.decks[from].cards);
        let to_cards = &mut self.decks[to].cards;
        let mut there: HashMap<String, usize> = HashMap::new();
        for (i, c) in to_cards.iter().enumerate() {
            there.insert(c.front.to_lowercase(), i);
        }
        let mut left = Vec::new();
        let mut moved = 0;
        let mut merged = 0;
        for card in from_cards.iter() {
            let key = card.front.to_lowercase();
            let at = there.get(&key).copied();
            if !wanted.contains(card.id.as_str())
                || (at.is_none() && to_cards.len() >= MAX_CARDS_PER_DECK)
            {
                left.push(card.clone());
                continue;
            }
            moved += 1;
            let Some(at) = at else {
                there.insert(key, to_cards.len());
                to_cards.push(card.clone());
                continue;
            };
            merged += 1;
            let (stage, seen) = rank(&losers, &card.id);
            let (stage_there, seen_there) = rank(&losers, &to_cards[at].id);
            let better = stage > stage_there || (stage == stage_there && seen > seen_there);
            let loser = if better {
                std::mem::replace(&mut to_cards[at], card.clone()).id
            } else {
                card.id.clone()
            };
            losers.insert(loser);
        }
        if !losers.is_empty() {
            self.progress.cards.retain(|k, _| !losers.contains(k));
        }
        if moved == 0 {
            self.decks[from].cards = from_cards;
            return MoveResult { moved, merged };
        }
        self.decks[from].cards = left;
        if merged > 0 {
            self.prog_file.save_soon(1000);
        }
        self.content_changed();
        MoveResult { moved, merged }
    }

    // ───────── 进度 ─────────

    /// 批量标成已眼熟（STATE::FAMILIAR）或未眼熟（STATE::LEARNING）。只处理这个词库里确实存在的卡片。
    /// card_ids、state 是页面传来的。返回改了几张。
    pub fn set_states(&mut self, deck_id: &str, card_ids: &Value, state: &Value) -> usize {
        let (Some(index), Value::Array(ids)) = (self.deck_index(deck_id), card_ids) else {
            return 0;
        };
        let state = match state.as_f64() {
            Some(s) if s == STATE::LEARNING as f64 => STATE::LEARNING,
            Some(s) if s == STATE::FAMILIAR as f64 => STATE::FAMILIAR,
            _ => return 0,
        };
        let wanted: HashSet<&str> = ids.iter().filter_map(Value::as_str).collect();
        let targets: Vec<String> = self.decks[index]
            .cards
            .iter()
            .filter(|c| wanted.contains(c.id.as_str()))
            .map(|c| c.id.clone())
            .collect();
        let mut changed = 0;
        for id in targets {
            if self.set_state(&id, state) {
                changed += 1;
            }
        }
        if changed > 0 {
            self.progress_changed();
        }
        changed
    }

    /// 弹幕悬停卡片上的「已眼熟」（也可以标回未眼熟）。
    pub fn mark_card(&mut self, card_id: &str, state: i64) -> bool {
        if self.find_card(card_id).is_none() {
            return false;
        }
        let changed = self.set_state(card_id, state);
        if changed {
            self.progress_changed();
        }
        changed
    }

    /// 一张卡片此刻的学习进度（一份拷贝；还没有记录就是 None）。标已眼熟之前先留一份，撤销时用。
    pub fn snapshot(&self, card_id: &str) -> Option<Entry> {
        self.progress.cards.get(card_id).copied()
    }

    /// 撤销刚才标的「已眼熟」：进度恢复成标之前的样子（见 [`Library::snapshot`]），今天标了几条也减回去。
    /// 这张卡片现在不是已眼熟（别处已经改过了）就不动。
    pub fn unmark_familiar(&mut self, card_id: &str, before: Option<&Entry>) -> bool {
        if self.find_card(card_id).is_none() || state_of(&self.progress, card_id) != STATE::FAMILIAR
        {
            return false;
        }
        match before {
            Some(entry) => {
                self.progress.cards.insert(card_id.to_string(), *entry);
            }
            None => {
                self.progress.cards.shift_remove(card_id);
            }
        }
        let key = day_key(self.now());
        if let Some(today) = self.progress.daily.get_mut(&key) {
            if today.familiar > 0 {
                today.familiar -= 1;
            }
        }
        self.progress_changed();
        true
    }

    pub fn reset_deck(&mut self, deck_id: &str) -> bool {
        let Some(deck) = self.deck(deck_id) else {
            return false;
        };
        let ids: HashSet<String> = deck.cards.iter().map(|c| c.id.clone()).collect();
        self.progress.cards.retain(|k, _| !ids.contains(k));
        self.progress_changed();
        true
    }

    /// 调度器直接改了 progress（记一次曝光）之后调用。
    pub fn record_shown(&mut self) {
        let key = day_key(self.now());
        self.progress.daily.entry(key).or_default().shown += 1;
        self.prog_file.save_soon(5000);
    }

    /// 两个文件里最早该写的时刻（没有要写的就是 None）。
    pub fn due(&self) -> Option<Instant> {
        match (self.lib_file.due(), self.prog_file.due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// 到点了的写下去。
    pub fn flush_due(&mut self, now: Instant) {
        if self.lib_file.is_due(now) {
            self.lib_file.flush(&LibraryData {
                version: 1,
                decks: &self.decks,
            });
        }
        if self.prog_file.is_due(now) {
            self.prog_file.flush(&self.progress);
        }
    }

    /// 有修改的全写下去（退出前）。
    pub fn flush(&mut self) {
        self.lib_file.flush(&LibraryData {
            version: 1,
            decks: &self.decks,
        });
        self.prog_file.flush(&self.progress);
    }

    fn set_state(&mut self, card_id: &str, state: i64) -> bool {
        let now = self.now();
        if !set_card_state(&mut self.progress, card_id, state, now) {
            return false;
        }
        if state == STATE::FAMILIAR {
            self.progress
                .daily
                .entry(day_key(now))
                .or_default()
                .familiar += 1;
        }
        true
    }

    fn content_changed(&mut self) {
        self.lib_file.save_soon(400);
        self.changed = true;
    }

    fn progress_changed(&mut self) {
        self.prog_file.save_soon(400);
        self.changed = true;
    }
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// `progress.json` → `progress.v1.json`
fn backup_path(file: &Path, version: f64) -> PathBuf {
    let text = file.to_string_lossy();
    let base = text.strip_suffix(".json").unwrap_or(&text);
    let suffix = if text.ends_with(".json") { ".json" } else { "" };
    if suffix.is_empty() {
        return file.to_path_buf();
    }
    PathBuf::from(format!("{base}.v{}{suffix}", number_to_string(version)))
}

/// `Object.entries(value)`（value 是对象或数组时；别的给空）。键的顺序和 JS 一样。
fn object_entries(value: Option<&Value>) -> Vec<(String, &Value)> {
    match value {
        Some(Value::Object(map)) => crate::parse_import::js_extra::js_key_order(map.iter())
            .into_iter()
            .map(|(k, v)| (k.clone(), v))
            .collect(),
        Some(Value::Array(list)) => list
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    }
}
