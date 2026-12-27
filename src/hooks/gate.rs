//! Before a shell command: a push or a release waits until its commit has passed.

use super::{Answer, Event};
use crate::audit;
use crate::files::note_error;
use crate::memb::{self, Memb};
use crate::project::{Project, Repo, short};
use crate::runner;
use crate::shell::{self, Act, Step};
use crate::state::{End, State};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn deny(why: String) -> Answer {
    Answer::json(
        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why}}),
    )
}

/// The push goes on, and everybody is told that nobody checked it.
pub fn open_because(why: &str) -> Answer {
    let why = crate::runnable(why.trim_end_matches('.'));
    let text = format!("Assay did not check this push: {why}. No audit took place.");
    Answer::json(
        json!({"systemMessage": text, "hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": text}}),
    )
}

enum Say {
    Go,
    /// Goes on, with a word about why nobody looked.
    Unchecked(String),
    /// Somebody looked, or is looking now.
    Stop(String),
    /// Nobody looked yet, and that is only fair to say where somebody could.
    NotYet(String),
}

/// An error means that nobody could check, and lets the push go on with that word.
pub fn before(event: &Event) -> Result<Answer, String> {
    let command = event.input("command");
    // Nearly every command ends here.
    if !["push", "release", "merge", "allow", "git"].iter().any(|w| command.contains(w)) {
        return Ok(Answer::default());
    }
    let mut commits_first = false;
    let mut unchecked = None;
    let steps = shell::steps(command, event.text("tool_name") == "PowerShell");
    for step in without_aliases(steps, &event.folder())? {
        if step.act == Act::Allow {
            return Ok(deny("Only the user can let a commit through without a pass. Give them the command to type here themselves with `! ` in front, and say what is still open.".into()));
        }
        if step.act == Act::Commit {
            commits_first = true;
            continue;
        }
        let folder = in_folder(&event.folder(), step.dir.as_deref());
        // It may be any folder. This one's project speaks up, so that it does not look like a pass.
        if shell::is_unknown(&folder) {
            if Project::of(&event.folder())?.is_some() {
                let name = step.dir.unwrap_or_default();
                unchecked = Some(format!("only the shell knows which folder `{}` is", name.display()));
            }
            continue;
        }
        let Some(project) = Project::of(&folder)? else { continue };
        if commits_first {
            return Ok(deny("Assay checks a commit before it is pushed, and this command makes one and pushes it at once. Commit first; the push opens when the commit has passed.".into()));
        }
        let state = State::read(&project.dir())?;
        let (commits, unknown) = targets(&project.repo, &step.act);
        for (commit, release) in commits {
            let (why, is_judged) = match judge(&project, &state, &commit, release)? {
                Say::Go => {
                    // What is written down here only decides who is woken later, never about the push.
                    if let Err(e) = runner::no_longer_awaited(&project, &commit) {
                        note_error("gate", &e);
                    }
                    continue;
                }
                Say::Unchecked(why) => {
                    unchecked = Some(why);
                    continue;
                }
                Say::Stop(why) => (why, true),
                Say::NotYet(why) => (why, false),
            };
            // Before saying no: is there anything to wait for at all?
            if let Err(broken) =
                Memb::start_within(Duration::from_millis(2500)).and_then(|mut m| m.pocket(&project.pocket()).map(drop))
            {
                // A memb that is only slow takes nothing away from a result that is there.
                if broken != memb::SILENT || !is_judged {
                    return Err(broken);
                }
                note_error("gate", &broken);
            }
            let noted = State::change(&project.dir(), |s| {
                if !s.push_waits.contains(&commit) {
                    s.push_waits.push(commit.clone());
                }
            });
            if let Err(e) = noted {
                note_error("gate", &e);
            }
            return Ok(deny(why));
        }
        if let Some(name) = unknown
            && has_unchecked_branch(&project.repo, &state)?
        {
            unchecked =
                Some(format!("only the shell knows which branch `{name}` is, and not every branch here has passed"));
        }
    }
    unchecked.map_or_else(|| Ok(Answer::default()), Err)
}

fn in_folder(here: &Path, dir: Option<&Path>) -> PathBuf {
    dir.map_or_else(|| here.to_path_buf(), |d| here.join(d))
}

/// The steps with every alias of git replaced by what it stands for in that repository. An alias may name
/// another one; more than a few in a row is a circle.
fn without_aliases(mut steps: Vec<Step>, here: &Path) -> Result<Vec<Step>, String> {
    for _ in 0..4 {
        if !steps.iter().any(|s| matches!(s.act, Act::Alias(..))) {
            break;
        }
        let mut read = Vec::new();
        for step in steps {
            let Act::Alias(name, rest) = &step.act else {
                read.push(step);
                continue;
            };
            let folder = in_folder(here, step.dir.as_deref());
            let project = if shell::is_unknown(&folder) { None } else { Project::of(&folder)? };
            // No such alias: git refuses it, or starts a program that is not looked into.
            let value = project.and_then(|p| p.repo.git(&["config", "--get", &format!("alias.{name}")]).ok());
            if let Some(value) = value {
                read.extend(shell::alias(&value, rest, step.dir.clone()));
            }
        }
        steps = read;
    }
    steps.retain(|s| !matches!(s.act, Act::Alias(..)));
    Ok(steps)
}

fn has_unchecked_branch(repo: &Repo, state: &State) -> Result<bool, String> {
    let all = repo.git(&["for-each-ref", "--format=%(objectname)", "refs/heads"])?;
    for commit in all.lines() {
        if !state.unchecked(repo, commit)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The commits that would leave this machine, and whether that is a release. Then the name of a branch that
/// only the shell knows: the current commit stands for it, because nearly always it is that one.
fn targets(repo: &Repo, act: &Act) -> (Vec<(String, bool)>, Option<String>) {
    let mut unknown = None;
    let commits = commits(repo, act, &mut unknown);
    (commits, unknown)
}

fn commits(repo: &Repo, act: &Act, unknown: &mut Option<String>) -> Vec<(String, bool)> {
    let head = || repo.head().map(|h| (h, false)).into_iter().collect::<Vec<_>>();
    let tagged = |mut list: Vec<(String, bool)>| {
        for (commit, release) in &mut list {
            *release = repo.git(&["tag", "--points-at", commit]).is_ok_and(|t| !t.is_empty());
        }
        list
    };
    match act {
        Act::Merge => head(),
        Act::Release(words) => {
            let tag = words.iter().find(|w| !w.starts_with('-'));
            let commit = tag.and_then(|t| repo.commit(&format!("refs/tags/{t}")).ok()).or_else(|| repo.head());
            commit.map(|c| (c, true)).into_iter().collect()
        }
        Act::Push(words) => {
            let has = |flags: &[&str]| words.iter().any(|w| flags.contains(&w.as_str()));
            // Neither sends a commit anywhere.
            if has(&["--dry-run", "-n", "--delete", "-d", "--help", "-h"]) {
                return Vec::new();
            }
            if has(&["--all", "--branches", "--mirror"]) {
                let all = repo.git(&["for-each-ref", "--format=%(objectname)", "refs/heads"]).unwrap_or_default();
                return all.lines().map(|c| (c.to_owned(), false)).collect();
            }
            // Options with a value of their own, and redirections, are no names.
            let mut names = Vec::new();
            let mut skip = false;
            for word in words {
                if std::mem::take(&mut skip) || word.contains(['>', '<']) {
                    continue;
                }
                skip = ["-o", "--push-option", "--repo", "--receive-pack", "--exec"].contains(&word.as_str());
                if !word.starts_with('-') {
                    names.push(word.as_str());
                }
            }
            let mut out = Vec::new();
            let mut names = names.into_iter().skip(1).peekable();
            if names.peek().is_none() {
                out = head();
            }
            while let Some(name) = names.next() {
                if name == "tag" {
                    if let Some(tag) = names.next().and_then(|t| repo.commit(&format!("refs/tags/{t}")).ok()) {
                        out.push((tag, true));
                    }
                    continue;
                }
                let source = name.trim_start_matches('+').split(':').next().unwrap_or_default();
                if source.is_empty() {
                    continue; // `:branch` deletes
                }
                let is_tag = source.starts_with("refs/tags/")
                    || repo.commit(&format!("refs/tags/{source}")).is_ok()
                        && repo.commit(&format!("refs/heads/{source}")).is_err();
                if let Ok(commit) = repo.commit(source) {
                    out.push((commit, is_tag));
                } else if shell::is_current_branch(source) {
                    out.extend(head());
                } else if source.contains(['$', '`', '{', '%']) {
                    out.extend(head());
                    *unknown = Some(source.to_owned());
                }
                // Any other name git does not know is git's to refuse.
            }
            if has(&["--tags", "--follow-tags"]) {
                out.extend(head());
                out = tagged(out);
            }
            out
        }
        Act::Commit | Act::Allow | Act::Alias(..) => Vec::new(),
    }
}

fn judge(project: &Project, state: &State, commit: &str, release: bool) -> Result<Say, String> {
    let repo = &project.repo;
    let name = short(commit);
    let is_published = repo.git(&["rev-list", "-1", commit, "--not", "--remotes"]).is_ok_and(|t| t.is_empty());
    let is_clear = state.unchecked(repo, commit)?.is_empty();
    let last =
        state.outcome(commit).or_else(|| state.outcomes.iter().rev().find(|o| o.with.iter().any(|c| c == commit)));
    let on_its_way = runner::is_running(&project.name)
        && (state.wanted.iter().any(|w| w.commit == commit)
            || state.running.as_ref().is_some_and(|(c, _)| c == commit));
    if is_clear && (!release || audit::is_release_checked(state, repo, commit)) {
        return Ok(Say::Go);
    }
    if on_its_way {
        return Ok(Say::Stop(format!(
            "Assay is still auditing {name}. The result will come to you by itself; do other work and do not retry until then. If there is nothing else to do, end your turn: you will be woken."
        )));
    }
    if let Some(last) = last {
        match last.end {
            // Nobody could look at it, and that is not the fault of the work.
            End::Broken => return Ok(Say::Unchecked(last.text.clone())),
            End::NoResult => return Ok(Say::Stop(last.text.clone())),
            End::Fail if !is_clear => return Ok(Say::Stop(last.text.clone())),
            _ => {}
        }
    }
    if !is_clear && let Some(why) = runner::is_stopped(state, repo, commit, repo.branch().as_deref()) {
        return Ok(Say::Stop(format!(
            "{} What is open: `{}`.",
            audit::ask_the_user(why, name),
            crate::command("findings")
        )));
    }
    if release && (is_clear || is_published) {
        return Ok(Say::NotYet(format!(
            "A release needs one audit of everything since the release before, and {name} has not had it. Run `{}` in the background; it takes a few minutes and prints the result. Then try again.",
            crate::command(&format!("audit --release {name}"))
        )));
    }
    Ok(Say::NotYet(format!(
        "Assay has not checked {name} yet. Run `{}` in the background; it takes a few minutes and prints the result. Then try again.",
        crate::command(&format!("audit {name}"))
    )))
}
