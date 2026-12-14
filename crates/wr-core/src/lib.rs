//! While Reader 的纯逻辑。不碰窗口、菜单栏、系统接口（那些在 src-tauri 里），所以每个模块都能直接写单元测试。
//!
//! 每个模块对应 Electron 版里的一个 JS 文件（模块开头写着是哪个）。移植的约定见 PORTING.md。
//! `tests/` 下每个文件对应原来 `test/` 下的一个测试文件。

pub mod i18n;
pub mod js;

pub mod defaults;
pub mod pace;
pub mod pitch;
pub mod store;
pub mod support;

// 朗读文本、书的正文
pub mod book_text;
pub mod han_sets;
pub mod speech_text;

// 词库、抽词、导入
pub mod audio_filter;
pub mod cloud_export;
pub mod dict;
pub mod save;
pub mod inbox;
pub mod library;
pub mod lookup;
pub mod parse_import;
pub mod scheduler;
pub mod select;
pub mod touchbar_item;

// 读书
pub mod bookshelf;
pub mod epub;
pub mod reader;
pub mod xlsx;
pub mod zipxml;
