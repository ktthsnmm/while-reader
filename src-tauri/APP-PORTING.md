# 应用本体（src-tauri）的移植约定

原 Electron 主进程（`src/main/*.js`）搬到这里。纯逻辑在 `crates/wr-core`（约定见 `crates/wr-core/PORTING.md`），
这里是碰窗口、子进程、网络、系统接口的那一层。

## 结构

- **一条 core 线程独占全部状态**（`core.rs` 的 `Core`），像 JS 的事件循环一样一件一件处理：页面发来的调用、
  菜单和快捷键、定时器到点、后台工作做完。所以组件之间可以直接互相调方法，不用加锁。
- **每个组件一个文件**：状态是 `Core` 的一个字段（比如 `pub speech: SpeechState`），方法写成 `impl Core { pub fn speech_xxx(&mut self, …) }`，
  名字带组件前缀。JS 里 `this.foo` 变成 `self.speech.foo`；JS 里调别的组件（`this.overlay.notice(…)`）变成 `self.overlay_notice(…)`。
- **JS 的 EventEmitter 事件**改成直接调用接收方的方法（JS 的 emit 本来就是同步调用监听者）。main.js 里接事件的那几处在 `core.rs`
  （`after_library_change`、`after_reader_change`……）；引擎接的在 `engine.rs`（`engine_on_shown`、`engine_on_gone`……）。
- **定时器**：`self.timers.set(Timer::X, 毫秒)` = clearTimeout + setTimeout；`clear`、`is_set`、`set_if_unset`。
  组件自己的定时器在自己文件里定义一个枚举（`pub enum SpeechTimer { … }`），用 `Timer::Speech(SpeechTimer::Watchdog)`；
  到点时 core 调 `speech_on_timer(&timer)`。setInterval 就是到点处理完再 set 一次。
- **不能卡住 core 线程**：网络请求、读大文件、等子进程这类事放到别的线程（`std::thread::spawn`），做完用
  `self.tx.call(move |core| core.xxx(结果))` 送回来。用 `generation`/序号分辨迟到的旧结果（JS 里 `if (this.current !== token) return` 那种）。
- **主线程**：窗口的 AppKit 操作必须在主线程上做：`mac::on_main(&self.app, move |mtm| …)`（core 线程上等它做完）。
  Tauri 自己的窗口方法（`get_webview_window`、`eval`、`show`、`destroy`、`WebviewWindowBuilder::build`）在哪个线程调都行。
- **页面 ↔ Rust**：页面那边的 `window.xxxApi` 由 `bridge/*.js` 提供（替代原来的 preload）。页面发来的消息到
  `ipc.rs` 的分发 → `speech_message(name, args)` 这类方法；Rust 发给页面用 `self.emit_to(窗口 label, 频道, &内容)`。
  内容走 JSON：二进制（音频）要编码（比如 base64），在 bridge 里还原成页面原来收到的样子，页面的 JS 尽量不改。
- **管理窗口的调用**（`wr:*`）在 `ipc.rs` 的 `manager_call`；要等结果的（对话框、朗读读完）把 `Reply` 存起来以后再 `reply.ok(…)`。
- **小助手子进程**（Touch Bar、声音检测）：`helpers.rs` 的 `Helper::spawn`，每行输出、退出都会回到 core 线程。
- **macOS 接口**集中在 `mac.rs`（屏幕、光标、空闲时间、锁屏、不让屏幕睡着、开机自启、窗口置顶 / 穿透 / 不抢焦点）。
- 退出时 `core.quit()` 按 main.js 的 before-quit 顺序收尾；组件要提供 `xxx_dispose`。

## 规矩

- JS 是标准答案：逐行照着移植，时间常数、边角情况、中文注释照搬（注释翻成 Rust 注释，口吻不变）。
- 公开方法的名字和参数已经被别的文件用着（占位版本里的那些），保持不变；可以加新的。
- 只改自己组件的文件（以及它专用的 bridge 脚本、新加的文件、`lib.rs` 里登记 mod、`Cargo.toml` 加依赖）。
  别的文件需要改的，写在汇报里，由统筹的人改。
- `cargo build -p while-reader`、`cargo clippy -p while-reader` 自己文件里没有警告；能写单元测试的写上。
- 跑起来看：`WR_USER_DATA=<临时目录> target/debug/while-reader`（不碰真实数据）。
