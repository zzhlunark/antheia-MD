//! 快捷键表：命令的默认组合键加上用户在设置里改过的。
//!
//! 改过的存在设置的 `keys` 里，键是命令名（`Bold`），值是组合键的写法（`Ctrl+Shift+B`），空串表示
//! 清除。整张表放在全局里，菜单、提示、命令面板显示的都是同一份。

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::RwLock;

use cpui::{Key, KeyCode, Mods, Shortcut};

use super::Cmd;

/// 可以改快捷键的命令：命令面板里的全部，加上命令面板本身。
pub(crate) fn commands() -> impl Iterator<Item = Cmd> {
    Cmd::ALL.iter().copied().chain([Cmd::Palette])
}

/// 当前生效的表：(组合键, 命令)。
static TABLE: RwLock<Vec<(Shortcut, Cmd)>> = RwLock::new(Vec::new());
/// 用户改过的，原样留着给设置页和标签用。
static CUSTOM: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// 命令的存储名。
pub(crate) fn id(cmd: Cmd) -> String {
    format!("{cmd:?}")
}

/// 当前平台的内置快捷键；设置中保存的组合键保持原样。
pub(crate) fn default_key(cmd: Cmd) -> Cow<'static, str> {
    let base = cmd.info().1;
    #[cfg(target_os = "macos")]
    if !matches!(cmd, Cmd::NextTab | Cmd::PrevTab) {
        return match cmd {
            Cmd::Redo => Cow::Borrowed("Cmd+Shift+Z"),
            Cmd::Replace => Cow::Borrowed("Cmd+Alt+F"),
            _ => base.strip_prefix("Ctrl+").map_or(Cow::Borrowed(base), |key| Cow::Owned(format!("Cmd+{key}"))),
        };
    }
    Cow::Borrowed(base)
}

/// 按设置重建快捷键表。
pub(crate) fn install(custom: &BTreeMap<String, String>) {
    let table = commands()
        .filter_map(|c| {
            let default = default_key(c);
            let text = custom.get(&id(c)).map_or(default.as_ref(), String::as_str);
            Some((parse(text)?, c))
        })
        .collect();
    if let Ok(mut t) = TABLE.write() {
        *t = table;
    }
    if let Ok(mut c) = CUSTOM.write() {
        *c = custom.clone();
    }
}

/// 命令现在的快捷键（写法同菜单），没有时为空串。
pub(crate) fn label(cmd: Cmd) -> String {
    let custom = CUSTOM.read().ok().and_then(|c| c.get(&id(cmd)).cloned());
    custom.unwrap_or_else(|| default_key(cmd).into_owned())
}

/// 用户是否改过这个命令的快捷键。
pub(crate) fn changed(cmd: Cmd) -> bool {
    CUSTOM.read().is_ok_and(|c| c.get(&id(cmd)).is_some_and(|k| k != default_key(cmd).as_ref()))
}

/// 按下的组合键对应的命令。
pub(crate) fn lookup(s: Shortcut) -> Option<Cmd> {
    let s = normalize(s);
    let table = TABLE.read().ok()?;
    let found = table.iter().find(|(k, _)| *k == s).map(|&(_, c)| c);
    // Ctrl+R 是「查找文件」的老入口，没改过时照样认。
    found.or_else(|| (Some(s) == parse("Ctrl+R") && !changed(Cmd::OpenRecent)).then_some(Cmd::OpenRecent))
}

/// 编辑器不该自己处理、要交给外壳的组合键：用户新设的组合键，以及改掉了的默认组合键
/// （它现在属于别的命令，或者谁也不属于）。
pub(crate) fn taken_from_editor() -> Vec<Shortcut> {
    let Ok(custom) = CUSTOM.read() else { return Vec::new() };
    let mut out = Vec::new();
    for c in commands().filter(|&c| changed(c)) {
        out.extend(parse(default_key(c).as_ref()));
        out.extend(custom.get(&id(c)).and_then(|k| parse(k)));
    }
    out
}

/// 同一个键带 Shift 时，有的平台报的是上档字符（`!`、`?`）：统一回下档的键，字母统一小写。
pub(crate) fn normalize(mut s: Shortcut) -> Shortcut {
    if let KeyCode::Char(c) = s.key {
        let base = match c {
            '!' => '1',
            '@' => '2',
            '#' => '3',
            '$' => '4',
            '%' => '5',
            '^' => '6',
            '&' => '7',
            '*' => '8',
            '(' => '9',
            ')' => '0',
            '_' => '-',
            '+' => '=',
            '{' => '[',
            '}' => ']',
            '|' => '\\',
            ':' => ';',
            '"' => '\'',
            '<' => ',',
            '>' => '.',
            '?' => '/',
            '~' => '`',
            c => c.to_ascii_lowercase(),
        };
        s.key = KeyCode::Char(base);
    }
    if s.mods.cmd && !cfg!(target_os = "macos") {
        s.mods.cmd = false;
        s.mods.ctrl = true;
    }
    s
}

/// 解析菜单上的写法（`Ctrl+Shift+K`、`Ctrl+\`、`Ctrl+=`）。
pub(crate) fn parse(text: &str) -> Option<Shortcut> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // 最后一段是键；键本身可能就是 `+`。
    let (mods, key) = match text.strip_suffix("++") {
        Some(m) => (m, "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let key = match key {
        k if k.chars().count() == 1 => KeyCode::Char(k.chars().next()?.to_ascii_lowercase()),
        k => {
            let spec = if k.eq_ignore_ascii_case("esc") { "escape" } else { k };
            Shortcut::parse(&spec.to_ascii_lowercase())?.key
        }
    };
    let mut m = Mods::default();
    for part in mods.split('+').filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => m.ctrl = true,
            "shift" => m.shift = true,
            "alt" => m.alt = true,
            "cmd" => m.cmd = true,
            _ => return None,
        }
    }
    Some(normalize(Shortcut { mods: m, key }))
}

/// 写成菜单上的样子；只按了修饰键、或者没有 Ctrl / Alt 的普通键时为 `None`（不能当快捷键）。
pub(crate) fn write(s: Shortcut) -> Option<String> {
    let s = normalize(s);
    let function = matches!(s.key, KeyCode::Named(k) if format!("{k:?}").starts_with('F'));
    if !(s.mods.ctrl || s.mods.alt || s.mods.cmd || function) {
        return None;
    }
    if matches!(s.key, KeyCode::Named(Key::Escape)) {
        return None;
    }
    let mut out = String::new();
    for (on, name) in [(s.mods.cmd, "Cmd"), (s.mods.ctrl, "Ctrl"), (s.mods.alt, "Alt"), (s.mods.shift, "Shift")] {
        if on {
            out.push_str(name);
            out.push('+');
        }
    }
    match s.key {
        KeyCode::Char(c) => out.extend(c.to_uppercase()),
        KeyCode::Named(k) => {
            #[cfg(target_os = "macos")]
            out.push_str(&format!("{k:?}"));
            #[cfg(not(target_os = "macos"))]
            out.push_str(&Shortcut { mods: Mods::default(), key: KeyCode::Named(k) }.to_string());
        }
    }
    Some(out)
}

/// 拆成一个个键帽上的字：修饰键在前，方向键换成箭头。写法不对时为空。
pub(crate) fn caps(text: &str) -> Vec<String> {
    let Some(s) = parse(text) else { return Vec::new() };
    let mut out: Vec<String> = [(s.mods.cmd, "Cmd"), (s.mods.ctrl, "Ctrl"), (s.mods.alt, "Alt"), (s.mods.shift, "Shift")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| n.to_string())
        .collect();
    let key = match s.key {
        KeyCode::Char(c) => c.to_uppercase().collect(),
        KeyCode::Named(k) => match k {
            Key::Left | Key::WordLeft => "←".into(),
            Key::Right | Key::WordRight => "→".into(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            _ => Shortcut { mods: Mods::default(), key: s.key }.to_string(),
        },
    };
    out.push(key);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_key_parses_and_writes_back() {
        for c in commands() {
            let text = default_key(c);
            if text.is_empty() {
                continue;
            }
            let s = parse(text.as_ref()).unwrap_or_else(|| panic!("{c:?} 的 {text} 解析不了"));
            assert_eq!(write(s).as_deref(), Some(text.as_ref()), "{c:?}");
        }
    }

    #[test]
    fn shifted_symbols_match_their_key() {
        let typed = Shortcut { mods: Mods { ctrl: true, shift: true, ..Mods::default() }, key: KeyCode::Char('!') };
        assert_eq!(normalize(typed), parse("Ctrl+Shift+1").unwrap());
    }

    #[test]
    fn no_two_commands_share_a_default_key() {
        let keys: Vec<_> = commands().filter_map(|c| parse(default_key(c).as_ref())).collect();
        for (i, a) in keys.iter().enumerate() {
            assert!(!keys[i + 1..].contains(a), "{a} 用了两次");
        }
    }

    #[test]
    fn caps_split_mods_and_key() {
        assert_eq!(caps("Ctrl+Shift+K"), ["Ctrl", "Shift", "K"]);
        assert_eq!(caps("Ctrl++"), ["Ctrl", "="]);
        assert_eq!(caps("Alt+Up"), ["Alt", "↑"]);
        assert_eq!(caps("Ctrl+\\"), ["Ctrl", "\\"]);
        assert!(caps("").is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_defaults_keep_control_and_command_distinct() {
        assert_eq!(default_key(Cmd::Save), "Cmd+S");
        assert_eq!(default_key(Cmd::Redo), "Cmd+Shift+Z");
        assert_eq!(default_key(Cmd::Replace), "Cmd+Alt+F");
        assert_eq!(default_key(Cmd::NextTab), "Ctrl+Tab");
        assert_eq!(default_key(Cmd::PrevTab), "Ctrl+Shift+Tab");
        assert_ne!(parse("Ctrl+B"), parse("Cmd+B"));
        assert_eq!(write(parse("Ctrl+B").unwrap()).as_deref(), Some("Ctrl+B"));
        assert_eq!(write(parse("Ctrl+Tab").unwrap()).as_deref(), Some("Ctrl+Tab"));
        assert_eq!(write(parse("Alt+Backspace").unwrap()).as_deref(), Some("Alt+Backspace"));
    }
}
