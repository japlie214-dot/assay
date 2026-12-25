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
use crate::sandbox;
use crate::state::{Chain, EMPTY_TREE, End, Kind, MAX_ROUNDS, Outcome, State, Tracked, Wanted, Why, base_of};
use crate::verdict::{self, Decision, Facts, Finding, Ruled, Severity, Verdict};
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

fn range(state: &State, repo: &Repo, group: &[Wanted]) -> Result<Range, Stop> {
    let wanted = &group[group.len() - 1];
    let release = group.iter().any(|w| w.release);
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
    let chain = chain.map(|c| if c.stopped.is_some() { start_again(c) } else { c });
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

/// The user wanted another round after a stop: everything counts from zero, and what is open stays open.
fn start_again(chain: Chain) -> Chain {
    let findings = chain.findings.into_iter().map(|t| Tracked::new(t.finding)).collect();
    let fixed = chain.fixed.into_iter().map(|t| Tracked::new(t.finding)).collect();
    Chain { round: 0, findings, fixed, stopped: None, ..chain }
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
    let range = range(&state, &repo, group)?;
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
    let browser = known.card.as_ref().is_some_and(|c| c.browser) && depth == Depth::Journey;
    let open: Vec<Finding> = range.chain.iter().flat_map(|c| &c.findings).map(|t| t.finding.clone()).collect();
    let used = range.chain.as_ref().map(|c| c.used.clone()).unwrap_or_default();
    let since = state.cleared.iter().find(|c| c.commit == base).map_or(0, |_| commit_time(&repo, base));
    let chats: Vec<String> = group.iter().map(|w| w.chat.clone()).collect();
    let others: Vec<(String, PathBuf)> = project::list()?
        .into_iter()
        .filter(|p| p.enabled && p.name != project.name)
        .map(|p| (p.name.clone(), project::dir_of(&p.name)))
        .collect();
    let heard = recorder::since(&project.dir(), &project::plain(&repo.top), since, &chats, &others);
    let known_changes = state.known.as_ref().map(|old| known.changes_since(old)).unwrap_or_default();
    let rules = house_rules(&known);
    let old_rules =
        state.house_rules.as_deref().filter(|old| state.known.is_none() && !old.is_empty() && **old != rules);

    let written = Case {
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
        known_changes: &known_changes,
        heard: &heard,
        uncommitted: &wanted.uncommitted,
    }
    .write()?;
    let hide = |text: &str| masker.mask(&without_folder(text, &repo.top));
    let text = hide(&written.text)?;
    let full: Vec<(&str, String)> =
        written.full.iter().map(|(name, all)| Ok((*name, hide(all)?))).collect::<Result<_, String>>()?;

    let id = format!("{}-{}-{}", files::stamp(now_ms()), project.name, short(commit));
    let room = Room::make(&id, &repo, commit, &text, &full)?;
    let untouched = fingerprint(&repo);

    let facts =
        Facts { open: &open, used: &used, identity: &known.text(), changed: before.map(|_| since_before.as_slice()) };
    let mut all = Report::default();
    // The whole case, not its file name: see `auditor::run`.
    let mut message = format!(
        "Audit commit {}. Its copy is the folder you are in already. This is the whole case; it is also at ../case.md, should you lose sight of it. Work through your order and give your verdict.\n\n{text}",
        short(commit),
    );
    let mut decision: Option<Decision> = None;
    for attempt in 0..2 {
        let report = auditor::run(&Job {
            message: &message,
            prompt_file: &room.prompt,
            work: &room.work,
            temp: &room.temp,
            source: &repo.common_dir,
            browser,
            config,
        });
        let raw = report.verdict.clone();
        let trouble = merge(&mut all, report);
        room.keep("transcript.jsonl", &all.transcript, masker);
        match trouble {
            // The same again, once. Nobody has to come and start it by hand for that.
            Some(Trouble::NoVerdict(_)) if attempt == 0 => continue,
            Some(Trouble::Broken(why)) => return Err(Stop::Broken(why)),
            Some(Trouble::NoResult(why) | Trouble::NoVerdict(why)) => return Err(Stop::NoResult(why)),
            None => {}
        }
        let Some(raw) = raw else { return Err(Stop::NoResult("the auditor ended without a verdict".into())) };
        room.keep("verdict.json", &serde_json::to_string_pretty(&raw).unwrap_or_default(), masker);
        let wrong = match serde_json::from_value::<Verdict>(raw.clone()) {
            Ok(verdict) => match verdict::decide(verdict, &facts) {
                Ok(good) => {
                    let missing = good.pass.then(|| verdict::missing_work(depth, &all.ran, all.used_browser)).flatten();
                    decision = Some(good);
                    match missing {
                        // It may still do that. After the second time this is said below.
                        Some(why) if attempt == 0 => vec![why],
                        _ => break,
                    }
                }
                Err(wrong) => wrong,
            },
            Err(e) => vec![e.to_string()],
        };
        if attempt == 1 {
            return Err(Stop::NoResult(format!("the auditor's verdict breaks the rules twice: {}", wrong.join("; "))));
        }
        message = format!(
            "Audit commit {} in the current folder. An audit was done already, but its verdict was sent back:\n- {}\n\nThe verdict was:\n{raw}\n\nLook again at whatever is needed to put this right, and give a verdict that is true and follows the rules. This is the whole case:\n\n{text}",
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
        // The line of a key that somebody wrote into the code is the key.
        f.quote = masker.mask(&f.quote)?;
        f.code = masker.mask(&f.code)?;
    }
    for ruling in &mut decision.rulings {
        ruling.note = masker.mask(&ruling.note)?;
    }
    decision.summary = masker.mask(&decision.summary)?;
    decision.not_checked = masker.mask(&decision.not_checked)?;

    let record = Record::new(
        &id,
        project,
        &repo,
        commit,
        &masker.mask(&repo.subject(commit))?,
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
    let answers = Answers {
        disputed: before.map(|b| case::disputes_since(&repo, b, commit)).unwrap_or_default(),
        changed: before.map(|_| since_before.clone()).unwrap_or_default(),
    };
    let chain = settle(project, wanted, &range, depth, &decision, &known, &answers)?;
    if decision.pass {
        let _ = recorder::forget(&project.dir(), &project::plain(&repo.top), commit_time(&repo, commit));
    }
    Ok((decision.pass, tell(&decision, &range, chain.as_ref(), commit, saved)))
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

fn house_rules(known: &Known) -> String {
    known.card.as_ref().map(|c| c.house_rules.clone()).unwrap_or_default()
}

fn commit_time(repo: &Repo, commit: &str) -> u64 {
    // The committer's clock counts whole seconds.
    repo.git(&["log", "-1", "--format=%ct", commit]).ok().and_then(|t| t.parse::<u64>().ok()).unwrap_or(0) * 1000
}

/// What the agent did about the open findings since the round before.
#[derive(Default)]
struct Answers {
    /// The numbers it disputed.
    disputed: Vec<String>,
    /// The files it changed.
    changed: Vec<String>,
}

impl Answers {
    /// Other work may go on while a finding waits for its repair. Only a change of the file it is about
    /// is taken for an attempt; a repair in another place is left to the limit of rounds.
    fn tried(&self, f: &Finding) -> bool {
        if f.file.is_empty() { !self.changed.is_empty() } else { self.changed.contains(&f.file) }
    }
}

/// Counts what the round means for each finding, and whether going on alone still leads anywhere.
/// Neither the auditor nor the agent has a say in this.
fn count(range: &Range, decision: &Decision, answers: &Answers) -> (Vec<Tracked>, Vec<Tracked>, Option<Why>) {
    let (before, mut fixed) = match &range.chain {
        Some(c) => (c.findings.as_slice(), c.fixed.clone()),
        None => (&[][..], Vec::new()),
    };
    let ruled = |id: &str, state: Ruled| decision.rulings.iter().any(|r| r.id == id && r.state == state);
    let mut open = Vec::new();
    for t in before {
        let id = &t.finding.id;
        if ruled(id, Ruled::Fixed) {
            fixed.push(t.clone());
        } else if ruled(id, Ruled::Open) {
            let mut t = t.clone();
            if answers.disputed.iter().any(|d| d.eq_ignore_ascii_case(id)) {
                t.upheld += 1;
            } else if answers.tried(&t.finding) {
                t.tries += 1;
            }
            open.push(t);
        }
    }
    for f in decision.fresh.iter().filter(|f| f.blocks()) {
        let mut t = Tracked::new(f.clone());
        if let Some(at) = fixed.iter().position(|old| old.finding.is_same(f)) {
            let old = fixed.remove(at);
            t.tries = old.tries + 1;
            t.upheld = old.upheld;
            t.was = Some(old.was.unwrap_or(old.finding.id));
        }
        open.push(t);
    }
    let first = |test: fn(&Tracked) -> bool| open.iter().find(|t| test(t)).map(|t| t.finding.id.clone());
    let why = first(|t| t.upheld >= 2)
        .map(Why::Disagreement)
        .or_else(|| first(|t| t.tries >= 2).map(Why::CameBack))
        .or_else(|| (range.round >= MAX_ROUNDS).then_some(Why::Rounds));
    (open, fixed, why)
}

/// Writes down what the round came to. Gives the failed rounds so far, or nothing after a pass.
fn settle(
    project: &Project,
    wanted: &Wanted,
    range: &Range,
    depth: Depth,
    decision: &Decision,
    known: &Known,
    answers: &Answers,
) -> Result<Option<Chain>, String> {
    State::change(&project.dir(), |state| {
        if let Some(old) = &range.chain {
            state.chains.retain(|c| c.head != old.head);
        }
        if decision.pass {
            state.clear(&wanted.commit, Kind::Pass, &range.base, Some(depth), "");
            state.house_rules = Some(house_rules(known));
            state.known = Some(known.clone());
            return None;
        }
        let mut used = range.chain.as_ref().map(|c| c.used.clone()).unwrap_or_default();
        used.extend(decision.fresh.iter().map(|f| f.id.clone()));
        let (findings, fixed, stopped) = count(range, decision, answers);
        let chain = Chain {
            base: range.base.clone(),
            branch: wanted.branch.clone(),
            head: wanted.commit.clone(),
            round: range.round,
            findings,
            fixed,
            stopped,
            used,
            release: range.release,
        };
        state.chains.push(chain.clone());
        // A pass from before does not outlive a failure of the same commit.
        state.cleared.retain(|c| c.commit != wanted.commit || c.kind == Kind::Start);
        Some(chain)
    })
}

/// What the working agent reads.
fn tell(decision: &Decision, range: &Range, chain: Option<&Chain>, commit: &str, saved: Option<String>) -> String {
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
    let Some(chain) = chain else { return note };
    let open = &chain.findings;
    let mut out = format!(
        "Assay found {} in {commit} that must be repaired before it can be pushed (round {} of {MAX_ROUNDS}).\n",
        if open.len() == 1 { "a problem".to_owned() } else { format!("{} problems", open.len()) },
        range.round
    );
    for t in open {
        out += &describe(&t.finding);
        if let Some(was) = &t.was {
            out += &format!("This is {was}, which was repaired and has come back.\n");
        }
        if let Some(r) = decision.rulings.iter().find(|r| r.id == t.finding.id) {
            out += &format!("Still open: {}\n", files::cut(&r.note, 600));
        }
    }
    if let Some(why) = &chain.stopped {
        out += &format!("\n{}", ask_the_user(why, commit));
    } else {
        out += "\n";
        // Said about what was tried since the round before, and not again in every later round.
        let before = |t: &Tracked| {
            let old = range.chain.iter().flat_map(|c| &c.findings).find(|o| o.finding.id == t.finding.id);
            old.map_or((0, 0), |o| (o.tries, o.upheld))
        };
        for t in open.iter().filter(|t| t.tries > before(t).0) {
            out += &format!(
                "Your repair of {} did not work. Do not patch it again: find out why, and consider another way.\n",
                t.was.as_ref().unwrap_or(&t.finding.id)
            );
        }
        for t in open.iter().filter(|t| t.upheld > before(t).1) {
            out += &format!(
                "The auditor did not agree with your dispute of {}. Read why, then repair it, or dispute it once more with better evidence. Do not bring this to the user yet: Assay says so when it is time.\n",
                t.finding.id
            );
        }
        out += "Repair this and commit; the new commit is checked by itself. If a repair would change what the user asked for, ask them first, in plain words: what somebody who uses the software would notice, without files, finding numbers or commits. If a finding is wrong, do not change the code for it: put a line `Dispute F1: <reason>` in the commit message (an empty commit will do), and the auditor rules on it.\n";
    }
    out + &note
}

/// The order after a stop. The user gets one question that needs no knowledge of the code.
pub fn ask_the_user(why: &Why, commit: &str) -> String {
    format!(
        "Assay stops here and checks nothing more of this work by itself ({}). Push stays closed.\n\
        Do not repair anything now. Ask the user one question in plain words, and wait for the answer. Say what somebody who uses the software would notice, the choices, and which one you recommend. They have not read the code: name no file, no function, no finding number and no commit.\n\
        The choices are at most these three; leave out what makes no sense here:\n\
        - Another round: you run `{}`. It counts from round 1 again, and what is open stays open.\n\
        - Let it through as it is. Only the user can do that: if they choose it, give them this line to type here themselves, with the `!` in front:\n  ! {}\n\
        - Leave the part out: you remove it, commit, and run `{1}`.\n",
        why.text(),
        crate::command("audit"),
        crate::command(&format!("allow {commit} --reason \"...\""))
    )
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
    prompt: PathBuf,
}

impl Room {
    fn make(id: &str, repo: &Repo, commit: &str, case: &str, full: &[(&str, String)]) -> Result<Self, String> {
        let dir = files::home().join("audits").join(id);
        let room = Self {
            work: dir.join("work"),
            temp: files::temp_folder(&dir).map_err(|e| format!("no folder for temporary files: {e}"))?,
            prompt: dir.join("auditor.md"),
            dir,
        };
        files::replace(&room.dir.join("case.md"), case).map_err(|e| e.to_string())?;
        for (name, text) in full {
            files::replace(&room.dir.join("full").join(name), text).map_err(|e| e.to_string())?;
        }
        files::replace(&room.prompt, &format!("{}{}", auditor::PROMPT, sandbox::NOTE)).map_err(|e| e.to_string())?;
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

    fn finding(id: &str, code: &str) -> Finding {
        serde_json::from_value(serde_json::json!({
            "id": id, "severity": "P1", "category": "correctness", "file": "a.py", "code": code,
            "summary": "it breaks", "seen": "ran it and got 5"
        }))
        .unwrap()
    }

    /// Plays rounds. Each has the rulings on open findings, new findings, and what the agent disputed.
    /// A round with a dispute changes no file, any other the file that the findings are about.
    type Round<'a> = (&'a [(&'a str, Ruled)], &'a [(&'a str, &'a str)], &'a [&'a str]);
    fn play(rounds: &[Round]) -> Vec<Chain> {
        play_in(rounds, "a.py")
    }
    fn play_in(rounds: &[Round], file: &str) -> Vec<Chain> {
        let mut out: Vec<Chain> = Vec::new();
        for (rulings, fresh, disputed) in rounds {
            let chain = out.last().cloned();
            let round = chain.as_ref().map_or(1, |c| c.round + 1);
            let range = Range { base: "b".into(), round, chain, release: false };
            let decision = Decision {
                pass: false,
                summary: String::new(),
                fresh: fresh.iter().map(|(id, code)| finding(id, code)).collect(),
                still_open: vec![],
                settled: vec![],
                rulings: rulings
                    .iter()
                    .map(|(id, state)| verdict::Ruling { id: (*id).into(), state: *state, note: String::new() })
                    .collect(),
                not_checked: String::new(),
                changes: vec![],
            };
            let answers = Answers {
                disputed: disputed.iter().map(|d| (*d).to_owned()).collect(),
                changed: if disputed.is_empty() { vec![file.to_owned()] } else { vec![] },
            };
            let (findings, fixed, stopped) = count(&range, &decision, &answers);
            let (base, head) = ("b".into(), round.to_string());
            out.push(Chain { base, branch: None, head, round, findings, fixed, stopped, used: vec![], release: false });
        }
        out
    }
    fn why(rounds: &[Round]) -> Option<Why> {
        play(rounds).pop().unwrap().stopped
    }
    const FIRST: Round = (&[], &[("F1", "x = 1")], &[]);
    const OPEN: Round = (&[("F1", Ruled::Open)], &[], &[]);
    const UPHELD: Round = (&[("F1", Ruled::Open)], &[], &["f1"]);

    #[test]
    fn a_repair_that_fails_twice_stops() {
        assert_eq!(why(&[FIRST, OPEN]), None);
        assert_eq!(why(&[FIRST, OPEN, OPEN]), Some(Why::CameBack("F1".into())));
        // The second repair works; something else is new.
        let other: Round = (&[("F1", Ruled::Fixed)], &[("F2", "y = 2")], &[]);
        assert_eq!(why(&[FIRST, OPEN, other]), None);
    }

    #[test]
    fn a_problem_that_comes_back_is_the_old_one() {
        let gone: Round = (&[("F1", Ruled::Fixed)], &[("F2", "y = 2")], &[]);
        let back: Round = (&[("F2", Ruled::Fixed)], &[("F3", "  x=1 ")], &[]);
        let chain = play(&[FIRST, gone, back]).pop().unwrap();
        let t = &chain.findings[0];
        assert_eq!((t.tries, t.was.as_deref(), chain.stopped), (1, Some("F1"), None));
        assert_eq!(why(&[FIRST, gone, back, (&[("F3", Ruled::Open)], &[], &[])]), Some(Why::CameBack("F3".into())));
        // One repair had failed already before it was gone.
        assert_eq!(why(&[FIRST, OPEN, gone, back]), Some(Why::CameBack("F3".into())));
        // Another line, or a finding about no line at all, is another problem.
        for code in ["x = 2", ""] {
            let new = [("F3", code)];
            assert_eq!(play(&[FIRST, gone, (&[("F2", Ruled::Fixed)], &new, &[])])[2].findings[0].tries, 0);
        }
        // Withdrawn means that it was wrong, not that it was repaired.
        let withdrawn: Round = (&[("F1", Ruled::Withdrawn)], &[("F2", "x = 1")], &[]);
        assert_eq!(play(&[FIRST, withdrawn])[1].findings[0].tries, 0);
    }

    #[test]
    fn a_dispute_upheld_twice_stops() {
        assert_eq!(why(&[FIRST, UPHELD]), None);
        assert_eq!(why(&[FIRST, UPHELD, UPHELD]), Some(Why::Disagreement("F1".into())));
        assert_eq!(why(&[FIRST, UPHELD, OPEN]), None, "one of each is neither");
        assert_eq!(why(&[FIRST, UPHELD, (&[("F1", Ruled::Withdrawn)], &[("F2", "y = 2")], &[])]), None);
        // Both at once: the disagreement comes first.
        assert_eq!(why(&[FIRST, OPEN, UPHELD, UPHELD]), Some(Why::Disagreement("F1".into())));
    }

    #[test]
    fn new_problems_go_on_until_round_five() {
        let next: [(String, String); 5] = std::array::from_fn(|n| (format!("F{}", n + 1), format!("x = {n}")));
        let mut rounds = Vec::new();
        let rulings: Vec<_> = next.iter().map(|(id, _)| [(id.as_str(), Ruled::Fixed)]).collect();
        let fresh: Vec<_> = next.iter().map(|(id, code)| [(id.as_str(), code.as_str())]).collect();
        for n in 0..5 {
            rounds.push((if n == 0 { &[][..] } else { &rulings[n - 1][..] }, &fresh[n][..], &[][..]));
        }
        let stops: Vec<_> = play(&rounds).into_iter().map(|c| c.stopped).collect();
        assert_eq!(stops, [None, None, None, None, Some(Why::Rounds)]);
    }

    #[test]
    fn what_nobody_repaired_did_not_fail() {
        // F1 is disputed in an empty commit; F2 is still waiting for its turn.
        let two: Round = (&[], &[("F1", "x = 1"), ("F2", "y = 2")], &[]);
        let chain = play(&[two, (&[("F1", Ruled::Open), ("F2", Ruled::Open)], &[], &["F1"])]).pop().unwrap();
        assert_eq!(chain.findings.iter().map(|t| (t.tries, t.upheld)).collect::<Vec<_>>(), [(0, 1), (0, 0)]);
    }

    #[test]
    fn other_work_is_no_repair() {
        assert_eq!(play_in(&[FIRST, OPEN, OPEN, OPEN], "notes.py").pop().unwrap().stopped, None);
        // What is about no file can be repaired anywhere.
        let answers = Answers { disputed: vec![], changed: vec!["notes.py".into()] };
        assert!(answers.tried(&Finding { file: String::new(), ..finding("F1", "") }));
        assert!(!Answers::default().tried(&Finding { file: String::new(), ..finding("F1", "") }));
    }

    #[test]
    fn after_a_stop_it_counts_from_zero_and_an_old_file_can_be_read() {
        let chain = start_again(play(&[FIRST, OPEN, OPEN]).pop().unwrap());
        assert_eq!((chain.round, chain.stopped, chain.findings[0].tries), (0, None, 0));
        assert_eq!(chain.findings[0].finding.id, "F1");
        let old =
            serde_json::json!({"base": "b", "branch": null, "head": "h", "round": 3, "findings": [finding("F1", "x")]});
        let old: Chain = serde_json::from_value(old).unwrap();
        assert_eq!((old.stopped, old.findings[0].tries, old.findings[0].upheld), (None, 0, 0));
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
