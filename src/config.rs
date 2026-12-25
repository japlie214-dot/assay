//! `config.toml` in Assay's folder. Everything has a default; the file need not exist.

use crate::files;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub model: String,
    pub effort: String,
    /// An audit that takes longer gives no result.
    pub timeout_minutes: u64,
    /// The most one audit may cost, in dollars.
    pub max_budget_usd: f64,
    /// The most steps one audit may take.
    pub max_steps: u32,
    /// The auditor's conversation is summed up when it reaches this size; Claude Code takes no less
    /// than 100,000.
    pub compact_at_tokens: u64,
    /// How long it stays quiet after a commit before the audit starts, so that a few quick commits
    /// become one audit.
    pub settle_seconds: u64,
    /// Where Claude Code and memb are, when they are not in their usual places.
    pub claude: Option<String>,
    pub memb: Option<String>,
    /// The one server that a project with `browser: yes` gets.
    pub browser: Vec<String>,
    /// The program of a browser built on Chromium, for that server to use in place of Google Chrome.
    pub browser_path: Option<String>,
    /// Folders outside the sandbox that audits may really write to, such as one for builds. Linux only.
    #[cfg_attr(windows, allow(dead_code))]
    pub shared_folders: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "haiku".into(),
            effort: "medium".into(),
            timeout_minutes: 30,
            max_budget_usd: 3.0,
            max_steps: 100,
            compact_at_tokens: 250_000,
            settle_seconds: 15,
            claude: None,
            memb: None,
            browser: ["npx", "-y", "@playwright/mcp@latest", "--headless", "--isolated"].map(String::from).into(),
            browser_path: None,
            shared_folders: Vec::new(),
        }
    }
}

impl Config {
    pub fn read() -> Result<Self, String> {
        let path = files::home().join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e.message())),
            Err(_) => Ok(Self::default()),
        }
    }

    /// A file with a mistake in it counts as absent; `assay doctor` shows the mistake.
    pub fn load() -> Self {
        Self::read().unwrap_or_default()
    }
}
