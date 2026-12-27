//! Who audits, and when. A hook or a command asks; a process of its own does the work, so that it
//! ends its audit even when the session that asked is closed.

use crate::audit;
use crate::config::Config;
use crate::files::{self, Lock, now_ms};
use crate::mask::Masker;
use crate::project::{Project, Repo, dir_of, plain};
use crate::state::{End, Outcome, State, Wanted, Why};
use std::path::Path;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_millis(400);
/// So many looks, half a minute, before a runner that does not appear is started again.
const SLOW_START: u32 = 75;

fn runner_lock(name: &str) -> std::path::PathBuf {
    dir_of(name).join("runner.lock")
}

pub fn is_running(name: &str) -> bool {
    runner_lock(name).exists() && Lock::attempt(&runner_lock(name)).is_none()
}

/// What to do about the current commit of a working copy.
pub enum Look {
    /// Nothing new, or nothing that needs an audit.
    Nothing,
    Queued(String),
}

/// Notices a commit that was not there before and asks for its audit.
pub fn look(project: &Project, chat: &str) -> Result<Look, String> {
    let repo = &project.repo;
    let Some(head) = repo.head() else { return Ok(Look::Nothing) };
    let folder = plain(&repo.top);
    let dir = project.dir();
    if State::read(&dir)?.seen.get(&folder) == Some(&head) || repo.is_rebasing() {
        return Ok(Look::Nothing);
    }
    // Two hooks may see the same commit; the first to write it down takes it.
    let mine = State::change(&dir, |s| s.seen.insert(folder, head.clone()).as_ref() != Some(&head))?;
    if !mine {
        return Ok(Look::Nothing);
    }
    let state = State::read(&dir)?;
    let unchecked = state.unchecked(repo, &head)?;
    if unchecked.is_empty() || state.outcome(&head).is_some_and(|o| o.end != End::Broken) {
        return Ok(Look::Nothing);
    }
    if is_stopped(&state, repo, &head, repo.branch().as_deref()).is_some() {
        return Ok(Look::Nothing);
    }
    queue(project, &head, |w| w.chat = chat.to_owned())?;
    Ok(Look::Queued(head))
}

/// Whether the rounds of this work ended with a question to the user, and why.
pub fn is_stopped<'a>(state: &'a State, repo: &Repo, head: &str, branch: Option<&str>) -> Option<&'a Why> {
    let base = state.unchecked(repo, head).ok().and_then(|u| crate::state::base_of(repo, &u)).unwrap_or_default();
    state.chain(repo, head, &base, branch).and_then(|at| state.chains[at].stopped.as_ref())
}

pub fn queue(project: &Project, commit: &str, adjust: impl FnOnce(&mut Wanted)) -> Result<(), String> {
    let status = project.repo.git(&["-c", "core.quotepath=off", "status", "--porcelain"]).unwrap_or_default();
    let mut wanted = Wanted {
        commit: commit.into(),
        branch: project.repo.branch(),
        folder: project.repo.top.to_string_lossy().into_owned(),
        at: now_ms(),
        deep: false,
        release: false,
        by_hand: false,
        chat: String::new(),
        uncommitted: status.lines().take(60).map(str::to_owned).collect(),
    };
    adjust(&mut wanted);
    State::change(&project.dir(), |s| {
        s.outcomes.retain(|o| o.commit != commit);
        s.wanted.retain(|w| w.commit != commit);
        s.wanted.push(wanted);
    })?;
    if !is_running(&project.name) {
        start(&project.name)?;
    }
    Ok(())
}

/// Starts the runner so that it outlives this process and everything above it. When a session is
/// closed, the hook is ended with all its children. So a process in between starts the runner and
/// leaves: the runner is then nobody's child. Outside Windows it also gets a session of its own, which
/// no signal to the hook's group or terminal reaches.
fn start(name: &str) -> Result<(), String> {
    let status = spawn(&["start-runner", name]).and_then(|mut c| c.wait()).map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("the audit could not be started".into()) }
}

/// What the process in between does.
pub fn start_and_leave(name: &str) -> Result<(), String> {
    spawn(&["runner", name]).map(drop).map_err(|e| format!("the audit could not be started: {e}"))
}

fn spawn(words: &[&str]) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    let program = std::env::current_exe()?;
    let with = |flags: u32| {
        let mut command = Command::new(&program);
        command.args(words).current_dir(files::home());
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, flags);
        #[cfg(unix)]
        {
            let _ = flags;
            // SAFETY: between fork and exec only this one call, which is allowed there.
            unsafe {
                std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                    libc::setsid();
                    Ok(())
                });
            }
        }
        command.spawn()
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
        };
        keep_own_handles();
        let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
        // Not every job lets its members leave.
        with(flags | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| with(flags))
    }
    #[cfg(not(windows))]
    with(0)
}

/// Without this the runner inherits the pipes of the hook, and Claude Code waits for them to close.
#[cfg(windows)]
pub fn keep_own_handles() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: changes a flag of this process's own handles; an invalid one is refused.
        unsafe {
            SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0);
        }
    }
}

/// The runner: audits what is wanted for one project until nothing is left.
pub fn run(name: &str) -> Result<(), String> {
    let dir = dir_of(name);
    let mut rules = Rules::Loading(std::thread::spawn(Masker::load));
    loop {
        // Somebody who only looks whether a runner lives holds the lock for a blink.
        let mut mine = None;
        for _ in 0..10 {
            mine = Lock::attempt(&runner_lock(name));
            if mine.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if mine.is_none() {
            return Ok(());
        }
        while !State::read(&dir)?.wanted.is_empty() {
            one(name, &dir, &mut rules)?;
        }
        drop(mine);
        // A commit may have come between the last look and the end of the lock.
        if State::read(&dir)?.wanted.is_empty() {
            clean_up();
            return Ok(());
        }
    }
}

/// The rules that hide credentials take seconds to load: that happens while it is quiet after a
/// commit anyway.
enum Rules {
    Loading(std::thread::JoinHandle<Result<Masker, String>>),
    Ready(Option<Masker>),
}

impl Rules {
    fn get(&mut self) -> Option<&Masker> {
        if let Self::Loading(_) = self
            && let Self::Loading(thread) = std::mem::replace(self, Self::Ready(None))
        {
            let loaded = thread.join().unwrap_or_else(|_| Err("the rules could not be loaded".into()));
            *self = Self::Ready(loaded.inspect_err(|e| files::note_error("runner", e)).ok());
        }
        match self {
            Self::Ready(masker) => masker.as_ref(),
            Self::Loading(_) => None,
        }
    }
}

fn one(name: &str, dir: &Path, rules: &mut Rules) -> Result<(), String> {
    let config = Config::load();
    let quiet_ms = config.settle_seconds * 1000;
    loop {
        let state = State::read(dir)?;
        let Some(last) = state.wanted.iter().map(|w| w.at).max() else { return Ok(()) };
        if state.wanted.iter().any(|w| w.by_hand) || now_ms() >= last + quiet_ms {
            break;
        }
        std::thread::sleep(LOOK_AGAIN);
    }
    // Memory is tight: one auditor on this machine, whatever the project.
    let _turn = Lock::wait(&files::home().join("audit.lock"))?;
    // Taken only now, with everything that came while waiting.
    let group = State::change(dir, |s| {
        let Some(newest) = s.wanted.iter().max_by_key(|w| w.at).cloned() else { return Vec::new() };
        let (mut group, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut s.wanted)
            .into_iter()
            .partition(|w| w.folder == newest.folder && w.branch == newest.branch);
        s.wanted = rest;
        group.sort_by_key(|w| w.at);
        s.running = Some((newest.commit, now_ms()));
        group
    })?;
    let Some(newest) = group.last() else { return Ok(()) };
    let commit = newest.commit.clone();
    let broken = |why: String| Outcome {
        commit: commit.clone(),
        with: group[..group.len() - 1].iter().map(|w| w.commit.clone()).collect(),
        end: End::Broken,
        text: format!(
            "No audit took place for {}: {why}. Push is open, but nobody has checked this commit.",
            crate::project::short(&commit)
        ),
        at: now_ms(),
        release: false,
        delivered: false,
    };
    let project = Repo::find(Path::new(&newest.folder)).map(|repo| Project { name: name.to_owned(), repo });
    let outcome = match (&project, rules.get()) {
        // Asked for before the round that ended in a question: the answer comes first.
        (Some(project), _) if stop_text(dir, project, &group).is_some() => Outcome {
            end: End::Fail,
            text: stop_text(dir, project, &group).unwrap_or_default(),
            ..broken(String::new())
        },
        (Some(project), Some(masker)) => {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| audit::perform(project, &group, masker, &config)))
                .unwrap_or_else(|_| broken(crate::runnable("Assay itself failed; `assay doctor` shows more")))
        }
        (None, _) => broken(format!("the folder {} is gone", newest.folder)),
        (_, None) => broken("the rules that hide credentials could not be loaded".into()),
    };
    State::change(dir, |s| {
        s.running = None;
        s.outcomes.retain(|o| o.commit != outcome.commit);
        s.outcomes.push(outcome);
    })
}

fn stop_text(dir: &Path, project: &Project, group: &[Wanted]) -> Option<String> {
    let newest = group.last().filter(|_| !group.iter().any(|w| w.by_hand))?;
    let state = State::read(dir).ok()?;
    let why = is_stopped(&state, &project.repo, &newest.commit, newest.branch.as_deref())?;
    let name = crate::project::short(&newest.commit);
    Some(format!("{name} was not checked. {}", audit::ask_the_user(why, name)))
}

/// Old audits go after 30 days.
fn clean_up() {
    let Ok(entries) = std::fs::read_dir(files::home().join("audits")) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.is_some_and(|age| age.as_millis() as u64 > 30 * files::DAY_MS) {
            files::remove_folder(&entry.path());
        }
    }
}

/// How the wait for a commit ended.
pub enum Waited {
    /// Its own result.
    Done(Outcome),
    /// A later commit was audited together with it; whoever made that one hears the result.
    Joined(Outcome),
    TooLong,
}

pub fn wait(project: &Project, commit: &str, longest: Duration) -> Result<Waited, String> {
    let dir = project.dir();
    let start_time = std::time::Instant::now();
    let (mut idle, mut restarts) = (0, 0);
    while start_time.elapsed() < longest {
        let state = State::read(&dir)?;
        if let Some(done) = state.outcome(commit) {
            return Ok(Waited::Done(done.clone()));
        }
        if let Some(joined) = state.outcomes.iter().rev().find(|o| o.with.iter().any(|c| c == commit)) {
            return Ok(Waited::Joined(joined.clone()));
        }
        // Read first, looked at second: a runner that has just ended has written its result.
        idle = if is_running(&project.name) { 0 } else { idle + 1 };
        // Still waiting for its turn: the runner may only be slow to start. With a swarm at work it once
        // took 15 seconds, and "no audit took place" was said of audits that came a moment later.
        let is_waiting = state.wanted.iter().any(|w| w.commit == commit);
        if idle >= if is_waiting { SLOW_START } else { 5 } {
            idle = 0;
            restarts += 1;
            if restarts > 2 || !is_waiting {
                let text = format!(
                    "No audit took place for {}: the audit stopped halfway. Push is open, but nobody has checked this commit.",
                    crate::project::short(commit)
                );
                let lost = Outcome {
                    commit: commit.into(),
                    with: vec![],
                    end: End::Broken,
                    text,
                    at: now_ms(),
                    release: false,
                    delivered: false,
                };
                let lost = State::change(&dir, |s| {
                    if let Some(done) = s.outcome(commit) {
                        return done.clone(); // it came at the last moment
                    }
                    s.running = None;
                    s.wanted.retain(|w| w.commit != commit);
                    s.outcomes.push(lost.clone());
                    lost
                })?;
                return Ok(Waited::Done(lost));
            }
            start(&project.name)?;
        }
        std::thread::sleep(LOOK_AGAIN);
    }
    Ok(Waited::TooLong)
}

/// Forgets the pushes that `commit` settles: those of the commits it holds, and those of commits that
/// are on no branch any more, because a repair replaced them. True when there was one.
pub fn no_longer_awaited(project: &Project, commit: &str) -> Result<bool, String> {
    let repo = &project.repo;
    let is_settled = |c: &String| {
        repo.is_ancestor(c, commit) || repo.git(&["branch", "--all", "--contains", c]).map_or(true, |b| b.is_empty())
    };
    // Nearly always empty, and then nothing is written.
    let settled: Vec<String> = State::read(&project.dir())?.push_waits.into_iter().filter(is_settled).collect();
    if settled.is_empty() {
        return Ok(false);
    }
    State::change(&project.dir(), |s| s.push_waits.retain(|c| !settled.contains(c)))?;
    Ok(true)
}

/// Whether the work went on after this commit, so that a later audit has told, or will tell, how it ended.
/// Standing on another branch that needs no audit is not that.
pub fn is_overtaken(project: &Project, outcome: &Outcome) -> bool {
    let repo = &project.repo;
    let Some(head) = repo.head().filter(|h| *h != outcome.commit) else { return false };
    let Ok(state) = State::read(&project.dir()) else { return false };
    match state.outcome(&head) {
        Some(later) => later.at > outcome.at,
        None => state.unchecked(repo, &head).is_ok_and(|u| !u.is_empty()),
    }
}

/// Takes the result for telling it: true for the first who asks.
pub fn claim(dir: &Path, commit: &str) -> Result<bool, String> {
    State::change(dir, |s| {
        // The hook has waited so long for the state that nobody listens any more: leave it to the next.
        if crate::memb::is_too_late() {
            return false;
        }
        s.outcomes
            .iter_mut()
            .rev()
            .find(|o| o.commit == commit)
            .is_some_and(|o| !std::mem::replace(&mut o.delivered, true))
    })
}
