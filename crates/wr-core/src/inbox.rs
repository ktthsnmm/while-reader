//! 收件箱（原 `src/main/inbox.js`）：别的程序把词库文件放进数据目录的 inbox/，这里收进同名词库。
//!
//! 为什么不让别的程序直接改 library.json：词库运行时整个放在内存里，每次保存都把文件整个重写，
//! 外面改的内容会被悄悄覆盖掉。
//!
//! 文件格式和「导出词库 → JSON」一样：`{ "name": "词库名", "cards": [{ front, reading, back, example, note }] }`。
//!   - 同名词库不存在就新建；正面和已有条目相同的跳过（已有卡片的内容和学习进度都不动）
//!   - 还可以带 `"remove": ["正面", …]`：把这个词库里正面相同的卡片删掉（连同学习进度）。
//!     一个文件里先删后加，所以同时给 remove 和 cards 就是「替换」
//!   - 还可以带 `"update": true`：cards 里正面和已有条目相同的不再跳过，而是把那张卡片的内容换成新的
//!     （读音、音调、背面、例句、备注），学习进度不动；正面是新的照常添加
//!   - 日语词的卡片可以带 "accent"（音调）：「0」「3」或「3,0」，见 pitch.rs
//!   - 还可以带 `"rename": "旧名字"`：把叫旧名字的词库改名成 name（卡片、学习进度、颜色这些都不动）。
//!     name 那个词库已经有了的话，把旧词库的卡片全并进去，再把旧词库删掉；没有叫旧名字的词库就什么都不做
//!   - 还可以带 `"from": "另一个词库的名字"`：cards 里的词如果在那个词库里已经有卡片，就把那张卡片挪过来
//!     （还是那一张，学习进度跟着走），而不是新建一张；那边没有的照常添加。再带上 `"tidy": true` 的话，
//!     那个词库被挪空之后顺手删掉。同一个文件里的顺序是：先改名，再删，再挪，最后加
//!   - 收完的文件删掉；读不懂的改名成 .bad 留着，不会反复重试
//!   - 只认 .json 结尾的文件。写文件的一方应该先写成别的名字（比如 .tmp）再改名，免得读到写了一半的
//!   - 应用没开时放进来的文件，下次启动时一起收
//!
//! 这里不监听目录：应用监听 inbox/，有动静时（攒 [`SETTLE_MS`] 再收）、以及每隔 [`RESCAN_MS`] 兜底调一次 [`Inbox::drain`]。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{json, Value};

use crate::js;
use crate::library::Library;
use crate::parse_import::js_extra::js_string;
use crate::parse_import::{parse_import_value, ParseResult};

/// 收件箱里的一个说明文件（不以 .json 结尾，所以不会被当成词库文件收走）
pub const FEATURES_FILE: &str = ".features";
const FEATURES: &str = "add remove update move rename";
/// 一次写入会触发好几个文件事件：最后一个事件之后等这么久再收
pub const SETTLE_MS: u64 = 150;
/// 兜底：系统的文件监听偶尔会漏事件（实测刚开始监听的那一瞬间放进来的文件就可能漏掉），隔这么久自己再看一眼。
/// 只是列一次目录，没有文件时几乎不花时间
pub const RESCAN_MS: u64 = 20_000;

/// 词库的名字：和 Library 里存的一样规整（去掉两头的空白，最长 80 个字），不然同一个名字会对不上
fn deck_name_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => js::slice(js::trim(s), 80).to_string(),
        _ => String::new(),
    }
}

/// 收了一个文件的结果。updated 只在文件带了 `"update": true` 时才有；moved（从 from 那个词库挪过来几张）
/// 只在带了 "from" 时才有；renamed（有没有哪个词库真的改了名、或者并了进来）只在带了 "rename" 时才有
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DrainResult {
    pub file: String,
    pub deck: String,
    pub added: usize,
    pub skipped: usize,
    pub removed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed: Option<bool>,
}

enum DrainError {
    /// 文件不见了（刚列出来就被别人拿走了）：跳过，不算坏文件
    Missing,
    Bad(String),
}

impl From<io::Error> for DrainError {
    fn from(err: io::Error) -> Self {
        if err.kind() == io::ErrorKind::NotFound {
            DrainError::Missing
        } else {
            DrainError::Bad(err.to_string())
        }
    }
}

#[derive(Debug, Clone)]
pub struct Inbox {
    pub dir: PathBuf,
}

impl Inbox {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Inbox { dir: dir.into() }
    }

    /// 建好目录、写下说明文件，把应用没开时攒下的文件先收一遍。之后由应用监听目录、调 [`Inbox::drain`]。
    pub fn start(&mut self, library: &mut Library) -> Vec<DrainResult> {
        // 告诉送文件的一方这个版本认识哪些指令。老版本不认识 remove，会把它当成没有卡片的文件收掉，
        // 等于删除指令被吞了；对方看到这里写着 remove 才发删除指令（move 是 "from"，rename 是 "rename"）
        let ready = fs::create_dir_all(&self.dir)
            .and_then(|()| fs::write(self.dir.join(FEATURES_FILE), format!("{FEATURES}\n")));
        if let Err(err) = ready {
            eprintln!("[inbox] 无法监听 {}：{err}", self.dir.display());
            return Vec::new();
        }
        self.drain(library)
    }

    /// 把收件箱里现有的文件都收进词库。
    pub fn drain(&mut self, library: &mut Library) -> Vec<DrainResult> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        // 和 Node 的 readdirSync 一样：文件名按 UTF-8 解码（坏的字节换成 U+FFFD），按 UTF-16 码元排序
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".json"))
            .collect();
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut results = Vec::new();
        for name in names {
            let file = self.dir.join(&name);
            match drain_one(&name, &file, library) {
                Ok(result) => results.push(result),
                Err(DrainError::Missing) => continue,
                Err(DrainError::Bad(message)) => {
                    eprintln!("[inbox] {name}: {message}");
                    // 改不了名就留在原地，下次再试
                    let _ = fs::rename(&file, format!("{}.bad", file.display()));
                }
            }
        }
        results
    }
}

fn is_array(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Array(_)))
}

fn not_null(value: Option<&Value>) -> bool {
    value.is_some_and(|v| !v.is_null())
}

fn find(library: &Library, name: &str) -> Option<String> {
    library
        .decks()
        .iter()
        .find(|d| d.name == name)
        .map(|d| d.id.clone())
}

fn drain_one(
    name: &str,
    file: &std::path::Path,
    library: &mut Library,
) -> Result<DrainResult, DrainError> {
    let bytes = fs::read(file)?;
    let text = String::from_utf8_lossy(&bytes);
    // 不是合法 JSON 的直接算坏文件；交给 parse_import 的话页面那边的 JS 会当成普通文本去猜
    let json: Value = serde_json::from_str(&text).map_err(|e| DrainError::Bad(e.to_string()))?;
    // 是合法 JSON 但不是词库文件的（一个数字、一段文字、随便哪个对象）也算坏文件：
    // parse_import 会把对象的每个键都当成一张卡片，收出一个垃圾词库
    let is_deck = json.is_array()
        || (json.is_object()
            && (is_array(json.get("cards"))
                || is_array(json.get("decks"))
                || is_array(json.get("remove"))));
    if !is_deck {
        return Err(DrainError::Bad(
            "不是词库文件：要有 cards 数组或 remove 数组".into(),
        ));
    }
    // remove 写成了别的东西（比如一个字符串）不能当它没写：那样「替换」会悄悄变成只加不删
    if not_null(json.get("remove")) && !is_array(json.get("remove")) {
        return Err(DrainError::Bad("remove 必须是数组".into()));
    }
    // rename、from 也一样：写错了就当坏文件，不能当它没写（那样「挪」会悄悄变成在另一个词库里再加一张）
    for key in ["rename", "from"] {
        if not_null(json.get(key)) && deck_name_of(json.get(key)).is_empty() {
            return Err(DrainError::Bad(format!("{key} 必须是词库的名字")));
        }
    }
    // 改名一定要明说改成什么：没写 name 的话词库名会退而用文件名，不能拿它去给词库改名
    if not_null(json.get("rename")) && deck_name_of(json.get("name")).is_empty() {
        return Err(DrainError::Bad("rename 要有 name：改成什么名字".into()));
    }
    let remove_list = match json.get("remove") {
        Some(Value::Array(list)) => Some(list),
        _ => None,
    };
    // 只有删除指令、没有卡片列表的文件不能交给 parse_import：它会把 name、remove 这两个键当成两张卡片
    let parsed = if remove_list.is_some() && !is_array(json.get("cards")) {
        let raw_name = match json.get("name") {
            None | Some(Value::Null) => String::new(),
            Some(v) => js_string(v),
        };
        ParseResult {
            cards: Vec::new(),
            format: "json",
            delimiter: None,
            duplicates: 0,
            truncated: false,
            deck_name: js::trim(&raw_name).to_string(),
        }
    } else {
        parse_import_value(&json, name)
    };
    let deck_name = deck_name_of(Some(&Value::String(parsed.deck_name.clone())));
    let mut deck = find(library, &deck_name);

    let rename_from = deck_name_of(json.get("rename"));
    let mut renamed = false;
    if !rename_from.is_empty() {
        if let Some(old) = find(library, &rename_from) {
            if deck.as_ref() != Some(&old) {
                if let Some(target) = &deck {
                    // 新名字的词库已经有了：旧词库的卡片全并过去，旧词库不留
                    let ids: Vec<String> = library
                        .deck(&old)
                        .map(|d| d.cards.iter().map(|c| c.id.clone()).collect())
                        .unwrap_or_default();
                    library.move_cards(&old, target, &ids);
                    if library.deck(&old).is_some_and(|d| d.cards.is_empty()) {
                        library.delete_deck(&old);
                    }
                } else {
                    deck = library
                        .update_deck(&old, &json!({ "name": deck_name }))
                        .map(|d| d.id.clone());
                }
                renamed = true;
            }
        }
    }

    let mut removed = 0;
    if let (Some(list), Some(target)) = (remove_list, &deck) {
        // 和添加时的去重一样，按正面比较，不区分大小写。卡片进来时 parse_import 规整过正面（全角空格、连续空格并成一个，
        // 太长的截断），送文件的一方删的时候给的还是原样的词，所以也让它过一遍 parse_import 再比
        let strings: Vec<Value> = list.iter().filter(|v| v.is_string()).cloned().collect();
        let wanted = parse_import_value(&Value::Array(strings), "").cards;
        let fronts: HashSet<String> = wanted.iter().map(|c| c.front.to_lowercase()).collect();
        let ids: Vec<String> = library
            .deck(target)
            .map(|d| {
                d.cards
                    .iter()
                    .filter(|c| fronts.contains(&c.front.to_lowercase()))
                    .map(|c| c.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        removed = library.delete_card_ids(target, &ids);
    }

    let mut added = 0;
    let mut skipped = 0;
    let mut updated = 0;
    let mut moved = 0;
    let update = json.get("update") == Some(&Value::Bool(true));
    let from_name = deck_name_of(json.get("from"));
    let source = if !from_name.is_empty() && from_name != deck_name {
        find(library, &from_name)
    } else {
        None
    };
    if !parsed.cards.is_empty() {
        // 为了接挪过来的卡片才新建的词库：「出现在弹幕里」和朗读语言沿用原来那个词库的，免得关掉的词突然又飘出来
        if deck.is_none() {
            if let Some(src) = source.as_deref().and_then(|id| library.deck(id)) {
                let patch = json!({ "enabled": src.enabled, "lang": src.lang });
                let created = library
                    .create_deck(&json!({ "name": deck_name }))
                    .id
                    .clone();
                deck = library.update_deck(&created, &patch).map(|d| d.id.clone());
            }
        }
        let target = match deck.clone() {
            Some(id) => id,
            None => library
                .create_deck(&json!({ "name": deck_name }))
                .id
                .clone(),
        };
        deck = Some(target.clone());
        if let Some(src) = &source {
            // 那个词库里有的挪过来（卡片还是那一张）。挪过来之后它就是「已有的」，下面照常跳过或者换内容
            let there: HashMap<String, String> = library
                .deck(src)
                .map(|d| {
                    d.cards
                        .iter()
                        .map(|c| (c.front.to_lowercase(), c.id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let ids: Vec<String> = parsed
                .cards
                .iter()
                .filter_map(|c| there.get(&c.front.to_lowercase()).cloned())
                .filter(|id| !id.is_empty())
                .collect();
            moved = library.move_cards(src, &target, &ids).moved;
        }
        let mut fresh: Vec<&crate::parse_import::ParsedCard> = parsed.cards.iter().collect();
        if update {
            // 已有的卡片就地换内容（卡片还是那一张，学习进度跟着它不变），没有的才新加
            let by_front: HashMap<String, String> = library
                .deck(&target)
                .map(|d| {
                    d.cards
                        .iter()
                        .map(|c| (c.front.to_lowercase(), c.id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            fresh = Vec::new();
            for card in &parsed.cards {
                match by_front.get(&card.front.to_lowercase()) {
                    None => fresh.push(card),
                    Some(old) => {
                        // 新内容里没带音调的，旧的音调也要去掉（不写这个空值的话，update_card 会把旧的留着）
                        let mut patch = json!({ "accent": "" });
                        if let (Some(p), Ok(Value::Object(fields))) =
                            (patch.as_object_mut(), serde_json::to_value(card))
                        {
                            p.extend(fields);
                        }
                        if library.update_card(&target, old, &patch).is_some() {
                            updated += 1;
                        }
                    }
                }
            }
        }
        if !fresh.is_empty() {
            let inputs = serde_json::to_value(&fresh).unwrap_or(Value::Null);
            let result = library.add_cards(&target, &inputs, true);
            added = result.added;
            skipped = result.skipped;
        }
    }
    // 挪空了的词库：送文件的一方说了不要才删（它知道这个词库是不是还在用）
    if json.get("tidy") == Some(&Value::Bool(true)) {
        if let Some(src) = &source {
            if library.deck(src).is_some_and(|d| d.cards.is_empty()) {
                library.delete_deck(src);
            }
        }
    }
    match fs::remove_file(file) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(DrainError::Bad(err.to_string())),
    }
    Ok(DrainResult {
        file: name.to_string(),
        deck: deck
            .as_deref()
            .and_then(|id| library.deck(id))
            .map_or(parsed.deck_name.clone(), |d| d.name.clone()),
        added,
        skipped,
        removed,
        updated: update.then_some(updated),
        moved: (!from_name.is_empty()).then_some(moved),
        renamed: (!rename_from.is_empty()).then_some(renamed),
    })
}
