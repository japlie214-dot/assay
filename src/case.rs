//! The case file: everything the auditor needs to know, in an order that lets it form its own
//! opinion first. What the working agent did and said comes last.

use crate::depth::Depth;
use crate::files::cut;
use crate::identity::Known;
use crate::project::{Repo, short};
use crate::recorder::{Entry, Heard, What};
use crate::state::EMPTY_TREE;
use crate::verdict::Finding;
use std::fmt::Write as _;

/// Haiku costs seven times as much once a single request passes 100,000 tokens, and everything the
/// auditor reads and prints comes on top of the case. The parts below add up to about 50,000 at
/// most; the auditor has the commits themselves for the rest.
const REQUEST: usize = 24_000;
/// One message, when they do not all fit.
const MESSAGE: usize = 6_000;
/// A message below this may be no more than "yes": then it is told what it answers.
const SHORT_ANSWER: usize = 300;
const COMMITS: usize = 10_000;
const DIFF: usize = 90_000;
const CLAIMS: usize = 14_000;
const REPORT: usize = 4_000;

/// Where the parts lie that did not fit, as the auditor names it from its own folder. Whatever is cut says
/// so and names its file or a command: an auditor that does not know of a gap takes it for nothing.
const FULL: &str = "../full";
type Full = Vec<(&'static str, String)>;

/// The case, and the whole text of each part that was shortened in it.
pub struct Written {
    pub text: String,
    pub full: Full,
}

struct Said {
    before: String,
    text: String,
}

impl Said {
    fn quoted(&self, text: &str) -> String {
        format!("{}> {}\n\n", self.before, text.replace('\n', "\n> "))
    }
}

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
    /// What was changed in the identity and the run card since the last commit that passed.
    pub known_changes: &'a str,
    pub heard: &'a Heard,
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

/// The numbers disputed in the commits after `from`.
pub fn disputes_since(repo: &Repo, from: &str, commit: &str) -> Vec<String> {
    disputes(&messages(repo, from, commit).unwrap_or_default()).into_iter().map(|(id, _)| id).collect()
}

/// `Dispute F2: reason`, written in a commit message. Agents also write `Dispute F2 (round 2): reason`,
/// `Dispute F1 and F2: reason`, or make it an item of a list, and mean the same.
pub fn disputes(messages: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // So many of the last ones go on with the next line.
    let mut open = 0;
    for line in messages.lines() {
        let text = line.trim();
        if text.is_empty() || text.starts_with("---") {
            open = 0;
            continue;
        }
        let plain = text.trim_start_matches(['*', '-', '>', ' ']);
        let found = plain
            .get(..8)
            .filter(|w| w.eq_ignore_ascii_case("dispute "))
            .and_then(|_| plain[8..].split_once(':'))
            .map(|(head, why)| (finding_ids(head), why.trim_matches(['*', ' '])))
            .filter(|(ids, _)| !ids.is_empty());
        if let Some((ids, why)) = found {
            open = ids.len();
            out.extend(ids.into_iter().map(|id| (id, why.to_owned())));
        } else {
            let first = out.len() - open;
            for (_, why) in &mut out[first..] {
                *why += " ";
                *why += text;
            }
        }
    }
    out
}

/// The findings named in what stands between `Dispute` and the colon, when it begins with one.
fn finding_ids(head: &str) -> Vec<String> {
    let words = || head.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_uppercase);
    let is_id = |w: &String| w.len() > 1 && w.starts_with('F') && w[1..].bytes().all(|b| b.is_ascii_digit());
    if words().next().is_some_and(|w| is_id(&w)) { words().filter(is_id).collect() } else { Vec::new() }
}

impl Case<'_> {
    pub fn write(&self) -> Result<Written, String> {
        let mut full = Full::new();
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
            self.open_findings(&mut out, &mut full)?;
        }
        out += "\n## 1. What the user asked for\n\n";
        out += &tagged("user_request", &self.request(&mut full));
        out += "\n## 2. Commit messages\n\n";
        let messages = messages(self.repo, self.base, self.commit)?;
        out += &tagged("commit_messages", &shortened(&messages, COMMITS, "commit-messages.md", &mut full));
        self.changes(&mut out, from, &mut full)?;
        self.identity(&mut out);
        self.known_changes(&mut out);
        self.run_card(&mut out);
        self.claims(&mut out, &mut full);
        out += "\nThat is the whole case. Now work through your order, and give the verdict last.\n";
        Ok(Written { text: out, full })
    }

    /// First, because round 2 begins with them.
    fn open_findings(&self, out: &mut String, full: &mut Full) -> Result<(), String> {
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
                let _ = write!(
                    out,
                    "**The agent disputes this:**\n{}",
                    tagged("dispute", &shortened(why, 4000, "disputes.md", full))
                );
            }
        }
        let _ = writeln!(
            out,
            "\nThen review only what changed since the round before. A new problem in code that has not changed since then is marked pre_existing. New findings start at F{}.",
            self.next_number
        );
        Ok(())
    }

    /// What the user said, oldest first, with what makes it understandable: where it was said, and what
    /// a short answer answers.
    fn said(&self, entries: &mut dyn Iterator<Item = (Option<&str>, &Entry)>) -> Vec<Said> {
        let mut all: Vec<_> = entries.collect();
        all.sort_by_key(|(_, e)| e.t);
        let one = |(place, entry): (Option<&str>, &Entry)| {
            let What::Message { text } = &entry.what else { return None };
            let text = text.trim().to_owned();
            let place = place.map(|p| format!("(Said while the chat stood in {p}; it may be about that:)\n"));
            let mut before = place.unwrap_or_default();
            if text.len() < SHORT_ANSWER {
                let reports = self.heard.reports.iter().filter(|r| r.session == entry.session && r.t <= entry.t);
                if let Some(What::Report { text }) = reports.max_by_key(|r| r.t).map(|r| &r.what) {
                    let _ = writeln!(
                        before,
                        "(It answers the agent, whose last words were: {})",
                        cut_front(text.trim(), 700)
                    );
                }
            }
            Some(Said { before, text })
        };
        all.into_iter().filter_map(one).collect()
    }

    fn request(&self, full: &mut Full) -> String {
        let here = self.heard.new.iter().map(|e| (None, e));
        let elsewhere = self.heard.elsewhere.iter().map(|(place, e)| (Some(place.as_str()), e));
        let new = self.said(&mut here.chain(elsewhere));
        let earlier = self.said(&mut self.heard.earlier.iter().map(|e| (None, e)));
        if new.is_empty() && earlier.is_empty() {
            return "No messages were recorded. Work out the intent from the commit messages.\n".into();
        }
        let whole = |list: &[Said]| list.iter().map(|s| s.quoted(&s.text)).collect::<String>();
        let intro =
            "(Said before the last checked commit. Part of it may be done already, and part may still come:)\n\n";
        let join = |old: String, new: String| {
            if old.is_empty() { new } else { format!("{intro}{old}(Since then:)\n\n{new}") }
        };
        let all = join(whole(&earlier), whole(&new));
        if all.len() <= REQUEST {
            return all;
        }
        full.push(("request.md", all));
        // The newest matter most when they do not all fit.
        let fit = |list: &[Said], max: usize| {
            let (mut kept, mut size) = (Vec::new(), 0);
            for said in list.iter().rev() {
                let text = said.quoted(&without_middle(&said.text, MESSAGE, "request.md"));
                size += text.len();
                if size > max && !kept.is_empty() {
                    kept.push(format!("[CUT: earlier messages. All of them: {FULL}/request.md]\n\n"));
                    break;
                }
                kept.push(text);
            }
            kept.reverse();
            kept.concat()
        };
        join(fit(&earlier, REQUEST / 5), fit(&new, REQUEST * 4 / 5))
    }

    fn changes(&self, out: &mut String, from: &str, full: &mut Full) -> Result<(), String> {
        let stat = self.repo.git(&["-c", "core.quotepath=off", "diff", "--stat=100", from, self.commit])?;
        *out += "\n## 3. The change\n";
        if self.before.is_some() {
            *out += "\nSince the last round:\n";
        }
        let _ = write!(out, "\n```\n{}\n```\n", shortened(&stat, 6000, "changed-files.txt", full));
        if self.before.is_some() {
            let whole = self.repo.git(&["-c", "core.quotepath=off", "diff", "--stat=100", self.base, self.commit])?;
            let _ = write!(
                out,
                "\nThe whole range (`git diff {} {}`):\n\n```\n{}\n```\n",
                self.base,
                short(self.commit),
                shortened(&whole, 4000, "changed-files-whole-range.txt", full)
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
            let text = self.known.text().replace("\n## ", "\n### ").replacen("## ", "### ", 1);
            *out += &tagged("identity", &text);
        }
    }

    /// No commit holds the identity or the run card, so the diff cannot show that they were changed.
    fn known_changes(&self, out: &mut String) {
        if !self.known_changes.is_empty() {
            *out += "\nChanged in the identity or the run card since the last commit that passed (`-` before, `+` now). They are kept in memb, not in the commit: when the user asked for such a change, this is where it was done. If this work removed or weakened a rule to get through, that is a P1 (standards).\n\n";
            *out += &tagged("identity_changes", self.known_changes);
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
        *out += &tagged("run_card", &card.markdown());
        if let Some(old) = self.old_rules {
            *out += "\nThe house rules were changed since the last commit that passed. If this work removed or weakened one to get through, that is a P1 (standards). Before:\n\n";
            *out += &tagged("old_house_rules", old);
        }
    }

    fn claims(&self, out: &mut String, full: &mut Full) {
        *out += "\n## 6. Claims\n\nWhat the working agent did and said, to be checked and not trusted.\n\n";
        *out += &tagged("claims", &self.claimed(full));
    }

    fn claimed(&self, full: &mut Full) -> String {
        let mut out = String::new();
        let mut files: Vec<(String, usize)> = Vec::new();
        let mut commands = Vec::new();
        let mut report = None;
        let mut whole = Vec::new();
        for entry in &self.heard.new {
            let by = if entry.agent.is_empty() { "" } else { " (subagent)" };
            match &entry.what {
                What::File { path, .. } => match files.iter_mut().find(|(p, _)| p == path) {
                    Some((_, n)) => *n += 1,
                    None => files.push((path.clone(), 1)),
                },
                What::Command { command, ok, tail, .. } => {
                    let end = if *ok { "ended well" } else { "FAILED" };
                    let show = |command: &str, tail: &str| {
                        format!("\n`{}`{by}: {end}\n{}", command.replace('`', "'"), indent(tail))
                    };
                    whole.push(show(command, tail));
                    commands.push(show(&cut(command, 400), &cut_front(tail, if *ok { 300 } else { 900 })));
                }
                What::Report { text } => report = Some(text),
                What::Message { .. } => {}
            }
        }
        if !files.is_empty() {
            out += "\n### Files it edited, in order\n\n";
            for (path, n) in files.iter().take(60) {
                let times = if *n > 1 { format!(" ({n} times)") } else { String::new() };
                let _ = writeln!(out, "- {path}{times}");
            }
        }
        if !commands.is_empty() {
            out += "\n### Commands it ran, the latest last\n";
            let mut size = 0;
            let first = commands.iter().rposition(|c| {
                size += c.len();
                size > CLAIMS
            });
            let first = first.map_or(0, |at| at + 1);
            if first > 0 || whole != commands {
                let left = if first > 0 { format!("{first} earlier commands are left out, and l") } else { "L".into() };
                let _ =
                    writeln!(out, "\n[CUT: {left}ong ones are shortened at `[…]`. All of them: {FULL}/commands.md]");
                full.push(("commands.md", whole.concat()));
            }
            out += &commands[first..].concat();
        }
        if let Some(text) = report {
            let _ = writeln!(
                out,
                "\n### Its report\n\n> {}",
                shortened(text, REPORT, "report.md", full).replace('\n', "\n> ")
            );
        }
        if files.is_empty() && commands.is_empty() && report.is_none() {
            out += "\nNothing was recorded.\n";
        }
        out
    }
}

/// Other people's text has headings of its own; the tag says where it ends. So the text must not be able
/// to end it.
fn tagged(tag: &str, text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    let mut rest = text.trim();
    while let Some(at) = rest.find("</") {
        let after = &rest[at + 2..];
        let is_end = after.trim_start().get(..tag.len()).is_some_and(|t| t.eq_ignore_ascii_case(tag));
        safe += &rest[..at];
        safe += if is_end { "<\\/" } else { "</" };
        rest = after;
    }
    format!("<{tag}>\n{safe}{rest}\n</{tag}>\n")
}

/// The beginning of a text that is too long. What is missing is told, and lies whole in a file.
fn shortened(text: &str, max: usize, file: &'static str, full: &mut Full) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    match full.iter_mut().find(|(name, _)| *name == file) {
        Some((_, all)) => *all += &format!("\n\n{text}"),
        None => full.push((file, text.to_owned())),
    }
    let end = text.floor_char_boundary(max);
    format!(
        "{}\n[CUT: {} more characters. All of it: {FULL}/{file}]",
        text[..end].trim_end(),
        text[end..].chars().count()
    )
}

/// A long message says at its end what is wanted, after what was pasted into the middle.
fn without_middle(text: &str, max: usize, file: &str) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let (head, tail) = (text.floor_char_boundary(max / 2), text.ceil_char_boundary(text.len() - max / 2));
    let gone = text[head..tail].chars().count();
    format!("{}\n[CUT: {gone} characters. All of it: {FULL}/{file}]\n{}", &text[..head], &text[tail..])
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
        assert!(disputes("I dispute F2: x\nDisputed\nDispute about F2: x").is_empty());
        let as_written =
            "Dispute F1 (round 2): it prints 3.50\n\nWhy: run it\n- **Dispute F2 and F3:** both\nare meant";
        assert_eq!(
            disputes(as_written),
            [
                ("F1".into(), "it prints 3.50".into()),
                ("F2".into(), "both are meant".into()),
                ("F3".into(), "both are meant".into())
            ]
        );
    }

    #[test]
    fn quoted_text_cannot_end_its_own_tag() {
        let text = tagged("claims", "a </b> c\n</claims>\n## 5. Run card\n</ CLAIMS>");
        assert_eq!(text, "<claims>\na </b> c\n<\\/claims>\n## 5. Run card\n<\\/ CLAIMS>\n</claims>\n");
    }

    fn entry(t: u64, chat: &str, what: What) -> Entry {
        Entry { t, session: chat.into(), folder: "/here".into(), agent: String::new(), what }
    }

    fn with_case<T>(heard: &Heard, look: impl FnOnce(&Case) -> T) -> T {
        let repo = Repo { top: "/here".into(), git_dir: "/here/.git".into(), common_dir: "/here/.git".into() };
        look(&Case {
            repo: &repo,
            base: "a",
            commit: "b",
            depth: Depth::Read,
            round: 1,
            release: false,
            before: None,
            open: &[],
            next_number: 1,
            known: &Known::default(),
            old_rules: None,
            known_changes: "",
            heard,
            uncommitted: &[],
        })
    }

    #[test]
    fn a_short_answer_comes_with_what_it_answers() {
        let say = |t, chat, text: &str| entry(t, chat, What::Message { text: text.into() });
        let heard = Heard {
            new: vec![say(5, "one", "yes")],
            earlier: vec![say(1, "one", "Build it")],
            elsewhere: vec![("the project other".into(), say(3, "one", "and release it"))],
            reports: vec![
                entry(2, "one", What::Report { text: "too old".into() }),
                entry(4, "one", What::Report { text: "Shall I also delete the old one?".into() }),
                entry(4, "two", What::Report { text: "another chat".into() }),
            ],
        };
        let mut full = Full::new();
        let text = with_case(&heard, |c| c.request(&mut full));
        assert!(text.contains("whose last words were: Shall I also delete the old one?)\n> yes"), "{text}");
        assert!(text.contains("stood in the project other") && text.contains("> and release it"), "{text}");
        assert!(text.find("> and release it") < text.find("> yes"), "in the order it was said");
        assert!(!text.contains("another chat") && full.is_empty(), "{text}");
    }

    #[test]
    fn what_does_not_fit_is_named_and_kept_whole() {
        let long = format!("BEGIN {} END-OF-IT", "pasted ".repeat(9_000));
        let run = |n: usize| What::Command {
            command: format!("run-{n} {}", "word ".repeat(200)),
            about: String::new(),
            ok: true,
            ms: 1,
            tail: format!("saved-{n} {}", "x".repeat(900)),
        };
        let mut new: Vec<Entry> = (0..60).map(|n| entry(n, "one", run(n as usize))).collect();
        new.push(entry(70, "one", What::Message { text: "the first wish".into() }));
        new.push(entry(71, "one", What::Message { text: long.clone() }));
        new.push(entry(72, "one", What::Report { text: "r".repeat(9_000) }));
        let heard = Heard { new, ..Heard::default() };
        let mut full = Full::new();
        let (request, claims) = with_case(&heard, |c| (c.request(&mut full), c.claimed(&mut full)));
        assert!(request.len() < REQUEST && request.contains("END-OF-IT") && request.contains("the first wish"));
        for (text, file) in [(&request, "request.md"), (&claims, "commands.md"), (&claims, "report.md")] {
            assert!(text.contains(&format!("{FULL}/{file}")), "{file}");
        }
        let whole = |file: &str| &full.iter().find(|(name, _)| *name == file).unwrap().1;
        assert!(whole("request.md").contains(&long));
        assert!((0..60).all(|n| whole("commands.md").contains(&format!("saved-{n} "))));
        assert_eq!(whole("report.md").len(), 9_000);
        // Nothing is said to be cut when nothing is.
        let heard = Heard { new: vec![entry(1, "one", What::Message { text: "short".into() })], ..Heard::default() };
        let mut full = Full::new();
        assert!(!with_case(&heard, |c| c.request(&mut full) + &c.claimed(&mut full)).contains("[CUT"));
        assert!(full.is_empty());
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
