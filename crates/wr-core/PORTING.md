# 从 JS 移植到 Rust 的约定

While Reader 原来是 Electron 应用，主进程逻辑在 `src/main/*.js`、共用的纯逻辑在 `src/shared/*.js`，测试在 `test/*.test.js`。
现在改成 Tauri 2：主进程逻辑搬进 Rust。这个 crate（`wr-core`）放所有不碰窗口和系统接口的纯逻辑；
`src-tauri` 是应用本体（窗口、菜单栏、快捷键、朗读窗口、Touch Bar 小助手……），它调用这里。
页面（`src/renderer`）照旧是原来的 HTML/CSS/JS，还在用 `src/shared` 里的一部分 JS（导入预览、选语音、画音调……），
所以 `src/shared/*.js` 不删，那些 JS 测试也照旧跑。

## 原则

1. **JS 是标准答案。** 逐行照着移植，边角情况（空值、超长、坏数据、老版本数据）一个不落。拿不准就跑一下 JS（`node -e`）对照。
   不要「顺手改进」行为；发现 JS 的 bug 记下来（在汇报里说），不要自己改。
2. **数据格式一个字节都不能错。** 老用户的 `library.json`、`progress.json`、`settings.json`、`books.json`、`books/*.json`
   要原样读进来，写回去的格式要让 JS 版也能读（字段名、嵌套、数组 vs 对象、null vs 缺字段）。交给页面的返回值也一样：
   页面的 JS 不改，所以 JSON 形状必须和 JS 版完全一致（驼峰字段名、哪些字段可能缺）。
3. **JS 的字符串语义用 `crate::js` 里的工具。** `s.length` / `s.slice(0, n)` 是按 UTF-16 算的（`js::len`、`js::slice`），
   `[...s]` 是按码点（`js::char_count`、`js::char_slice`），`trim()` 和正则的 `\s` 认的空白和 Rust 不一样（`js::trim`、`js::is_space`），
   `Number(x)`、`x | 0`、`Math.round` 也各有一个（`js::number`、`js::to_int32`、`js::round`）。正则可以用 `regex`；
   要后行断言（`(?<!…)`）、反向引用的用 `fancy_regex`。注意 JS 正则默认按 UTF-16 码元匹配，没有 `u` 标志时 `.` 不匹配整个 emoji——
   一般无所谓，碰到会影响结果的地方照 JS 的结果来。
4. **不开线程、不开定时器、不自己读时钟和随机数**（除非 JS 版就是同步读文件的那种 IO，比如 `fs.readFileSync`，那可以照做）。
   - JS 里 `Date.now()` 的地方，函数多收一个 `now: i64`（毫秒），或者结构体里放一个可替换的时钟；测试里传固定值。
   - `Math.random()` 的地方，收一个 `&mut impl rand::Rng` 或者 `impl FnMut() -> f64`（返回 [0,1)），测试里注入。
   - `setTimeout` 做的「稍后保存」：用 `crate::store::JsonFile` 的 `save_soon` 记到期时刻，结构体提供 `due() -> Option<Instant>`
     和 `flush_due(now)`（到点的写下去）、`flush()`（全写下去），由应用的事件循环来调。别的定时器同理：记下到期时刻，提供
     `next_deadline()` 和 `on_timer(now)` 之类的方法。
   - `EventEmitter` 的 `emit('change')`：改成方法返回值，或者在结构体里攒一个事件列表（`take_events()`），由应用取走后分发。
     原来监听这个事件的逻辑（在 main.js 里）由应用那边接，不用管。
5. **公开接口要好用、好测。** 结构体、函数的名字照 JS 的改成 snake_case；给页面的返回值实现 `Serialize`（`#[serde(rename_all = "camelCase")]`）
   或直接返回 `serde_json::Value`。页面传来的参数是任意 JSON（可能是坏的），收 `&serde_json::Value` 再自己规整，和 JS 一样防御。
6. **注释照搬。** 原文件里的中文注释（为什么这样做）翻成 Rust 的文档注释 / 行注释，用中文，口吻和原来一样；模块开头写一句对应哪个 JS 文件。

## 测试

- `test/xxx.test.js` → `crates/wr-core/tests/xxx.rs`（文件名里的 `-` 换成 `_`），里面每个 `test('…')` 一个 `#[test]`，
  函数名用英文，上面一行文档注释写原来的中文测试名。**每一条断言都要移植过来。**
- 只测页面那边 JS 的（比如 `pickVoice`、`layoutPieces`、`fillReading`）不用移植：在文件开头的注释里列出跳过了哪几条、为什么。
- 测试用到临时目录就用 `tempfile`。测试里要用到别的模块的真实现（不是占位）而那个模块还没移植完的，照写，但在汇报里说明哪几条暂时过不了。
- 跑：`cargo test -p wr-core`；也跑一下 `cargo clippy -p wr-core --all-targets`，自己模块里的警告清掉。

## 分工（每人只改自己的文件）

| 模块（`src/`） | 原 JS | 谁 |
| --- | --- | --- |
| `js`、`defaults`、`store`、`pitch`、`pace` | 工具、`shared/defaults.js`、`main/store.js`、`shared/pitch.js`、`shared/pace.js` | 已完成 |
| `han_sets`、`speech_text`、`book_text` | `shared/han-sets.js`、`shared/speech.js`（`pickVoice` 除外）、`shared/book-text.js` | 文本 |
| `scheduler`、`library`、`parse_import`、`inbox`、`cloud_export`、`touchbar_item`、`audio_filter`、`lookup` | `shared/scheduler.js`、`main/library.js`、`shared/parse-import.js`（只要主进程用到的部分，见下）、`main/inbox.js`、`main/cloud-export.js`、`shared/touchbar.js`、`shared/audio.js`、`shared/lookup.js` | 数据 |
| `zipxml`、`epub`、`xlsx`、`bookshelf`、`reader` | `main/epub.js` 里的 ZIP / XML 工具、`main/epub.js`、`main/xlsx.js`（连同它用的 `isHeaderRow`）、`main/bookshelf.js`、`main/reader.js` | 读书（第二批） |

可以往 `crates/wr-core/Cargo.toml` 的 `[dependencies]` 里加库（在汇报里说加了什么、为什么）；别的共用文件（`lib.rs`、`js.rs`、
`defaults.rs`……）不要改，确实需要改就在汇报里说清楚要改什么。
