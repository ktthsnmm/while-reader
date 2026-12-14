//! 一个 JSON 文件对应一份内存数据（原 `src/main/store.js`）。
//!
//! 写入是原子的（先写临时文件再改名），写到一半断电也不会留下半截文件。
//! 文件坏了（不是合法 JSON）就挪到一边（`xxx.json.corrupt-<时间>`）留给用户抢救，而不是下次保存时悄悄覆盖掉。
//!
//! 和 JS 版不同，这里不持有数据本身，也不自己开定时器：数据由使用者（词库、设置、书架）持有，
//! 「稍后保存」只记一个到期时刻，由应用的事件循环到点调用使用者的 `flush`。这样单元测试里不用等真的时间。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug)]
pub struct JsonFile {
    pub path: PathBuf,
    pretty: bool,
    dirty: bool,
    /// 「稍后保存」的到期时刻；第一次 save_soon 定下，之后的不往后推（和 JS 的 setTimeout 一样）
    due: Option<Instant>,
}

impl JsonFile {
    pub fn new(path: impl Into<PathBuf>, pretty: bool) -> Self {
        JsonFile {
            path: path.into(),
            pretty,
            dirty: false,
            due: None,
        }
    }

    /// 读文件。不存在返回 None；坏了先挪到一边再返回 None（使用者用自己的初始值）。
    pub fn load(&self) -> Option<Value> {
        let text = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
            Err(err) => {
                eprintln!("[store] 读不了 {}：{err}", self.name());
                return None;
            }
        };
        // JS 的 readFileSync(…, 'utf8') 遇到坏的 UTF-8 会换成 U+FFFD，不报错
        let text = String::from_utf8_lossy(&text);
        // JSON.parse 不认开头的 BOM，这里也不认（按坏文件处理）
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => Some(value),
            Err(err) => {
                let aside = PathBuf::from(format!(
                    "{}.corrupt-{}",
                    self.path.display(),
                    crate::js::now_ms()
                ));
                match fs::rename(&self.path, &aside) {
                    Ok(()) => eprintln!(
                        "[store] {} 无法解析，已另存为 {}：{err}",
                        self.name(),
                        aside
                            .file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default()
                    ),
                    Err(rename_err) => {
                        eprintln!("[store] {} 无法解析，也无法备份：{rename_err}", self.name())
                    }
                }
                None
            }
        }
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    /// 稍后保存：短时间内的多次修改合并成一次写盘。
    pub fn save_soon(&mut self, delay_ms: u64) {
        self.dirty = true;
        if self.due.is_none() {
            self.due = Some(Instant::now() + Duration::from_millis(delay_ms));
        }
    }

    /// 有没有没写下去的修改。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 什么时候该写了（没有要写的就是 None）。
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// 到点了没有。
    pub fn is_due(&self, now: Instant) -> bool {
        self.due.is_some_and(|due| due <= now)
    }

    /// 有修改就写下去（不管到没到点）。失败的话留着脏标记，下次再试。
    pub fn flush<T: Serialize + ?Sized>(&mut self, data: &T) {
        self.due = None;
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Err(err) = self.write(data) {
            self.dirty = true;
            eprintln!("[store] 保存 {} 失败：{err}", self.name());
        }
    }

    /// 马上写，不管有没有修改。
    pub fn write<T: Serialize + ?Sized>(&self, data: &T) -> io::Result<()> {
        let text = if self.pretty {
            serde_json::to_string_pretty(data)
        } else {
            serde_json::to_string(data)
        }
        .map_err(io::Error::other)?;
        write_atomic(&self.path, text.as_bytes())
    }

    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// 先写 `<file>.tmp` 再改名过去。目录不在就建。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_file_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = JsonFile::new(dir.path().join("sub").join("a.json"), true);
        assert!(file.load().is_none());
        file.save_soon(1000);
        assert!(file.is_dirty());
        assert!(!file.is_due(Instant::now()));
        file.flush(&json!({ "a": 1 }));
        assert!(!file.is_dirty());
        assert_eq!(file.load(), Some(json!({ "a": 1 })));
        let text = fs::read_to_string(&file.path).unwrap();
        assert_eq!(text, "{\n  \"a\": 1\n}");
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.json");
        fs::write(&path, "{ not json").unwrap();
        let file = JsonFile::new(&path, false);
        assert!(file.load().is_none());
        assert!(!path.exists());
        let aside: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(aside.len(), 1);
        assert!(aside[0].starts_with("b.json.corrupt-"));
    }

    #[test]
    fn save_soon_keeps_first_deadline() {
        let mut file = JsonFile::new("/nonexistent/x.json", false);
        file.save_soon(10);
        let first = file.due().unwrap();
        file.save_soon(5000);
        assert_eq!(file.due(), Some(first));
    }
}
