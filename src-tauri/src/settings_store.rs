//! 设置的读写（原 `src/main/settings.js`）。变化由 Core 的 `update_settings` 分发（原来的 'change' 事件）。

use std::path::Path;

use serde_json::Value;
use wr_core::defaults::{self, Settings};
use wr_core::store::JsonFile;

pub struct SettingsStore {
    pub value: Settings,
    pub file: JsonFile,
    /// 数据目录下有没有 library.json：没有才算第一次运行（只有设置文件不在，不一定是新装：从没改过设置的老用户也没有它）
    library_exists: bool,
}

impl SettingsStore {
    pub fn new(dir: &Path) -> Self {
        SettingsStore {
            value: defaults::sanitize(&Value::Object(Default::default())),
            file: JsonFile::new(dir.join("settings.json"), true),
            library_exists: dir.join("library.json").exists(),
        }
    }

    pub fn load(&mut self) {
        match self.file.load() {
            Some(raw) => self.value = defaults::sanitize(&raw),
            None if !self.library_exists && !self.file.exists() => {
                // 真正的第一次运行（设置和词库都还没有）：界面语言跟系统走，系统语言里有中文就用中文；定下来就存起来，以后不再变
                let mut fresh = defaults::sanitize(&Value::Object(Default::default()));
                fresh.ui_language = wr_core::i18n::from_system(&crate::mac::preferred_languages()).into();
                self.value = fresh;
                self.file.save_soon(0);
            }
            // 老用户没有设置文件（从没改过设置）、或者设置文件坏了：照旧用中文
            None => self.value = defaults::sanitize(&Value::Object(Default::default())),
        }
        wr_core::i18n::set(&self.value.ui_language);
    }

    /// 合并一处修改。返回变了的字段名（没变就是空的，什么也不发生）。
    pub fn update(&mut self, patch: &Value) -> Vec<String> {
        let next = defaults::merge(&self.value, patch);
        let changed = self.value.changed_keys(&next);
        if !changed.is_empty() {
            self.value = next;
            self.file.save_soon(300);
        }
        changed
    }

    pub fn flush(&mut self) {
        self.file.flush(&self.value);
    }
}
