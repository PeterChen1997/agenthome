//! 默认目录。已拍板：归档目录 `~/AgentHome`，index 层在其下，不同步。

use std::path::PathBuf;

/// `~/AgentHome`
pub fn default_data_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("AgentHome")
}

/// `~/AgentHome/index/agenthome.db`
pub fn default_index_db() -> PathBuf {
    default_data_dir().join("index").join("agenthome.db")
}

/// `~/AgentHome/device.json`：本机设备身份（安装 UUID、会话标签、事件键密钥），见 `device.rs`。
pub fn device_identity_path() -> PathBuf {
    default_data_dir().join("device.json")
}

/// `~/AgentHome/usage/usage.db`：采集端本地用量库（`usage_store.rs`）。和索引库不同，不能删了重建。
pub fn default_usage_db() -> PathBuf {
    default_data_dir().join("usage").join("usage.db")
}

/// `~/AgentHome/remote/usage.db`：Mac 端远程用量导入库（`usage_import.rs`）。和索引库分开，
/// 删索引库重建不影响它。
pub fn default_remote_usage_db() -> PathBuf {
    default_data_dir().join("remote").join("usage.db")
}

/// `~/AgentHome/raw`：raw 层原件归档。
pub fn raw_dir() -> PathBuf {
    default_data_dir().join("raw")
}

/// 与索引库配套的 raw 层目录：`<X>/index/agenthome.db` 对应 `<X>/raw`，
/// 其他位置的库（测试、`--db`）对应同目录下的 `raw`。
pub fn raw_dir_for_db(db: &std::path::Path) -> PathBuf {
    let parent = db.parent().unwrap_or(std::path::Path::new("."));
    if parent.file_name().is_some_and(|n| n == "index")
        && let Some(data_dir) = parent.parent()
    {
        return data_dir.join("raw");
    }
    parent.join("raw")
}

/// 与索引库配套的备份目录，规则同 `raw_dir_for_db`：`<X>/index/agenthome.db` 对应 `<X>/backup`
/// （默认即 `~/AgentHome/backup`，和应用内更新留下的旧版 `.app` 同一处）。
pub fn backup_dir_for_db(db: &std::path::Path) -> PathBuf {
    let parent = db.parent().unwrap_or(std::path::Path::new("."));
    if parent.file_name().is_some_and(|n| n == "index")
        && let Some(data_dir) = parent.parent()
    {
        return data_dir.join("backup");
    }
    parent.join("backup")
}

/// `~/.claude/projects`
pub fn claude_projects_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join("projects")
}

/// `~/.codex/sessions`
pub fn codex_sessions_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".codex")
        .join("sessions")
}

/// `~/.codex/archived_sessions`：Codex 把归档的会话从 `sessions/YYYY/MM/DD/` 挪到这里（平铺、多为 `.zst`）。
pub fn codex_archived_sessions_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".codex")
        .join("archived_sessions")
}

/// `~/.gemini/antigravity-cli`：Antigravity CLI（`agy`）的数据目录。
pub fn antigravity_cli_dir() -> PathBuf {
    gemini_dir().join("antigravity-cli")
}

/// `~/.gemini`：Gemini CLI（`tmp/<项目>/chats/`）与 Antigravity（`antigravity/conversations/`）的共同根目录。
pub fn gemini_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".gemini")
}

/// `$XDG_DATA_HOME/opencode`，没设时 `~/.local/share/opencode`：OpenCode 的数据目录。
/// OpenCode 在 macOS 上也按 XDG 走，不用 `~/Library`；XDG 规定相对路径无效，忽略。
pub fn opencode_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local")
                .join("share")
        })
        .join("opencode")
}

/// `~/AgentHome/signals`：statusline 包装脚本等外部信号落盘目录。
pub fn signals_dir() -> PathBuf {
    default_data_dir().join("signals")
}

/// `~/AgentHome/signals/claude-statusline.json`
pub fn claude_statusline_path() -> PathBuf {
    signals_dir().join("claude-statusline.json")
}

/// `~/.claude/settings.json`：Claude Code 用户级设置（statusLine 在这里配置）。
pub fn claude_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join("settings.json")
}

/// `~/AgentHome/bin`：AgentHome 托管的可执行脚本（statusline 包装脚本）。
pub fn agenthome_bin_dir() -> PathBuf {
    default_data_dir().join("bin")
}
