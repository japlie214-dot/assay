//! The case file: everything the auditor needs to know, in an order that lets it form its own
//! opinion first. What the working agent did and said comes last.

use crate::depth::Depth;
use crate::files::cut;
use crate::identity::Known;
use crate::project::{Repo, short};
use crate::recorder::{Entry, What};
use crate::state::EMPTY_TREE;
use crate::verdict::Finding;
use std::fmt::Write as _;

/// Haiku costs seven times as much once a single request passes 100,000 tokens, and everything the
/// auditor reads and prints comes on top of the case. The parts below add up to about 50,000 at
/// most; the auditor has the commits themselves for the rest.
const REQUEST: usize = 20_000;
const COMMITS: usize = 10_000;
const DIFF: usize = 90_000;
const CLAIMS: usize = 14_000;
const REPORT: usize = 4_000;

pub struct Case<'a> {
    pub repo: &'a Repo,
    pub base: &'a str,
    pub commit: &'a str,
    pub depth: Depth,
    pub round: u32,
    pub release: bool,
    /// The commit of the round before.
    pub before: Option<&'a str>,
    pub open: &'a [Finding],
    pub next_number: usize,
    pub known: &'a Known,
    /// The house rules at the last commit that passed, when they have changed since.
    pub old_rules: Option<&'a str>,
    pub log: &'a [Entry],
    /// The last messages before the commit this one is compared with.
    pub earlier: &'a [Entry],
    pub uncommitted: &'a [String],
}

/// The changed files between two commits, renames as their new name.
pub fn changed_files(repo: &Repo, base: &str, commit: &str) -> Result<Vec<String>, String> {
    let out = repo.git(&["-c", "core.quotepath=off", "diff", "--name-only", "-z", base, commit])?;
    Ok(out.split('\0').filter(|f| !f.is_empty()).map(str::to_owned).collect())
}

pub fn diff(repo: &Repo, base: &str, commit: &str) -> Result<String, String> {
    repo.git(&["-c", "core.quotepath=off", "diff", "--no-color", "--no-ext-diff", base, commit])
}

/// The commit messages, oldest first.
pub fn messages(repo: &Repo, base: &str, commit: &str) -> Result<String, String> {
    let range = if base == EMPTY_TREE { commit.to_owned() } else { format!("{base}..{commit}") };
    repo.git(&["log", "--reverse", "--format=%n--- %h%n%B", &range])
}

/// `Dispute F2: reason`, written in a commit message.
pub fn disputes(messages: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut open = false;
    for line in messages.lines() {
        let text = line.trim();
        let found =
            text.get(..8).filter(|w| w.eq_ignore_ascii_case("dispute ")).and_then(|_| text[8..].split_once(':'));
        if let Some((id, why)) = found {
            out.push((id.trim().to_uppercase(), why.trim().to_owned()));
            open = true;
        } else if text.is_empty() || text.starts_with("---") {
            open = false;
        } else if let Some(last) = out.last_mut().filter(|_| open) {
            last.1 += " ";
            last.1 += text;
        }
    }
    out
}

impl Case<'_> {
    pub fn write(&self) -> Result<String, String> {
        let from = self.before.unwrap_or(self.base);
        let base_name = if from == EMPTY_TREE { EMPTY_TREE } else { short(from) };
        let mut out = format!(
            "# Case: commit {}\n\nDepth: **{}**. {}\nRound: {}. Compare with: `git diff {base_name} {}`\n",
            short(self.commit),
            self.depth.name(),
            self.depth.task(),
            self.round,
            short(self.commit),
        );
        if self.release {
            out += "\nThis is the last audit before a release and covers everything since the one before. Look at how the changes work together.\n";
        }
        if !self.open.is_empty() {
            self.open_findings(&mut out)?;
        }
        out += "\n## 1. What the user asked for\n\n";
        out += &self.request();
        out += "\n## 2. Commit messages\n";
        let messages = messages(self.repo, self.base, self.commit)?;
        let _ = writeln!(out, "{}", cut(&messages, COMMITS));
        self.changes(&mut out, from)?;
        self.identity(&mut out);
        self.run_card(&mut out);
        self.claims(&mut out);
        Ok(out)
    }

    /// First, because round 2 begins with them.
    fn open_findings(&self, out: &mut String) -> Result<(), String> {
        let from = self.before.unwrap_or(self.base);
        let since = messages(self.repo, from, self.commit).unwrap_or_default();
        let disputes = disputes(&since);
        *out += "\n## Open findings: rule on each of these first\n";
        for f in self.open {
            let _ = write!(
                out,
                "\n### {} · {:?} · {} · {}\n{}\nSeen: {}\n",
                f.id,
                f.severity,
                f.category.name(),
                f.place(),
                f.summary,
                f.seen
            );
            if !f.quote.is_empty() {
                let _ = writeln!(out, "Breaks: \"{}\"", f.quote);
            }
            for (_, why) in disputes.iter().filter(|(id, _)| *id == f.id) {
                let _ = writeln!(out, "**The agent disputes this:** {}", cut(why, 1500));
            }
        }
        let _ = writeln!(
            out,
            "\nThen review only what changed since round {}. A new problem in code that has not changed since then is marked pre_existing. New findings start at F{}.",
            self.round - 1,
            self.next_number
        );
        Ok(())
    }

    fn request(&self) -> String {
        let quoted = |entries: &[Entry]| -> Vec<String> {
            let texts = entries.iter().filter_map(|e| match &e.what {
                What::Message { text } if !is_automatic(text) => Some(text.trim()),
                _ => None,
            });
            texts.map(|t| format!("> {}\n\n", cut(t, 5000).replace('\n', "\n> "))).collect()
        };
        let mut said = quoted(self.log);
        let earlier = quoted(self.earlier);
        if !earlier.is_empty() {
            let intro =
                "(Said before the last checked commit. Part of it may be done already, and part may still come:)\n\n";
            said.insert(0, format!("{intro}{}(Since then:)\n\n", cut(&earlier.concat(), 5000) + "\n\n"));
        }
        if said.is_empty() {
            return "No messages were recorded. Work out the intent from the commit messages.\n".into();
        }
        // The newest matter most when they do not all fit.
        let (mut kept, mut size) = (Vec::new(), 0);
        for text in said.iter().rev() {
            size += text.len();
            if size > REQUEST && !kept.is_empty() {
                kept.push("(earlier messages left out)\n\n".to_owned());
                break;
            }
            kept.push(text.clone());
        }
        kept.reverse();
        kept.concat()
    }

    fn changes(&self, out: &mut String, from: &str) -> Result<(), String> {
        let stat = self.repo.git(&["-c", "core.quotepath=off", "diff", "--stat=100", from, self.commit])?;
        *out += "\n## 3. The change\n";
        if self.before.is_some() {
            *out += "\nSince the last round:\n";
        }
        let _ = write!(out, "\n```\n{}\n```\n", cut(&stat, 6000));
        if self.before.is_some() {
            let whole = self.repo.git(&["-c", "core.quotepath=off", "diff", "--stat=100", self.base, self.commit])?;
            let _ = write!(
                out,
                "\nThe whole range (`git diff {} {}`):\n\n```\n{}\n```\n",
                self.base,
                short(self.commit),
                cut(&whole, 4000)
            );
        }
        let text = fit(&diff(self.repo, from, self.commit)?, DIFF, from, self.commit);
        // A longer fence than any in the diff.
        let _ = write!(out, "\n`````diff\n{text}\n`````\n");
        if !self.uncommitted.is_empty() {
            *out += "\nNot committed at that moment, so missing from this copy. If the change needs one of these, that is a finding:\n";
            for file in self.uncommitted.iter().take(40) {
                let _ = writeln!(out, "- `{file}`");
            }
        }
        Ok(())
    }

    fn identity(&self, out: &mut String) {
        *out += "\n## 4. Identity: what this project wants to be\n\n";
        if self.known.layers.is_empty() {
            *out += "None is written down. Leave out step 5; there can be no identity findings.\n";
        } else {
            let _ = writeln!(out, "{}", self.known.text().replace("\n## ", "\n### ").replacen("## ", "### ", 1));
        }
    }

    fn run_card(&self, out: &mut String) {
        *out += "\n## 5. Run card: how to use it safely\n\n";
        let Some(card) = &self.known.card else {
            *out += "There is none. Find out how to run it from the README and the code. Stay inside this copy, use only data you make yourself, and send nothing to other services.\n";
            return;
        };
        if !card.approved {
            *out += "This card is a draft that the user has not approved yet. Trust the part Never, and be careful with the rest.\n\n";
        }
        let _ = writeln!(out, "{}", card.markdown());
        if let Some(old) = self.old_rules {
            let _ = writeln!(
                out,
                "\nThe house rules were changed since the last commit that passed. If this work removed or weakened one to get through, that is a P1 (standards). Before:\n\n{old}"
            );
        }
    }

    fn claims(&self, out: &mut String) {
        *out += "\n## 6. Claims\n\nWhat the working agent did and said, to be checked and not trusted.\n";
        let mut files: Vec<(String, usize)> = Vec::new();
        let mut commands = Vec::new();
        let mut report = None;
        for entry in self.log {
            let by = if entry.agent.is_empty() { "" } else { " (subagent)" };
            match &entry.what {
                What::File { path, .. } => match files.iter_mut().find(|(p, _)| p == path) {
                    Some((_, n)) => *n += 1,
                    None => files.push((path.clone(), 1)),
                },
                What::Command { command, ok, tail, .. } => {
                    let tail = if *ok { cut_front(tail, 300) } else { cut_front(tail, 900) };
                    let end = if *ok { "ended well" } else { "FAILED" };
                    commands.push(format!("\n`{}`{by}: {end}\n{}", cut(command, 400).replace('`', "'"), indent(&tail)));
                }
                What::Report { text } => report = Some(text),
                What::Message { .. } => {}
            }
        }
        if !files.is_empty() {
            *out += "\n### Files it edited, in order\n\n";
            for (path, n) in files.iter().take(60) {
                let times = if *n > 1 { format!(" ({n} times)") } else { String::new() };
                let _ = writeln!(out, "- {path}{times}");
            }
        }
        if !commands.is_empty() {
            *out += "\n### Commands it ran, the latest last\n";
            let mut size = 0;
            let first = commands.iter().rposition(|c| {
                size += c.len();
                size > CLAIMS
            });
            let first = first.map_or(0, |at| at + 1);
            if first > 0 {
                let _ = writeln!(out, "\n({first} earlier commands left out)");
            }
            *out += &commands[first..].concat();
        }
        if let Some(text) = report {
            let _ = writeln!(out, "\n### Its report\n\n> {}", cut(text, REPORT).replace('\n', "\n> "));
        }
        if files.is_empty() && commands.is_empty() && report.is_none() {
            *out += "\nNothing was recorded.\n";
        }
    }
}

/// Messages that Claude Code wrote in the user's place.
fn is_automatic(text: &str) -> bool {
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

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("    {l}\n")).collect()
}

fn cut_front(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let start = text.ceil_char_boundary(text.len() - max);
    format!("[…] {}", &text[start..])
}

/// Files a program wrote: their size says enough.
fn is_generated(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    ["Cargo.lock", "package-lock.json", "yarn.lock", "pnpm-lock.yaml", "poetry.lock", "uv.lock", "go.sum"]
        .contains(&name)
        || name.contains(".min.")
        || name.ends_with(".map")
        || name.ends_with(".snap")
}

/// The diff within `max` bytes. Small files stay whole; the large ones share what is left, and each
/// cut names the command that shows the rest.
fn fit(diff: &str, max: usize, from: &str, to: &str) -> String {
    let mut parts: Vec<(String, String)> = Vec::new();
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            let path = line.trim_end().rsplit(" b/").next().unwrap_or_default().trim_end_matches('"').to_owned();
            parts.push((path, String::new()));
        }
        if let Some((_, text)) = parts.last_mut() {
            text.push_str(line);
        }
    }
    let size = |(path, text): &(String, String)| if is_generated(path) { 200 } else { text.len() };
    let mut sizes: Vec<usize> = parts.iter().map(size).collect();
    sizes.sort_unstable();
    let (mut left, mut share) = (max, usize::MAX);
    for (i, s) in sizes.iter().enumerate() {
        let even = left / (sizes.len() - i);
        if *s > even {
            share = even.max(300);
            break;
        }
        left -= s;
    }
    let mut out = String::new();
    for (path, text) in &parts {
        let show =
            format!("git diff {} {} -- \"{path}\"", if from == EMPTY_TREE { from } else { short(from) }, short(to));
        if is_generated(path) {
            let _ = writeln!(out, "diff of {path}: {} lines, written by a program, left out", text.lines().count());
        } else if text.len() > share {
            let mut end = text.floor_char_boundary(share);
            end = text[..end].rfind('\n').map_or(end, |n| n + 1);
            let _ = writeln!(
                out,
                "{}[CUT: {} more lines of this file. See: {show}]",
                &text[..end],
                text[end..].lines().count()
            );
        } else {
            out += text;
        }
        // Thousands of small files.
        if out.len() > max + 8_000 {
            out += "[CUT: more files changed; the list above has them all]\n";
            break;
        }
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disputes_are_read_from_commit_messages() {
        let text = "Repair\n\nDispute F2: the limit is meant,\nthe user asked for 10\n\nCheck: run it\ndispute f3: no";
        assert_eq!(
            disputes(text),
            [("F2".into(), "the limit is meant, the user asked for 10".into()), ("F3".into(), "no".into())]
        );
        assert!(disputes("I dispute F2: x\nDisputed").is_empty());
    }

    #[test]
    fn a_large_diff_is_cut_where_it_is_large() {
        let part = |name: &str, lines: usize| {
            format!("diff --git a/{name} b/{name}\n{}", "+some line of code\n".repeat(lines))
        };
        let diff =
            part("small.rs", 5) + &part("huge.rs", 20_000) + &part("Cargo.lock", 9_000) + &part("big one.rs", 9_000);
        let text = fit(&diff, 50_000, "aaaaaaaaaa", "bbbbbbbbbb");
        assert!(text.len() < 52_000, "{}", text.len());
        assert!(text.contains(&part("small.rs", 5)));
        assert_eq!(text.matches("[CUT").count(), 2);
        assert!(text.contains("git diff aaaaaaa bbbbbbb -- \"big one.rs\""));
        assert!(text.contains("Cargo.lock: 9001 lines"));
        // Nothing is cut when it fits.
        let small = part("a", 3) + &part("b", 4);
        assert_eq!(fit(&small, 50_000, "a", "b"), small.trim_end());
        let many: String = (0..5000).map(|n| part(&format!("f{n}"), 3)).collect();
        assert!(fit(&many, 50_000, "a", "b").len() < 60_000);
    }
}
