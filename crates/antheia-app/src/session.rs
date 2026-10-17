//! 编辑器会话与恢复数据。
//!
//! 会话文件只保存轻量状态，不把它混进文档模型，避免输入时序列化整篇文档。
//! 所有写入都采用临时文件替换，进程异常时最多损失最后一次状态更新。

use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct RecentFile {
    pub path: String,
    pub opened_at: u64,
    pub cursor: usize,
    pub scroll: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub autosave: bool,
    pub sidebar: bool,
    pub sidebar_tab: String,
    pub view_mode: String,
    pub font_size: f32,
    /// 深色主题（false = 浅色）。旧配置缺省当深色。
    #[serde(default = "default_true")]
    pub dark_theme: bool,
    /// 打字机模式：光标所在行始终垂直居中。
    #[serde(default)]
    pub typewriter: bool,
    /// 专注模式：非当前段落淡化。
    #[serde(default)]
    pub focus_mode: bool,
    /// 自动配对 + 智能引号。**默认开**（Typora / Obsidian 的默认行为），
    /// 旧 settings.json 没有这个字段时也要是开的，所以用 `default_true`。
    #[serde(default = "default_true")]
    pub auto_pair: bool,
    /// 按住退格键越删越快（字符 → 词 → 行 → 段）。**默认开**：
    /// 系统的等速重复在长删除时太慢，而前 10 次重复仍是逐字符删除，
    /// 手抖多按两下不会误删。不想要就在设置里关掉。
    #[serde(default = "default_true")]
    pub backspace_rush: bool,
    /// 自动保存的静默期（毫秒）。旧 settings.json 没有这个字段，
    /// 反序列化时回落到默认值，不判整个文件无效。
    #[serde(default = "default_autosave_ms")]
    pub autosave_ms: u64,
    /// 显示行号栏。默认**关**：多数写作场景不需要，而它要从正文的
    /// 横向空间里扣掉一块（窄窗口下正文会变窄）。
    #[serde(default)]
    pub line_numbers: bool,
    /// 行滑动动画的时间常数（毫秒）。
    ///
    /// 做成可调是因为「快一点还是慢一点」纯属手感偏好，因人而异。
    /// 默认 32（约 96ms 走完）；**调到 0 就是关掉这个动效**，
    /// 给不喜欢滑动的用户一个出口 —— 而不是替所有人做决定。
    #[serde(default = "default_line_shift_tau")]
    pub line_shift_tau_ms: f32,
    pub recent: Vec<RecentFile>,
}

fn default_line_shift_tau() -> f32 {
    crate::line_shift::LINE_SHIFT_TAU_MS_DEFAULT
}

fn default_autosave_ms() -> u64 {
    1200
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autosave: true,
            sidebar: false,
            sidebar_tab: "outline".into(),
            view_mode: "edit".into(),
            font_size: 16.0,
            dark_theme: true,
            typewriter: false,
            focus_mode: false,
            auto_pair: true,
            backspace_rush: true,
            autosave_ms: default_autosave_ms(),
            line_numbers: false,
            line_shift_tau_ms: default_line_shift_tau(),
            recent: Vec::new(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(v) = std::env::var_os("APPDATA") { return PathBuf::from(v).join("Antheia-MD"); }
    if let Some(v) = std::env::var_os("XDG_CONFIG_HOME") { return PathBuf::from(v).join("antheia-md"); }
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
        .join(".config").join("antheia-md")
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)
}

pub fn load() -> Settings {
    let path = data_dir().join("settings.json");
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    if let Ok(bytes) = serde_json::to_vec_pretty(settings) { let _ = atomic_write(&data_dir().join("settings.json"), &bytes); }
}

pub fn recovery_path() -> PathBuf { data_dir().join("recovery.json") }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recovery {
    pub path: Option<String>,
    pub text: String,
    pub cursor: usize,
    pub saved_at: u64,
}

pub fn write_recovery(recovery: &Recovery) {
    if let Ok(bytes) = serde_json::to_vec(recovery) { let _ = atomic_write(&recovery_path(), &bytes); }
}

pub fn read_recovery() -> Option<Recovery> {
    fs::read(recovery_path()).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn clear_recovery() { let _ = fs::remove_file(recovery_path()); }

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() }

pub fn update_recent(settings: &mut Settings, path: &Path, cursor: usize, scroll: f32) {
    let key = path.to_string_lossy().to_string();
    settings.recent.retain(|r| r.path != key);
    settings.recent.insert(0, RecentFile { path: key, opened_at: now(), cursor, scroll });
    settings.recent.truncate(20);
}
