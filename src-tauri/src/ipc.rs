//! 页面 → Rust 的入口（原 `src/main/ipc.js` 和各个 `ipcMain.on`）。
//!
//! 页面的调用都走一个 `ipc` 命令：`{ channel, args }`。这里先核对发起的窗口对不对（管理窗口的接口只许管理窗口调，
//! 弹幕窗口的回报只认弹幕窗口……），再交给 core 线程。二进制的几样（Excel 表格、电子书、pdf.js 的数据文件）单独走命令。

use rand::Rng;
use serde_json::{json, Value};
use tauri_plugin_dialog::DialogExt;

use crate::speech::{SpeakCard, SpeakDone, SpeakOptions, SpeakPart};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{Manager, State, Webview};
use tokio::sync::oneshot;

use crate::core::{Core, IpcCall, Msg, Reply, Tx};

/// 选好书、导入完之后做什么（拿到导入的结果）
pub type BookPicked = Box<dyn FnOnce(&mut Core, Value) + Send>;

/// 哪个窗口可以发哪一类消息
fn allowed(label: &str, channel: &str) -> bool {
    match channel.split_once(':').map(|(prefix, _)| prefix) {
        Some("wr") => label == crate::manager::LABEL,
        Some("overlay") => label.starts_with("overlay-"),
        Some("card") => label == "card",
        Some("speech") => label == "speech",
        _ => false,
    }
}

/// 我们自己的页面（不是嵌进来、或者被带去的别人的页面）
fn own_page(webview: &Webview) -> bool {
    webview.url().is_ok_and(|url| url.scheme() == "tauri" && url.host_str() == Some("localhost"))
}

async fn ask(tx: &Tx, label: String, channel: String, args: Vec<Value>) -> Result<Value, String> {
    let (sender, receiver) = oneshot::channel();
    tx.send(Msg::Ipc(IpcCall { label, channel, args, reply: Reply::new(sender) }));
    receiver.await.map_err(|_| wr_core::i18n::tr("应用正在退出", "The app is quitting").to_string())?
}

/// 让 core 线程跑一段代码并等它回话
async fn ask_with(tx: &Tx, f: impl FnOnce(&mut Core, Reply) + Send + 'static) -> Result<Value, String> {
    let (sender, receiver) = oneshot::channel();
    let reply = Reply::new(sender);
    tx.call(move |core| f(core, reply));
    receiver.await.map_err(|_| wr_core::i18n::tr("应用正在退出", "The app is quitting").to_string())?
}

#[tauri::command]
pub async fn ipc(
    webview: Webview,
    tx: State<'_, Tx>,
    channel: String,
    args: Vec<Value>,
    oneway: Option<bool>,
) -> Result<Value, String> {
    let label = webview.label().to_string();
    if !allowed(&label, &channel) || !own_page(&webview) {
        return Err("unauthorized sender".into());
    }
    if oneway == Some(true) {
        tx.send(Msg::Ipc(IpcCall { label, channel, args, reply: Reply::none() }));
        return Ok(Value::Null);
    }
    ask(&tx, label, channel, args).await
}

fn raw_body(request: &Request<'_>) -> Option<Vec<u8>> {
    match request.body() {
        InvokeBody::Raw(bytes) => Some(bytes.clone()),
        InvokeBody::Json(_) => None,
    }
}

/// Excel 表格是个压缩包，页面那边解不开：在这里把每张工作表读成 Tab 分隔的文本再交回去
#[tauri::command]
pub async fn read_xlsx(webview: Webview, tx: State<'_, Tx>, request: Request<'_>) -> Result<Value, String> {
    if webview.label() != crate::manager::LABEL || !own_page(&webview) {
        return Err("unauthorized sender".into());
    }
    let bytes = raw_body(&request);
    ask_with(&tx, move |core, reply| core.read_xlsx(bytes, reply)).await
}

/// 拖进窗口的电子书：页面把文件内容整个交过来
#[tauri::command]
pub async fn import_book(webview: Webview, tx: State<'_, Tx>, request: Request<'_>) -> Result<Value, String> {
    if webview.label() != crate::manager::LABEL || !own_page(&webview) {
        return Err("unauthorized sender".into());
    }
    let name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .unwrap_or_default();
    let bytes = raw_body(&request);
    ask_with(&tx, move |core, reply| core.import_book_bytes(name, bytes, reply)).await
}

// pdf.js 的资源种类 → 它在 vendor/pdfjs 下的目录
const PDF_ASSET_DIRS: &[(&str, &str)] = &[("cMapUrl", "cmaps"), ("standardFontDataUrl", "standard_fonts"), ("wasmUrl", "wasm")];

/// pdf.js 解析 PDF 时偶尔要用到的数据文件（字符映射表等）：打包在应用里，读出来给页面
#[tauri::command]
pub fn pdf_asset(webview: Webview, kind: String, filename: String) -> Result<Response, String> {
    if webview.label() != crate::manager::LABEL || !own_page(&webview) {
        return Err("unauthorized sender".into());
    }
    let dir = PDF_ASSET_DIRS.iter().find(|(k, _)| *k == kind).map(|(_, d)| *d);
    let valid_name = filename.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && filename.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    let Some(dir) = dir.filter(|_| valid_name) else {
        return Err("invalid pdf asset".into());
    };
    let path = format!("vendor/pdfjs/{dir}/{filename}");
    let asset = webview.app_handle().asset_resolver().get(path).ok_or("invalid pdf asset")?;
    Ok(Response::new(asset.bytes))
}

/// 查词小窗里的页面发来的消息（逐条核对在 core 那边）
#[tauri::command]
pub fn lookup_msg(webview: Webview, tx: State<'_, Tx>, msg: Value) {
    let label = webview.label().to_string();
    if label == "lookup" {
        let url = webview.url().map(|u| u.to_string()).unwrap_or_default();
        tx.call(move |core: &mut Core| core.lookup_message(&url, msg));
    } else if (label.starts_with("popup-") || label.starts_with("pick-")) && own_page(&webview) {
        // 划词查词的小按钮和小窗：只认我们自己的页面
        tx.call(move |core: &mut Core| core.select_message(&label, msg));
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ───────────────────────── 分发 ─────────────────────────

impl Core {
    pub fn on_ipc(&mut self, call: IpcCall) {
        let IpcCall { label, channel, args, reply } = call;
        let (prefix, name) = channel.split_once(':').unwrap_or(("", ""));
        match prefix {
            "wr" => self.manager_call(name, args, reply),
            "overlay" => self.overlay_message(&label, name, args),
            "card" => self.card_message(name, args),
            "speech" => self.speech_message(name, args),
            _ => reply.err("unauthorized sender"),
        }
    }


    /// 管理窗口能调用的全部接口
    fn manager_call(&mut self, name: &str, args: Vec<Value>, reply: Reply) {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
        let str_arg = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("").to_string();
        match name {
            "getState" => {
                let mut state = self.build_state();
                state["view"] = self.manager_take_pending_view();
                reply.ok(state);
            }
            "getCards" => reply.ok(self.library.cards(&str_arg(0))),

            "createDeck" => {
                let id = self.library.create_deck(&arg(0)).id.clone();
                self.after_library_change();
                reply.ok(id);
            }
            "updateDeck" => {
                let ok = self.library.update_deck(&str_arg(0), &arg(1)).is_some();
                self.after_library_change();
                reply.ok(ok);
            }
            "deleteDeck" => {
                let result = self.library.delete_deck(&str_arg(0));
                self.after_library_change();
                reply.ok(result);
            }
            "resetDeck" => {
                let result = self.library.reset_deck(&str_arg(0));
                self.after_library_change();
                reply.ok(result);
            }
            "importCards" => {
                let input = arg(0);
                let cards = input.get("cards").cloned().unwrap_or(Value::Null);
                if cards.as_array().is_none_or(Vec::is_empty) {
                    return reply.ok(json!({ "deckId": null, "added": 0, "skipped": 0 }));
                }
                let deck_id = input.get("deckId").and_then(Value::as_str).unwrap_or("");
                let target = match self.library.deck(deck_id) {
                    Some(deck) => deck.id.clone(),
                    None => self.library.create_deck(&json!({ "name": input.get("newDeckName").cloned().unwrap_or(Value::Null) })).id.clone(),
                };
                let skip = input.get("skipExisting").is_some_and(truthy);
                let result = self.library.add_cards(&target, &cards, skip);
                self.after_library_change();
                reply.ok(json!({ "deckId": target, "added": result.added, "skipped": result.skipped }));
            }
            // 内置词表（wordlists.rs）
            "wordlistCatalog" => reply.ok(self.wordlists_catalog()),
            "addWordlist" => self.wordlists_add(&str_arg(0), reply),
            "addCard" => {
                let result = self.library.add_cards(&str_arg(0), &json!([arg(1)]), false);
                self.after_library_change();
                reply.ok(result.cards.into_iter().next());
            }
            "updateCard" => {
                let result = self.library.update_card(&str_arg(0), &str_arg(1), &arg(2)).map(|card| serde_json::to_value(card).unwrap_or(Value::Null));
                self.after_library_change();
                reply.ok(result);
            }
            "deleteCards" => {
                let result = self.library.delete_cards(&str_arg(0), &arg(1));
                self.after_library_change();
                reply.ok(result);
            }
            "setCardsState" => {
                let result = self.library.set_states(&str_arg(0), &arg(1), &arg(2));
                self.after_library_change();
                reply.ok(result);
            }
            "exportDeck" => self.export_deck(&str_arg(0), &str_arg(1), reply),
            "revealFile" => {
                let file = str_arg(0);
                if std::path::Path::new(&file).is_absolute() {
                    let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&file).spawn();
                }
                reply.ok(Value::Null);
            }
            "updateSettings" => {
                self.update_settings(&arg(0));
                reply.ok(self.build_state());
            }

            // 设置页的「试听」：从启用的词库里随便拿一张卡片读一遍
            "speakSample" => {
                let decks: Vec<&wr_core::library::Deck> =
                    self.library.decks().iter().filter(|d| d.enabled && !d.cards.is_empty()).collect();
                if decks.is_empty() {
                    return reply.ok(json!({ "ok": false, "reason": "empty" }));
                }
                let mut rng = rand::thread_rng();
                let deck = decks[rng.gen_range(0..decks.len())];
                let card = &deck.cards[rng.gen_range(0..deck.cards.len())];
                let lang = self.library.speech_lang(deck);
                let speak = SpeakCard {
                    id: None,
                    front: card.front.clone(),
                    reading: card.reading.clone(),
                    back: card.back.clone(),
                    example: card.example.clone(),
                    lang: lang.clone(),
                };
                let front = card.front.clone();
                let done: SpeakDone = Box::new(move |_core, mut result| {
                    result["front"] = json!(front);
                    result["lang"] = json!(lang);
                    reply.ok(result);
                });
                self.speech_speak(speak, SpeakOptions { interrupt: true, start: true, ..Default::default() }, Some(done));
            }
            // 自测页：把这张卡片的单词读一遍（点小喇叭、看答案时都是）。只读单词，释义、例句不读；
            // 用正常语速，不跟着设置里弹幕朗读的「语速」走。不带卡片 id：这张卡片刚好也在弹幕上读过的话，
            // 不会被当成弹幕那一条读完了、接着把单词再读几遍
            "speakCard" => {
                let Some(mut card) = args.first().and_then(Value::as_str).and_then(|id| self.speak_card(id)) else {
                    return reply.ok(json!({ "ok": false, "reason": "empty" }));
                };
                card.id = None;
                let part = Some(SpeakPart::Roles(vec!["word".into()]));
                let done: SpeakDone = Box::new(move |_core, result| reply.ok(result));
                self.speech_speak(card, SpeakOptions { interrupt: true, start: true, part, rate: Some(1.0), ..Default::default() }, Some(done));
            }
            // 自测开考了 / 换到下一题了：把这几张卡片单词的音频先取回来，把出声的设备叫醒等着，看答案时张口就读
            "prepareSpeech" => {
                let ids = arg(0);
                let cards: Vec<SpeakCard> = ids
                    .as_array()
                    .map(|a| a.iter().take(500).filter_map(Value::as_str).filter_map(|id| self.speak_card(id)).collect())
                    .unwrap_or_default();
                self.speech_prepare(cards);
                reply.ok(true);
            }

            // ───── 读书（Beta）─────
            // 导入一本 EPUB：没给文件就弹出选择文件的对话框（拖进窗口的文件走 import_book 命令）
            "importBook" => self.pick_book(reply),
            "getBookChapter" => {
                let index = wr_core::js::to_int32(args.get(1));
                reply.ok(self.bookshelf_chapter(&str_arg(0), index as i64));
            }
            "updateBook" => {
                let ok = self.bookshelf_update(&str_arg(0), &arg(1));
                reply.ok(ok);
            }
            "deleteBook" => {
                let book_id = str_arg(0);
                if self.reader_book_id().as_deref() == Some(book_id.as_str()) {
                    self.reader_stop();
                }
                reply.ok(self.bookshelf_remove(&book_id));
            }
            // 开始读（或者跳到某一段接着读）
            "readBook" => {
                let pos = arg(1);
                let pos = if truthy(&pos) { Some(pos) } else { None };
                reply.ok(self.reader_start(&str_arg(0), pos));
            }
            // 阅读中的操作：toggle 暂停 / 继续、stop 收起、back / forward 后退 / 前进一句、left 回到离开电脑前读到的地方
            "readerControl" => {
                let result = match str_arg(0).as_str() {
                    "toggle" => self.reader_toggle(),
                    "stop" => self.reader_stop(),
                    "back" => self.reader_step(-1),
                    "forward" => self.reader_step(1),
                    "left" => self.reader_back_to_left(),
                    _ => json!({ "ok": false }),
                };
                reply.ok(result);
            }
            // 读书时查词：课堂播放器的查词页面能不能用、在哪；把播放器打开
            "lookupStatus" => self.lookup_status(arg(0) == Value::Bool(true), reply),
            "openLookupPlayer" => self.lookup_open_player(reply),
            // 自带的查词页面嵌在读书页里时：查词典、收藏、这本书收藏过哪些词
            "lookupExplain" => self.lookup_term(&arg(0), move |_, answer| reply.ok(answer)),
            "lookupSave" => {
                let answer = self.save_term(&arg(0));
                reply.ok(answer);
            }
            "lookupSaved" => reply.ok(self.saved_terms(&str_arg(0))),
            // 划词查词：有没有「辅助功能」权限；arg 为 true 时向系统要（弹系统的提示框、打开那一页设置）
            "selectAccess" => reply.ok(self.select_access(arg(0) == Value::Bool(true))),

            // 自动更新：查一次、用户点了「更新」
            "updateCheck" => self.update_check(Some(reply)),
            "updateInstall" => {
                let result = self.update_install();
                reply.ok(result);
            }

            "snooze" => {
                self.engine_snooze(&arg(0));
                reply.ok(Value::Null);
            }
            "resume" => {
                self.engine_resume();
                reply.ok(Value::Null);
            }
            "preview" => reply.ok(self.engine_preview_now()),
            "suspendShortcut" => {
                self.shortcuts_suspend(truthy(&arg(0)));
                reply.ok(Value::Null);
            }
            // 设置页「支持作者」的按钮：'afdian' | 'kofi'
            "openSupport" => match wr_core::support::by_name(&str_arg(0)) {
                Some(url) => reply.ok(crate::lookup::open_link(url, true).is_ok()),
                None => reply.ok(false),
            },
            "openDataDir" => {
                let _ = std::fs::create_dir_all(&self.data_dir);
                let _ = std::process::Command::new("/usr/bin/open").arg(&self.data_dir).spawn();
                reply.ok("");
            }
            // 先回话再重启：不然页面那头的这次调用永远等不到结果
            "restart" => {
                let view = args.first().and_then(Value::as_str).map(str::to_string);
                reply.ok(true);
                self.tx.call(move |core| core.restart(view));
            }
            _ => reply.err(format!("unknown method: {name}")),
        }
    }

    /// 导出词库：弹出存文件的对话框，存成 CSV 或 JSON
    fn export_deck(&mut self, deck_id: &str, format: &str, reply: Reply) {
        let Some(deck) = self.library.deck(deck_id) else {
            return reply.ok(json!({ "saved": false }));
        };
        let ext = if format == "csv" { "csv" } else { "json" };
        let safe_name: String = deck.name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
        let content = if ext == "csv" {
            wr_core::parse_import::cards_to_csv(&deck.cards)
        } else {
            wr_core::parse_import::deck_to_json(&deck.name, &deck.cards)
        };
        let mut dialog = self.app.dialog().file().set_title(wr_core::i18n::tr("导出词库", "Export deck")).set_file_name(format!("{safe_name}.{ext}"));
        if let Ok(documents) = self.app.path().document_dir() {
            dialog = dialog.set_directory(documents);
        }
        dialog = if ext == "csv" { dialog.add_filter(wr_core::i18n::tr("CSV 表格", "CSV spreadsheet"), &["csv"]) } else { dialog.add_filter("JSON", &["json"]) };
        if let Some(win) = self.app.get_webview_window(crate::manager::LABEL) {
            dialog = dialog.set_parent(&win);
        }
        dialog.save_file(move |path| {
            let Some(path) = path.and_then(|p| p.into_path().ok()) else {
                return reply.ok(json!({ "saved": false }));
            };
            match std::fs::write(&path, content) {
                Ok(()) => reply.ok(json!({ "saved": true, "path": path.to_string_lossy() })),
                Err(err) => reply.err(err.to_string()),
            }
        });
    }

    /// 选一本 EPUB 导入书架（菜单栏和管理窗口共用）。`reply` 拿到导入的结果，取消了是 { ok: false, reason: 'canceled' }
    pub fn pick_book_then(&mut self, then: BookPicked) {
        let mut dialog = self.app.dialog().file().set_title(wr_core::i18n::tr("导入 EPUB 电子书", "Import EPUB book")).add_filter(wr_core::i18n::tr("EPUB 电子书", "EPUB book"), &["epub"]);
        if let Some(win) = self.app.get_webview_window(crate::manager::LABEL) {
            dialog = dialog.set_parent(&win);
        }
        let tx = self.tx.clone();
        dialog.pick_file(move |path| {
            let path = path.and_then(|p| p.into_path().ok());
            tx.call(move |core| {
                let result = match path {
                    Some(path) => core.bookshelf_import_file(&path),
                    None => json!({ "ok": false, "reason": "canceled" }),
                };
                then(core, result);
            });
        });
    }

    fn pick_book(&mut self, reply: Reply) {
        self.pick_book_then(Box::new(move |_core, result| reply.ok(result)));
    }

    /// 从菜单栏导入：导完打开管理窗口看结果（读不了的话说明原因）
    pub fn tray_import_book(&mut self) {
        self.pick_book_then(Box::new(|core, result| {
            if result["reason"] == "canceled" {
                return;
            }
            if result["ok"] == true {
                let id = result["id"].as_str().unwrap_or("").to_string();
                core.show_manager(Some(format!("book:{id}")));
            } else {
                let message = result["message"].as_str().unwrap_or("").to_string();
                core.app
                    .dialog()
                    .message(message)
                    .title(wr_core::i18n::tr("这本书导入不了", "Can't import this book"))
                    .kind(tauri_plugin_dialog::MessageDialogKind::Warning)
                    .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCustom(wr_core::i18n::tr("好", "OK").into()))
                    .show(|_| {});
            }
        }));
    }

    /// Excel 表格：把每张工作表读成 Tab 分隔的文本。读不了的不抛错，把原因带回去
    pub fn read_xlsx(&mut self, bytes: Option<Vec<u8>>, reply: Reply) {
        let broken = json!({ "ok": false, "code": "broken", "message": wr_core::i18n::tr("读取文件失败。", "Couldn't read the file.") });
        let Some(bytes) = bytes.filter(|b| b.len() <= MAX_IMPORT_BYTES) else { return reply.ok(broken) };
        // 解压、解析可能要一会儿：放到别的线程上做，不耽误弹幕
        std::thread::spawn(move || match wr_core::xlsx::read_xlsx(&bytes) {
            Ok(book) => {
                let mut value = serde_json::to_value(book).unwrap_or(json!({}));
                value["ok"] = json!(true);
                reply.ok(value);
            }
            Err(err) => reply.ok(json!({ "ok": false, "code": err.code, "message": err.message })),
        });
    }

    /// 拖进窗口的电子书
    pub fn import_book_bytes(&mut self, name: String, bytes: Option<Vec<u8>>, reply: Reply) {
        let Some(bytes) = bytes else {
            return reply.ok(json!({ "ok": false, "reason": "unreadable", "message": wr_core::i18n::tr("读不了这个文件。", "Can't read this file.") }));
        };
        reply.ok(self.bookshelf_import_bytes(&name, &bytes));
    }
}

// 导入对话框交过来的文件最多这么大（和它自己的上限一致）
const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;

/// JS 的真假值
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
