//! 全局快捷键（原 `src/main/shortcuts.js`）：在任何应用里都能用的那几个（显示 / 隐藏弹幕、把刚飘过的那条标成已眼熟、
//! 读书时暂停 / 后退 / 前进）。每个快捷键有个名字，各自的组合键可以单独改、单独清掉。

use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::core::Core;

/// 快捷键的名字（和设置里的字段名对应，见 defaults::SHORTCUT_SETTINGS）
pub const NAMES: &[&str] = &["toggle", "familiar", "bookToggle", "bookBack", "bookForward", "lookup"];

pub struct Slot {
    pub name: &'static str,
    /// 想用的组合键（Electron 的写法，空的是不设）
    pub accelerator: String,
    /// 上一次注册是否成功（被别的应用占用、和另一个快捷键重了、或写法不合法时为 false）
    pub ok: bool,
}

pub struct ShortcutsState {
    pub slots: Vec<Slot>,
    registered: Vec<(Shortcut, &'static str)>,
    suspended: bool,
}

impl Default for ShortcutsState {
    fn default() -> Self {
        ShortcutsState {
            slots: NAMES.iter().map(|name| Slot { name, accelerator: String::new(), ok: true }).collect(),
            registered: Vec::new(),
            suspended: false,
        }
    }
}

/// 设置里存的是 Electron 的写法（"Command+Shift+D"、"Alt+,"）；换成全局快捷键那个库认的写法。认不出来返回 None。
pub fn to_hotkey(accelerator: &str) -> Option<Shortcut> {
    let parts: Vec<&str> = accelerator.split('+').collect();
    let (key, mods) = parts.split_last()?;
    let key = match *key {
        "-" => "Minus",
        "=" => "Equal",
        "[" => "BracketLeft",
        "]" => "BracketRight",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" => "Quote",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        "`" => "Backquote",
        "Return" => "Enter",
        "Plus" => "Equal",
        "Esc" => "Escape",
        other => other,
    };
    let mods: Vec<&str> = mods
        .iter()
        .map(|m| match *m {
            "Option" => "Alt",
            "Cmd" => "Command",
            "Ctrl" => "Control",
            "CmdOrCtrl" => "CommandOrControl",
            other => other,
        })
        .collect();
    let text = mods.into_iter().chain(std::iter::once(key)).collect::<Vec<_>>().join("+");
    text.parse::<Shortcut>().ok()
}

impl Core {
    /// 给名叫 name 的快捷键换组合键；空字符串表示不设。
    pub fn shortcut_apply(&mut self, name: &str, accelerator: &str) {
        if let Some(slot) = self.shortcuts.slots.iter_mut().find(|s| s.name == name) {
            slot.accelerator = accelerator.to_string();
        }
        self.shortcuts_sync();
    }

    /// 名叫 name 的快捷键上一次注册成功没有（没设的也算成功）。
    pub fn shortcut_ok(&self, name: &str) -> bool {
        self.shortcuts.slots.iter().find(|s| s.name == name).is_none_or(|s| s.ok)
    }

    /// 设置页录制新快捷键时先停用现有的，否则按下旧组合键会直接触发而录不进去。
    pub fn shortcuts_suspend(&mut self, flag: bool) {
        self.shortcuts.suspended = flag;
        self.shortcuts_sync();
    }

    pub fn shortcuts_dispose(&mut self) {
        let _ = self.app.global_shortcut().unregister_all();
        self.shortcuts.registered.clear();
    }

    fn shortcuts_sync(&mut self) {
        let manager = self.app.global_shortcut();
        for (shortcut, _) in self.shortcuts.registered.drain(..) {
            let _ = manager.unregister(shortcut);
        }
        let suspended = self.shortcuts.suspended;
        let mut registered: Vec<(Shortcut, &'static str)> = Vec::new();
        for slot in self.shortcuts.slots.iter_mut() {
            slot.ok = true;
            if slot.accelerator.is_empty() || suspended {
                continue;
            }
            let Some(shortcut) = to_hotkey(&slot.accelerator) else {
                slot.ok = false;
                continue;
            };
            // 两个快捷键设成了同一个组合键：先来的那个生效，后面这个算没注册上
            if registered.iter().any(|(s, _)| s.id() == shortcut.id()) {
                slot.ok = false;
                continue;
            }
            let tx = self.tx.clone();
            let name = slot.name;
            let result = manager.on_shortcut(shortcut, move |_app, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    tx.call(move |core| core.on_shortcut(name));
                }
            });
            slot.ok = result.is_ok();
            if slot.ok {
                registered.push((shortcut, name));
            }
        }
        self.shortcuts.registered = registered;
    }

    /// 按了某个全局快捷键
    pub(crate) fn on_shortcut(&mut self, name: &str) {
        match name {
            "toggle" => {
                let enabled = self.settings.value.enabled;
                self.update_settings(&serde_json::json!({ "enabled": !enabled }));
            }
            "familiar" => self.engine_toggle_recent_familiar(),
            "bookToggle" => self.book_toggle_shortcut(),
            "bookBack" => {
                self.reader_step(-1);
            }
            "bookForward" => {
                self.reader_step(1);
            }
            "lookup" => self.select_shortcut(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electron_accelerators_parse() {
        for acc in ["Alt+Shift+D", "Command+Shift+Space", "Control+Alt+,", "Command+Alt+[", "F5", "Command+Up", "Alt+Shift+'"] {
            assert!(to_hotkey(acc).is_some(), "{acc}");
        }
        assert!(to_hotkey("Command+Nope").is_none());
    }
}
