//! One audit from the commit to the saved verdict.

use crate::auditor::{self, Job, Report, Trouble};
use crate::case::{self, Case};
use crate::config::Config;
use crate::depth::{self, Depth};
use crate::files::{self, now_ms};
use crate::identity::Known;
use crate::mask::Masker;
use crate::memb::{Memb, Pocket};
use crate::project::{self, Project, Repo, short};
use crate::record::{self, Record};
use crate::recorder;
use crate::state::{Chain, EMPTY_TREE, End, Kind, MAX_ROUNDS, Outcome, State, Wanted, base_of};
use crate::verdict::{self, Decision, Facts, Finding, Severity, Verdict};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Why there is no verdict.
enum Stop {
    Broken(String),
    NoResult(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Self {
        Self::Broken(why)
    }
}

/// What is audited, and against what.
struct Range {
    base: String,
    round: u32,
    chain: Option<Chain>,
    release: bool,
}

/// The tag of the release before this commit.
pub fn last_release(repo: &Repo, commit: &str) -> Option<String> {
    let tag = repo.git(&["describe", "--tags", "--abbrev=0", &format!("{commit}^")]).ok()?;
    repo.commit(&tag).ok()
}

/// Whether everything since the last release was looked at as a whole, by use.
pub fn is_release_checked(state: &State, repo: &Repo, commit: &str) -> bool {
    let from = release_base(state, repo, commit);
    from.as_deref() == Some(commit)
        || state.cleared.iter().any(|c| {
            c.commit == commit
                && (c.kind == Kind::Allowed
                    || (c.kind == Kind::Pass
                        && c.depth == Some(Depth::Journey)
                        && (c.base == EMPTY_TREE || from.as_ref().is_some_and(|f| repo.is_ancestor(&c.base, f)))))
        })
}

fn release_base(state: &State, repo: &Repo, commit: &str) -> Option<String> {
    last_release(repo, commit).or_else(|| {
        let start = state.cleared.iter().find(|c| c.kind == Kind::Start)?;
        repo.is_ancestor(&start.commit, commit).then(|| start.commit.clone())
    })
}

/// Runs the audit and never fails: whatever goes wrong is an outcome with a reason.
pub fn perform(project: &Project, group: &[Wanted], masker: &Masker, config: &Config) -> Outcome {
    let newest = &group[group.len() - 1];
    let release = group.iter().any(|w| w.release);
    let (end, text) = match audit(project, group, masker, config) {
        Ok((pass, text)) => (if pass { End::Pass } else { End::Fail }, text),
        Err(Stop::NoResult(why)) => (
            End::NoResult,
            format!(
                "Assay looked at {} and has no result: {why}. This is not a pass, so push stays closed. Run `{}` for another try; if that fails too, tell the user.",
                short(&newest.commit),
                crate::command("audit")
            ),
        ),
        Err(Stop::Broken(why)) => {
            files::note_error("audit", &why);
            (
                End::Broken,
                format!(
                    "No audit took place for {}: {why}. Push is open, but nobody has checked this commit.",
                    short(&newest.commit)
                ),
            )
        }
    };
    Outcome {
        commit: newest.commit.clone(),
        with: group[..group.len() - 1].iter().map(|w| w.commit.clone()).collect(),
        end,
        text,
        at: now_ms(),
        release,
        delivered: false,
    }
}

fn range(state: &State, repo: &Repo, wanted: &Wanted, release: bool) -> Result<Range, Stop> {
    let commit = &wanted.commit;
    let unchecked = state.unchecked(repo, commit)?;
    let mut base = base_of(repo, &unchecked);
    if unchecked.is_empty() {
        // Asked for by hand on a commit that is already through: the same stretch again.
        base = state
            .cleared
            .iter()
            .find(|c| c.commit == *commit && !c.base.is_empty())
            .map(|c| c.base.clone())
            .or_else(|| repo.commit(&format!("{commit}^1")).ok());
    }
    if release {
        base = release_base(state, repo, commit);
    }
    let base = base.unwrap_or_else(|| EMPTY_TREE.to_owned());
    let chain = state.chain(repo, commit, &base, wanted.branch.as_deref()).map(|at| state.chains[at].clone());
    Ok(match chain {
        Some(c) => Range {
            // The first failure may have been looked at from further back than what is new now.
            base: if release { base } else { c.base.clone() },
            round: c.round + 1,
            release: release || c.release,
            chain: Some(c),
        },
        None => Range { base, round: 1, chain: None, release },
    })
}

fn audit(project: &Project, group: &[Wanted], masker: &Masker, config: &Config) -> Result<(bool, String), Stop> {
    let started = Instant::now();
    let wanted = &group[group.len() - 1];
    let commit = wanted.commit.as_str();
    let folder = PathBuf::from(&wanted.folder);
    let repo = Repo::find(&folder).ok_or_else(|| format!("{} is not a repository any more", folder.display()))?;

    let pocket = project.pocket();
    let mut memb = Memb::start()?;
    let read_only = match memb.pocket(&pocket)? {
        Pocket::Open => None,
        Pocket::ReadOnly(why) => Some(why),
    };
    if read_only.is_none() {
        record::empty_outbox(&mut memb);
    }
    let nodes = memb.nodes(&pocket)?;
    drop(memb); // nothing of memb stays open while the auditor works
    let known = Known::from_nodes(&nodes);
    known.cache(project);

    let state = State::read(&project.dir())?;
    let range = range(&state, &repo, wanted, group.iter().any(|w| w.release))?;
    let base = range.base.as_str();
    let before = range.chain.as_ref().map(|c| c.head.as_str()).filter(|h| repo.commit(h).is_ok());
    let changed = case::changed_files(&repo, base, commit)?;
    let since_before = match before {
        Some(b) => case::changed_files(&repo, b, commit)?,
        None => changed.clone(),
    };
    let depth = if range.release || group.iter().any(|w| w.deep) {
        Depth::Journey
    } else {
        depth::needed(&changed, &case::diff(&repo, base, commit)?)
    };
    let open = range.chain.as_ref().map(|c| c.findings.clone()).unwrap_or_default();
    let used = range.chain.as_ref().map(|c| c.used.clone()).unwrap_or_default();
    let since = state.cleared.iter().find(|c| c.commit == base).map_or(0, |_| commit_time(&repo, base));
    let (log, earlier) = recorder::since(&project.dir(), &project::plain(&repo.top), since);
    let rules = known.card.as_ref().map(|c| c.house_rules.clone()).unwrap_or_default();
    let old_rules = state.house_rules.as_deref().filter(|old| !old.is_empty() && **old != rules);

    let text = Case {
        repo: &repo,
        base,
        commit,
        depth,
        round: range.round,
        release: range.release,
        before,
        open: &open,
        next_number: used.iter().filter_map(|u| u[1..].parse::<usize>().ok()).max().unwrap_or(0) + 1,
        known: &known,
        old_rules,
        log: &log,
        earlier: &earlier,
        uncommitted: &wanted.uncommitted,
    }
    .write()?;
    let text = masker.mask(&without_folder(&text, &repo.top))?;

    let id = format!("{}-{}-{}", files::stamp(now_ms()), project.name, short(commit));
    let room = Room::make(&id, &repo, commit, &text)?;
    let untouched = fingerprint(&repo);

    let facts = Facts { open: &open, used: &used, identity: &known.text(), round: range.round, changed: &since_before };
    let browser = known.card.as_ref().is_some_and(|c| c.browser) && depth == Depth::Journey;
    let mut all = Report::default();
    let mut message = format!(
        "Audit commit {}. Its copy is the folder you are in already. Read ../case.md first ({}), then work through your order and give your verdict.",
        short(commit),
        room.case.display()
    );
    let mut decision: Option<Decision> = None;
    for attempt in 0..2 {
        let report = auditor::run(&Job {
            message: &message,
            prompt_file: &room.prompt,
            work: &room.work,
            temp: &room.temp,
            browser,
            config,
        });
        let raw = report.verdict.clone();
        let trouble = merge(&mut all, report);
        room.keep("transcript.jsonl", &all.transcript, masker);
        if let Some(trouble) = trouble {
            return Err(match trouble {
                Trouble::Broken(why) => Stop::Broken(why),
                Trouble::NoResult(why) => Stop::NoResult(why),
            });
        }
        let Some(raw) = raw else { return Err(Stop::NoResult("the auditor ended without a verdict".into())) };
        room.keep("verdict.json", &serde_json::to_string_pretty(&raw).unwrap_or_default(), masker);
        let wrong = match serde_json::from_value::<Verdict>(raw.clone()) {
            Ok(verdict) => match verdict::decide(verdict, &facts) {
                Ok(good) => {
                    decision = Some(good);
                    break;
                }
                Err(wrong) => wrong,
            },
            Err(e) => vec![e.to_string()],
        };
        if attempt == 1 {
            return Err(Stop::NoResult(format!("the auditor's verdict breaks the rules twice: {}", wrong.join("; "))));
        }
        message = format!(
            "Audit commit {} in the current folder. An audit was done already, but its verdict was sent back:\n- {}\n\nThe verdict was:\n{raw}\n\nRead ../case.md, look again at whatever is needed to put this right, and give a verdict that is true and follows the rules.",
            short(commit),
            wrong.join("\n- ")
        );
    }
    let Some(mut decision) = decision else { return Err(Stop::NoResult("the auditor ended without a verdict".into())) };

    if all.browser_missing {
        decision.changes.push("the browser did not start".into());
        decision.not_checked = format!("The browser this project asks for did not start. {}", decision.not_checked);
    }
    if touched(&all, &repo.top, fingerprint(&repo) != untouched) {
        return Err(Stop::NoResult(format!(
            "the auditor worked in the real project folder ({}) instead of its copy; look at `git status` there and tell the user",
            repo.top.display()
        )));
    }
    if decision.pass
        && let Some(why) = verdict::missing_work(depth, &all.ran, all.used_browser)
    {
        return Err(Stop::NoResult(why));
    }
    for f in &mut decision.fresh {
        f.audit.clone_from(&id);
        let source = repo.git(&["show", &format!("{commit}:{}", f.file)]);
        f.locate(source.as_deref().ok());
        // Words of the auditor may quote what a program printed.
        f.summary = files::cut(&masker.mask(&f.summary)?, 400);
        f.seen = files::cut(&masker.mask(&f.seen)?, 1500);
    }
    decision.summary = masker.mask(&decision.summary)?;
    decision.not_checked = masker.mask(&decision.not_checked)?;

    let record = Record::new(
        &id,
        project,
        &repo,
        commit,
        base,
        range.round,
        depth,
        &decision,
        &known,
        &all,
        started.elapsed().as_secs(),
        range.release,
    );
    let saved = record.save_or_wait(read_only);
    settle(project, wanted, &range, depth, &decision, rules)?;
    if decision.pass {
        let _ = recorder::forget(&project.dir(), &project::plain(&repo.top), commit_time(&repo, commit));
    }
    Ok((decision.pass, tell(&decision, &range, commit, saved)))
}

/// Adds one run to the total. Gives its trouble.
fn merge(all: &mut Report, one: Report) -> Option<Trouble> {
    all.ran.extend(one.ran);
    all.wrote.extend(one.wrote);
    all.used_browser |= one.used_browser;
    all.browser_missing |= one.browser_missing;
    all.cost += one.cost;
    all.turns += one.turns;
    all.largest = all.largest.max(one.largest);
    all.transcript += &one.transcript;
    one.trouble
}

fn commit_time(repo: &Repo, commit: &str) -> u64 {
    // The committer's clock counts whole seconds.
    repo.git(&["log", "-1", "--format=%ct", commit]).ok().and_then(|t| t.parse::<u64>().ok()).unwrap_or(0) * 1000
}

fn settle(
    project: &Project,
    wanted: &Wanted,
    range: &Range,
    depth: Depth,
    decision: &Decision,
    rules: String,
) -> Result<(), String> {
    State::change(&project.dir(), |state| {
        if let Some(old) = &range.chain {
            state.chains.retain(|c| c.head != old.head);
        }
        if decision.pass {
            state.clear(&wanted.commit, Kind::Pass, &range.base, Some(depth), "");
            state.house_rules = Some(rules);
            return;
        }
        let mut used = range.chain.as_ref().map(|c| c.used.clone()).unwrap_or_default();
        used.extend(decision.fresh.iter().map(|f| f.id.clone()));
        state.chains.push(Chain {
            base: range.base.clone(),
            branch: wanted.branch.clone(),
            head: wanted.commit.clone(),
            round: range.round,
            findings: blocking(decision),
            used,
            release: range.release,
        });
        // A pass from before does not outlive a failure of the same commit.
        state.cleared.retain(|c| c.commit != wanted.commit || c.kind == Kind::Start);
    })
}

fn blocking(decision: &Decision) -> Vec<Finding> {
    decision.still_open.iter().chain(&decision.fresh).filter(|f| f.blocks()).cloned().collect()
}

/// What the working agent reads.
fn tell(decision: &Decision, range: &Range, commit: &str, saved: Option<String>) -> String {
    let commit = short(commit);
    let remarks = decision.fresh.iter().filter(|f| !f.blocks()).count();
    let note = saved.map(|why| format!(" (The result waits to be saved: {why}.)")).unwrap_or_default();
    if decision.pass {
        let what = if range.release { "The whole range since the last release passed with" } else { "Assay passed" };
        let more = match remarks {
            0 => String::new(),
            1 => format!(" One remark, nothing that blocks: `{}`.", crate::command("findings")),
            n => format!(" {n} remarks, none that block: `{}`.", crate::command("findings")),
        };
        return format!("{what} {commit}. It may be pushed.{more}{note}");
    }
    let open = blocking(decision);
    let mut out = format!(
        "Assay found {} in {commit} that must be repaired before it can be pushed (round {} of {MAX_ROUNDS}).\n",
        if open.len() == 1 { "a problem".to_owned() } else { format!("{} problems", open.len()) },
        range.round
    );
    for f in &open {
        out += &describe(f);
        if let Some(r) = decision.rulings.iter().find(|r| r.id == f.id) {
            out += &format!("Still open: {}\n", files::cut(&r.note, 600));
        }
    }
    if range.round >= MAX_ROUNDS {
        out += &format!(
            "\nThat was round {} and Assay stops here: it does not check this work again by itself. Do not try another repair now. Tell the user in plain words what is still open and ask what they want: another round (`{}`), or to let this commit through as it is, which only they can do, by typing this here themselves with the `!` in front:\n! {}\n",
            range.round,
            crate::command("audit"),
            crate::command(&format!("allow {commit} --reason \"...\""))
        );
    } else {
        out += "\nRepair this and commit; the new commit is checked by itself. If a finding is wrong, do not change the code for it: put a line `Dispute F1: <reason>` in the commit message (an empty commit will do), and the auditor rules on it.\n";
    }
    out + &note
}

pub fn describe(f: &Finding) -> String {
    let severity = match f.severity {
        Severity::P0 => "P0, blocks",
        Severity::P1 => "P1, blocks",
        Severity::P2 => "remark",
    };
    let severity = if f.pre_existing { "was there before" } else { severity };
    let place = if f.file.is_empty() { String::new() } else { format!(" · {}", f.place()) };
    let quote = if f.quote.is_empty() { String::new() } else { format!("Breaks: \"{}\"\n", f.quote.trim()) };
    format!(
        "\n{} ({severity}, {}){place}\n{}\nSeen: {}\n{quote}",
        f.id,
        f.category.name(),
        f.summary.trim(),
        f.seen.trim()
    )
}

/// The path of the real project, in every spelling, becomes `.`: the auditor has no use for it, and
/// what it does not know it does not touch.
fn without_folder(text: &str, top: &Path) -> String {
    let mut out = text.to_owned();
    for name in spellings(top) {
        out = replace_any_case(&out, &name, ".");
    }
    out
}

fn spellings(top: &Path) -> Vec<String> {
    let slash = top.to_string_lossy().replace('\\', "/");
    let mut all = vec![slash.replace('/', "\\\\"), slash.replace('/', "\\"), slash.clone()];
    if let Some((drive, rest)) = slash.split_once(":/") {
        all.push(format!("/{}/{rest}", drive.to_lowercase()));
    }
    all
}

fn replace_any_case(text: &str, name: &str, with: &str) -> String {
    // Only ASCII letters change their case here, so places in both texts are the same.
    let (low, name) = (text.to_ascii_lowercase(), name.to_ascii_lowercase());
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    while let Some(found) = low[at..].find(&name) {
        let end = at + found + name.len();
        out.push_str(&text[at..at + found]);
        // `C:\x\Assay2` is another folder.
        let whole = !low[end..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        out.push_str(if whole { with } else { &text[at + found..end] });
        at = end;
    }
    out + &text[at..]
}

/// Whether the auditor worked on the real folder. Others may be editing it at the same time, so a
/// change alone proves nothing: the auditor must also have named the folder.
fn touched(report: &Report, top: &Path, changed: bool) -> bool {
    let names = spellings(top);
    let names_it = |text: &str| names.iter().any(|n| replace_any_case(text, n, "\u{1}").contains('\u{1}'));
    report.wrote.iter().any(|p| names_it(p)) || (changed && report.ran.iter().any(|r| names_it(&r.command)))
}

/// The state of the real folder: its commit, and every file that differs from it with size and time.
fn fingerprint(repo: &Repo) -> String {
    let status = repo.git(&["status", "--porcelain", "-z", "--untracked-files=all"]).unwrap_or_default();
    let mut out = repo.head().unwrap_or_default();
    for item in status.split('\0') {
        out += item;
        if let Some(meta) = item.get(3..).and_then(|p| std::fs::metadata(repo.top.join(p)).ok()) {
            out += &format!("{}{:?}", meta.len(), meta.modified().ok());
        }
    }
    out
}

/// The auditor's folder: the case, its own copy of the commit, a place for temporary files.
struct Room {
    dir: PathBuf,
    work: PathBuf,
    temp: PathBuf,
    case: PathBuf,
    prompt: PathBuf,
}

impl Room {
    fn make(id: &str, repo: &Repo, commit: &str, case: &str) -> Result<Self, String> {
        let dir = files::home().join("audits").join(id);
        let room = Self {
            work: dir.join("work"),
            temp: dir.join("temp"),
            case: dir.join("case.md"),
            prompt: dir.join("auditor.md"),
            dir,
        };
        std::fs::create_dir_all(&room.temp).map_err(|e| format!("{}: {e}", room.temp.display()))?;
        files::replace(&room.case, case).map_err(|e| e.to_string())?;
        files::replace(&room.prompt, auditor::PROMPT).map_err(|e| e.to_string())?;
        // Shares the stored commits and writes nothing into the real repository, not even the note a
        // worktree would leave there.
        let work = room.work.to_string_lossy().into_owned();
        let source = repo.common_dir.to_string_lossy().into_owned();
        project::git(&room.dir, &["clone", "--quiet", "--shared", "--no-checkout", "--no-tags", &source, &work])
            .map_err(|e| format!("the commit could not be copied: {e}"))?;
        for args in [
            &["remote", "remove", "origin"][..],
            &["-c", "advice.detachedHead=false", "checkout", "--quiet", "--detach", commit],
            &["config", "user.name", "auditor"],
            &["config", "user.email", "auditor@example.invalid"],
        ] {
            project::git(&room.work, args).map_err(|e| format!("the commit could not be copied: {e}"))?;
        }
        Ok(room)
    }

    /// Kept for a person who wants to know why. Without credentials, or not at all.
    fn keep(&self, name: &str, text: &str, masker: &Masker) {
        let written =
            masker.mask(text).and_then(|t| files::replace(&self.dir.join(name), &t).map_err(|e| e.to_string()));
        if let Err(e) = written {
            files::note_error("audit", &e);
        }
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        for dir in [&self.work, &self.temp] {
            if !files::remove_folder(dir) {
                files::note_error("audit", &format!("{} could not be removed", dir.display()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_folder_is_hidden_in_every_spelling() {
        let top = Path::new("C:\\Projects\\Assay");
        let text = "C:\\Projects\\Assay\\src c:/projects/assay/x /c/Projects/Assay \"C:\\\\Projects\\\\Assay\\\\a\" C:\\Projects\\Assay2 é";
        if cfg!(windows) {
            assert_eq!(without_folder(text, top), ".\\src ./x . \".\\\\a\" C:\\Projects\\Assay2 é");
        }
    }

    #[test]
    fn only_the_auditor_is_blamed_for_what_it_did() {
        let top = Path::new("C:\\Projects\\x");
        let ran = |c: &str| Report { ran: vec![verdict::Ran { command: c.into(), ok: true }], ..Report::default() };
        assert!(!touched(&ran("python a.py"), top, true), "someone else edited");
        assert!(!touched(&ran("dir C:\\Projects\\x"), top, false), "it only looked");
        assert!(touched(&ran("del C:\\projects\\x\\a.py"), top, true));
        let wrote = Report { wrote: vec!["C:\\Projects\\x\\t.py".into()], ..Report::default() };
        assert!(touched(&wrote, top, false));
    }
}
