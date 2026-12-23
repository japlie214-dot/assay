//! The silent log: one line for every message, file, command and report. It stays on this machine
//! and never goes into memb.

use crate::files::{self, DAY_MS, Lock, now_ms};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const DAYS: u64 = 30;
const TAIL_LINES: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum What {
    Message {
        text: String,
    },
    File {
        path: String,
        ok: bool,
    },
    Command {
        command: String,
        #[serde(default)]
        about: String,
        ok: bool,
        #[serde(default)]
        ms: u64,
        /// The last lines of what it printed.
        #[serde(default)]
        tail: String,
    },
    Report {
        text: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub t: u64,
    pub session: String,
    /// The working copy.
    pub folder: String,
    /// The subagent that did it, if one did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    #[serde(flatten)]
    pub what: What,
}

fn path(dir: &Path) -> std::path::PathBuf {
    dir.join("log.jsonl")
}

pub fn record(dir: &Path, session: &str, folder: &str, agent: &str, what: What) -> Result<(), String> {
    let entry = Entry { t: now_ms(), session: session.into(), folder: folder.into(), agent: agent.into(), what };
    files::append_line(&path(dir), &serde_json::to_string(&entry).map_err(|e| e.to_string())?)
}

/// Messages that Claude Code wrote in the user's place.
pub fn is_automatic(text: &str) -> bool {
    let text = text.trim_start();
    text.is_empty()
        || [
            "<task-notification",
            "<system-reminder",
            "<side-sessions-event",
            "<ci-monitor-event",
            "<local-command",
            "<command-name",
            "[SYSTEM NOTIFICATION",
        ]
        .iter()
        .any(|t| text.starts_with(t))
}

/// The end of an output: what a person looks at first.
pub fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let last = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    let start = last.ceil_char_boundary(last.len().saturating_sub(2000));
    last[start..].to_owned()
}

/// The lines since `since` that belong to one working copy, and the last two messages before it: one
/// request is often answered with several commits.
pub fn since(dir: &Path, folder: &str, since: u64) -> (Vec<Entry>, Vec<Entry>) {
    let (new, old): (Vec<_>, Vec<_>) = read(dir).into_iter().filter(|e| e.folder == folder).partition(|e| e.t >= since);
    let mut said: Vec<_> = old.into_iter().filter(|e| matches!(e.what, What::Message { .. })).collect();
    (new, said.split_off(said.len().saturating_sub(2)))
}

fn read(dir: &Path) -> Vec<Entry> {
    let text = fs::read(path(dir)).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drops what an audited commit no longer needs, except the messages, and everything old.
pub fn forget(dir: &Path, folder: &str, before: u64) -> Result<(), String> {
    let file = path(dir);
    let _lock = Lock::wait(&file.with_extension("lock"))?;
    let oldest = now_ms().saturating_sub(DAYS * DAY_MS);
    let kept: String = read(dir)
        .iter()
        .filter(|e| e.t >= oldest && (e.folder != folder || e.t >= before || matches!(e.what, What::Message { .. })))
        .filter_map(|e| Some(serde_json::to_string(e).ok()? + "\n"))
        .collect();
    files::replace(&file, &kept).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_what_is_needed_and_forgets_the_rest() {
        let dir = std::env::temp_dir().join(format!("assay-rec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let say =
            |folder: &str, text: &str| record(&dir, "s", folder, "", What::Message { text: text.into() }).unwrap();
        say("a", "one");
        say("b", "other copy");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let cut = now_ms();
        say("a", "two");
        record(&dir, "s", "a", "", What::File { path: "x".into(), ok: true }).unwrap();
        assert_eq!(since(&dir, "a", 0).0.len(), 3);
        let (new, before) = since(&dir, "a", cut);
        assert_eq!((new.len(), before.len()), (2, 1));
        // A half-written line is passed over.
        fs::write(dir.join("log.jsonl"), fs::read_to_string(dir.join("log.jsonl")).unwrap() + "{\"t\":1,").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        forget(&dir, "a", now_ms()).unwrap();
        assert_eq!(since(&dir, "a", 0).0.len(), 2, "the messages stay");
        assert_eq!(since(&dir, "b", 0).0.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tail_is_the_end() {
        let text: String = (0..50).map(|n| format!("line {n}\n")).collect();
        let tail = tail(&text);
        assert!(tail.starts_with("line 30") && tail.ends_with("line 49"));
        assert!(super::tail(&"é".repeat(5000)).len() <= 2000);
    }
}
