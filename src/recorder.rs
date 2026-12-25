//! The silent log: one line for every message, file, command and report. It stays on this machine
//! and never goes into memb.

use crate::files::{self, DAY_MS, Lock, now_ms};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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

/// What was said and done for the commits of one working copy.
#[derive(Debug, Default)]
pub struct Heard {
    /// Everything since the last checked commit.
    pub new: Vec<Entry>,
    /// The last two messages before it: one request is often answered with several commits.
    pub earlier: Vec<Entry>,
    /// Messages of the same chats that were written down elsewhere, with the name of that place. A chat
    /// may stand in one project, or in another working copy, and work on this one.
    pub elsewhere: Vec<(String, Entry)>,
    /// What the agent said in these chats, whenever that was. A message such as "yes" answers it.
    pub reports: Vec<Entry>,
}

/// `chats` are those that made the commits; the ones that worked in the folder are found by themselves.
/// `others` are the other projects that are switched on, with their names.
pub fn since(dir: &Path, folder: &str, since: u64, chats: &[String], others: &[(String, PathBuf)]) -> Heard {
    let is_said = |e: &Entry| matches!(e.what, What::Message { .. });
    let is_report = |e: &Entry| matches!(e.what, What::Report { .. });
    let (here, beside): (Vec<_>, Vec<_>) = read(dir).into_iter().partition(|e| e.folder == folder);
    let (new, old): (Vec<_>, Vec<_>) = here.into_iter().partition(|e| e.t >= since);
    let mut chats: Vec<String> = chats.to_vec();
    chats.extend(new.iter().map(|e| e.session.clone()));
    chats.retain(|c| !c.is_empty());
    let ours = |e: &Entry| chats.contains(&e.session);
    let mut heard =
        Heard { reports: new.iter().chain(&old).filter(|e| is_report(e)).cloned().collect(), ..Heard::default() };
    let beside = beside.into_iter().map(|e| (e.folder.clone(), e));
    let others =
        others.iter().flat_map(|(name, dir)| read(dir).into_iter().map(move |e| (format!("the project {name}"), e)));
    for (place, entry) in beside.chain(others).filter(|(_, e)| ours(e)) {
        if is_report(&entry) {
            heard.reports.push(entry);
        } else if is_said(&entry) && entry.t >= since {
            heard.elsewhere.push((place, entry));
        }
    }
    let mut said: Vec<_> = old.into_iter().filter(is_said).collect();
    heard.earlier = said.split_off(said.len().saturating_sub(2));
    heard.new = new;
    heard
}

fn read(dir: &Path) -> Vec<Entry> {
    let text = fs::read(path(dir)).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drops what an audited commit no longer needs, except what was said, and everything old.
pub fn forget(dir: &Path, folder: &str, before: u64) -> Result<(), String> {
    let file = path(dir);
    let _lock = Lock::wait(&file.with_extension("lock"))?;
    let oldest = now_ms().saturating_sub(DAYS * DAY_MS);
    let kept: String = read(dir)
        .iter()
        .filter(|e| {
            let is_said = matches!(e.what, What::Message { .. } | What::Report { .. });
            e.t >= oldest && (e.folder != folder || e.t >= before || is_said)
        })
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
        let since = |folder: &str, at: u64| super::since(&dir, folder, at, &[], &[]);
        assert_eq!(since("a", 0).new.len(), 3);
        let heard = since("a", cut);
        assert_eq!((heard.new.len(), heard.earlier.len()), (2, 1));
        // A half-written line is passed over.
        fs::write(dir.join("log.jsonl"), fs::read_to_string(dir.join("log.jsonl")).unwrap() + "{\"t\":1,").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        forget(&dir, "a", now_ms()).unwrap();
        assert_eq!(since("a", 0).new.len(), 2, "the messages stay");
        assert_eq!(since("b", 0).new.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_chat_is_followed_to_where_it_was_written_down() {
        let dir = std::env::temp_dir().join(format!("assay-chat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (here, other) = (dir.join("here"), dir.join("other"));
        let say = |dir: &Path, chat: &str, folder: &str, text: &str| {
            record(dir, chat, folder, "", What::Message { text: text.into() }).unwrap();
        };
        say(&other, "one", "/other", "do it in the first project");
        say(&other, "two", "/other", "somebody else's");
        record(&other, "one", "/other", "", What::Report { text: "Shall I?".into() }).unwrap();
        say(&here, "one", "/here-2", "in another working copy");
        record(&here, "one", "/here", "", What::File { path: "x".into(), ok: true }).unwrap();
        let others = [("second".to_owned(), other)];
        let heard = since(&here, "/here", 0, &[], &others);
        let said: Vec<_> = heard.elsewhere.iter().map(|(place, _)| place.as_str()).collect();
        assert_eq!(said, ["/here-2", "the project second"]);
        assert_eq!(heard.reports.len(), 1);
        // Nothing was written down in this folder: the chat that made the commit is named.
        assert_eq!(since(&here, "/new", 0, &[], &others).elsewhere.len(), 0);
        assert_eq!(since(&here, "/new", 0, &["one".into()], &others).elsewhere.len(), 2);
        assert_eq!(since(&here, "/here", now_ms() + 9, &["one".into()], &others).elsewhere.len(), 0);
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
