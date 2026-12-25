//! The commands a person or an agent types.

use crate::audit::describe;
use crate::config::Config;
use crate::files::{self, now_ms, when};
use crate::identity::{Card, Known, Layer};
use crate::memb::{self, Memb, Node};
use crate::project::{self, Project, Repo, plain, short};
use crate::runner::{self, Waited};
use crate::state::{EMPTY_TREE, End, Kind, MAX_ROUNDS, State};
use crate::{auditor, loaded, mask, record, sandbox, stats};
use serde_json::json;
use std::time::Duration;

pub fn run(words: &[&str]) -> Result<i32, String> {
    match words {
        [] | ["help" | "--help" | "-h", ..] => {
            println!("{}", crate::HELP);
            Ok(0)
        }
        ["--version" | "-V" | "version"] => {
            println!("assay {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        ["init", rest @ ..] => init(rest),
        ["status"] => status(),
        ["audit", rest @ ..] => audit(rest),
        ["findings"] => findings(false),
        ["findings", "--all"] => findings(true),
        ["allow", rest @ ..] => allow(rest),
        ["identity"] | ["identity", "show"] => identity_show(),
        ["identity", "check"] => identity_check(),
        ["identity", "set", layer, file] => identity_set(layer, file),
        ["runcard"] | ["runcard", "show"] => runcard_show(),
        ["runcard", "set", file] => runcard_set(file),
        ["runcard", "approve"] => runcard_approve(),
        ["stats"] => stats::show(&here()?, false).map(|()| 0),
        ["stats", "--json"] => stats::show(&here()?, true).map(|()| 0),
        ["loaded", rest @ ..] => loaded(rest),
        ["doctor"] => doctor(),
        ["off"] => off(),
        _ => Err(format!("assay does not know `{}`. `assay help` lists the commands.", words.join(" "))),
    }
}

fn folder() -> Result<std::path::PathBuf, String> {
    std::env::current_dir().map_err(|e| e.to_string())
}

fn repo() -> Result<Repo, String> {
    let folder = folder()?;
    Repo::find(&folder).ok_or_else(|| format!("{} is not inside a git repository", folder.display()))
}

fn here() -> Result<Project, String> {
    repo()?;
    Project::of_or_moved(&folder()?)?
        .ok_or_else(|| format!("Assay is not switched on for this repository. `{}` does that.", crate::command("init")))
}

fn init(words: &[&str]) -> Result<i32, String> {
    let name = match words {
        [] => None,
        ["--name", name] => Some(*name),
        _ => return Err("use `assay init` or `assay init --name <name>`".into()),
    };
    // Before anything is written: no memb, no Assay.
    let mut memb = Memb::start()?;
    let repo = repo()?;
    if let Some(known) = Project::of(&repo.top)? {
        memb.prepare(&known.pocket(), &format!("Assay: {}", known.name))?;
        println!("Assay is already on for {}.", known.name);
        return Ok(0);
    }
    let project = Project::switch_on(repo, name)?;
    let made = memb.prepare(&project.pocket(), &format!("Assay: {}", project.name)).inspect_err(|_| {
        // Half switched on is worse than off.
        let _ = project.switch_off();
    })?;
    let known = Known::from_nodes(&memb.nodes(&project.pocket())?);
    known.cache(&project);
    let head = project.repo.head();
    State::change(&project.dir(), |s| {
        if let Some(head) = &head {
            s.seen.insert(plain(&project.repo.top), head.clone());
            if !s.cleared.iter().any(|c| c.commit == *head) {
                s.clear(head, Kind::Start, "", None, "Assay was switched on here");
            }
        }
    })?;
    println!("Assay is on for {}.", project.name);
    for thing in made {
        println!("  made in memb: {thing}");
    }
    match head {
        Some(head) => println!("Everything up to {} counts as it is; each commit after it is checked.", short(&head)),
        None => println!("There is no commit yet; the first one will be checked."),
    }
    if known.card.is_none() {
        println!("Next: a run card, so that the auditor knows how to start this project and what never to touch.");
    }
    if known.layers.is_empty() {
        println!("Next: an identity, so that it can be held against what the project wants to be.");
    }
    Ok(0)
}

fn off() -> Result<i32, String> {
    let project = here()?;
    project.switch_off()?;
    println!(
        "Assay is off for {}. Its pocket in memb stays; `{}` switches it on again.",
        project.name,
        crate::command("init")
    );
    Ok(0)
}

fn status() -> Result<i32, String> {
    let project = here()?;
    let state = State::read(&project.dir())?;
    let repo = &project.repo;
    println!("{} · pocket {} in memb", project.name, project.pocket());
    match Memb::start().and_then(|mut m| m.pocket(&project.pocket())) {
        Ok(memb::Pocket::Open) => {}
        Ok(memb::Pocket::ReadOnly(why)) => println!("Results wait to be saved: {why}"),
        Err(why) => println!("No audits take place now, and push is open: {why}"),
    }
    let Some(head) = repo.head() else {
        println!("There is no commit yet.");
        return Ok(0);
    };
    let name = format!("{} {}", short(&head), repo.subject(&head));
    let unchecked = state.unchecked(repo, &head)?;
    let is_open = unchecked.is_empty();
    println!("Current commit: {name}");
    let auditing = state.running.as_ref().filter(|_| runner::is_running(&project.name));
    if let Some((commit, since)) = auditing {
        println!("Auditing {} for {} s.", short(commit), now_ms().saturating_sub(*since) / 1000);
    }
    if !state.wanted.is_empty() {
        println!(
            "Waiting for an audit: {}",
            state.wanted.iter().map(|w| short(&w.commit)).collect::<Vec<_>>().join(", ")
        );
    }
    if is_open {
        let how = state.cleared.iter().find(|c| c.commit == head).map_or_else(
            || state.how_open(repo, &head),
            |c| match c.kind {
                Kind::Start => "Assay started from here",
                Kind::Pass => "passed",
                Kind::Allowed => "let through by you",
            },
        );
        println!("Push is open: {how}.");
    } else {
        let many = if unchecked.len() == 1 {
            "one commit has".to_owned()
        } else {
            format!("{} commits have", unchecked.len())
        };
        let last = state.outcome(&head);
        match last.map(|o| o.end) {
            Some(End::Broken) => println!("Push is open, but nobody has checked it: {}", last.map_or("", |o| &o.text)),
            Some(End::Fail | End::NoResult) => println!("Push is closed.\n\n{}", last.map_or("", |o| &o.text)),
            _ => println!("Push is closed: {many} not passed yet."),
        }
        if last.is_none()
            && let Some(why) = runner::is_stopped(&state, repo, &head, repo.branch().as_deref())
        {
            println!(
                "Assay stopped and waits for your decision ({}): `{}` for another round, or `{}`.",
                why.text(),
                crate::command("audit"),
                crate::command(&format!("allow {} --reason \"<why>\"", short(&head)))
            );
        }
    }
    let waiting = record::waiting().len();
    if waiting > 0 {
        println!("{waiting} result(s) wait in the outbox until memb can take them.");
    }
    Ok(0)
}

fn audit(words: &[&str]) -> Result<i32, String> {
    let (mut deep, mut release, mut commit) = (false, false, None);
    for word in words {
        match *word {
            "--deep" => deep = true,
            "--release" => release = true,
            w if w.starts_with('-') => return Err(format!("assay audit does not know {w}")),
            w if commit.is_none() => commit = Some(w),
            _ => return Err("one commit at a time".into()),
        }
    }
    let project = here()?;
    let commit = project.repo.commit(commit.unwrap_or("HEAD"))?;
    // Say at once what would otherwise come out after a wait.
    Memb::start()?.pocket(&project.pocket())?;
    let state = State::read(&project.dir())?;
    let is_busy = runner::is_running(&project.name) && state.running.as_ref().is_some_and(|(c, _)| *c == commit);
    if is_busy && !deep && !release {
        eprintln!("{} is being audited already; waiting for the result.", short(&commit));
    } else {
        eprintln!("Auditing {}. This takes a few minutes.", short(&commit));
        runner::queue(&project, &commit, |w| {
            w.by_hand = true;
            w.deep = deep;
            w.release = release;
            w.chat = std::env::var("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
        })?;
    }
    let outcome = match runner::wait(&project, &commit, Duration::from_secs(4 * 3600))? {
        Waited::Done(outcome) | Waited::Joined(outcome) => outcome,
        Waited::TooLong => return Err("the audit has not ended after four hours; `assay status` shows more".into()),
    };
    runner::claim(&project.dir(), &outcome.commit)?;
    if matches!(outcome.end, End::Pass | End::Broken) {
        // Whoever waited to push reads it here, and need not be woken for a later commit.
        runner::no_longer_awaited(&project, &outcome.commit)?;
    }
    println!("{}", outcome.text);
    Ok(match outcome.end {
        End::Pass => 0,
        End::Fail => 1,
        End::NoResult | End::Broken => 3,
    })
}

fn findings(all: bool) -> Result<i32, String> {
    let project = here()?;
    let state = State::read(&project.dir())?;
    let head = project.repo.head().unwrap_or_default();
    let mut shown = 0;
    for chain in &state.chains {
        // A branch that was thrown away takes its findings with it, except in the full list.
        if !all && !project.repo.is_ancestor(&chain.head, &head) && chain.branch != project.repo.branch() {
            continue;
        }
        println!("Open since {} (round {} of {MAX_ROUNDS}):", short(&chain.head), chain.round);
        if let Some(why) = &chain.stopped {
            println!("Stopped: {}.", why.text());
        }
        for f in &chain.findings {
            println!("{}", describe(&f.finding));
            shown += 1;
        }
    }
    let nodes = Memb::start()?.nodes(&project.pocket())?;
    let mut remarks: Vec<&Node> = nodes
        .iter()
        .filter(|n| n.active && n.form == "assay-finding")
        .filter(|n| if all { true } else { n.properties["blocks"] == false && n.text("state") == "open" })
        .collect();
    remarks.sort_by_key(|n| std::cmp::Reverse(n.id));
    let total = remarks.len();
    if !all {
        remarks.truncate(10);
    }
    if !remarks.is_empty() {
        println!(
            "{}",
            if all { "Everything found so far, newest first:" } else { "Remarks, newest first (they block nothing):" }
        );
        for n in &remarks {
            println!("\n{}{}", if all { format!("[{}] ", n.text("state")) } else { String::new() }, n.desc);
        }
        if remarks.len() < total {
            println!("\n{} more: `{}`", total - remarks.len(), crate::command("findings --all"));
        }
    }
    if shown == 0 && remarks.is_empty() {
        println!("Nothing is open.");
    }
    Ok(0)
}

fn allow(words: &[&str]) -> Result<i32, String> {
    let (commit, reason) = match words {
        [commit, "--reason", reason] | ["--reason", reason, commit] if !commit.starts_with('-') => {
            (commit, reason.trim())
        }
        _ => return Err("use `assay allow <commit> --reason \"why it may go without a pass\"`".into()),
    };
    if reason.len() < 3 {
        return Err("give a reason that you will still understand next month".into());
    }
    // The gate knows this command by its name, so a copy with another name may not give it.
    let name = std::env::current_exe().ok().and_then(|p| p.file_stem().map(|n| n.to_ascii_lowercase()));
    if name.is_none_or(|n| n != "assay") {
        return Err("a commit can only be let through by the program named assay".into());
    }
    let project = here()?;
    let commit = project.repo.commit(commit)?;
    let repo = &project.repo;
    State::change(&project.dir(), |s| {
        s.chains.retain(|c| !repo.is_ancestor(&c.head, &commit));
        s.wanted.retain(|w| w.commit != commit);
        s.clear(&commit, Kind::Allowed, "", None, reason);
    })?;
    runner::no_longer_awaited(&project, &commit)?;
    println!("{} and everything before it may be pushed. The next commit is checked again.", short(&commit));
    Ok(0)
}

/// What the pane of `/assay` shows.
fn loaded(words: &[&str]) -> Result<i32, String> {
    let from_env = std::env::var("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
    let (mut session, mut as_json, mut wait) = (from_env.as_str(), false, false);
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        match *word {
            "--session" => session = rest.next().copied().ok_or("--session needs the id of a chat")?,
            "--json" => as_json = true,
            "--after-audit" => wait = true,
            other => return Err(format!("assay loaded does not know {other}")),
        }
    }
    let folder = folder()?;
    if wait {
        loaded::wait_for_change(&folder);
    }
    let shown = loaded::describe(&folder, session);
    if as_json {
        println!("{}", files::ascii_json(&shown));
        return Ok(0);
    }
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    let rows = |key: &str| shown[key].as_array().cloned().unwrap_or_default();
    if shown["project"] != "" {
        println!(
            "Project {}: Assay is switched {}",
            text(&shown["project"]),
            if shown["on"] == true { "on" } else { "off" }
        );
    }
    for key in ["line", "problem"] {
        if shown[key] != "" {
            println!("{}", text(&shown[key]));
        }
    }
    for row in rows("given") {
        println!("  in this chat      {:<9} {}  {}", text(&row["layer"]), text(&row["when"]), text(&row["note"]));
    }
    for row in rows("missing") {
        println!("  not in this chat  {:<9} {}", text(&row["layer"]), text(&row["why"]));
    }
    if shown["audit"] != "" {
        println!("audit  {}", text(&shown["audit"]));
    }
    Ok(0)
}

// ---- identity and run card

fn read_nodes(project: &Project) -> Result<(Memb, Known), String> {
    let mut memb = Memb::start()?;
    let known = Known::from_nodes(&memb.nodes(&project.pocket())?);
    known.cache(project);
    Ok((memb, known))
}

fn read_file(path: &str) -> Result<String, String> {
    if path == "-" {
        return std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string());
    }
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

/// The newest node of a kind is changed, so that memb keeps its history; the first one is made.
fn put(memb: &mut Memb, pocket: &str, old: Option<u64>, mut node: serde_json::Value) -> Result<(), String> {
    match old {
        Some(id) => {
            node.as_object_mut().map(|n| n.remove("form"));
            node["id"] = json!(id);
            node["pocket"] = json!(pocket);
            memb.call("update", node).map(drop)
        }
        None => memb.remember(pocket, node).map(drop),
    }
}

fn identity_show() -> Result<i32, String> {
    let project = here()?;
    let (_, known) = read_nodes(&project)?;
    if known.layers.is_empty() {
        println!(
            "{} has no identity yet. `{}` saves one layer.",
            project.name,
            crate::command("identity set <layer> <file>")
        );
    } else {
        println!("{}", known.text());
        if let Some(ui) = known.layer("ui").filter(|l| !l.applies_to.is_empty()) {
            println!("\nUI applies to: {}", ui.applies_to.join(", "));
        }
    }
    Ok(0)
}

fn identity_check() -> Result<i32, String> {
    let project = here()?;
    let (_, known) = read_nodes(&project)?;
    for name in crate::identity::LAYERS {
        match known.layer(name) {
            None => println!("{name}: not written"),
            Some(layer) => {
                println!("{name}: {} characters, {} checks", layer.text.chars().count(), layer.checks.len());
                for advice in layer.advice() {
                    println!("  - {advice}");
                }
            }
        }
    }
    Ok(0)
}

fn identity_set(layer: &str, file: &str) -> Result<i32, String> {
    let layer = Layer::parse(layer, &read_file(file)?)?;
    let project = here()?;
    let (mut memb, known) = read_nodes(&project)?;
    let old = known.layer(&layer.layer).map(|l| l.node);
    put(&mut memb, &project.pocket(), old, layer.node(&project.name, &when(now_ms())))?;
    Known::from_nodes(&memb.nodes(&project.pocket())?).cache(&project);
    println!(
        "{} of {} is saved, with {} checks. New sessions begin with it.",
        layer.title(),
        project.name,
        layer.checks.len()
    );
    for advice in layer.advice() {
        println!("  - {advice}");
    }
    Ok(0)
}

fn runcard_show() -> Result<i32, String> {
    let project = here()?;
    let (_, known) = read_nodes(&project)?;
    match known.card {
        None => {
            println!("{} has no run card yet. `{}` saves a draft.", project.name, crate::command("runcard set <file>"))
        }
        Some(card) => {
            println!("{}", card.markdown());
            println!(
                "\nBrowser: {}\nApproved: {}",
                if card.browser { "yes" } else { "no" },
                if card.approved { "yes" } else { "not yet" }
            );
        }
    }
    Ok(0)
}

fn runcard_set(file: &str) -> Result<i32, String> {
    let card = Card::parse(&read_file(file)?)?;
    let project = here()?;
    let (mut memb, known) = read_nodes(&project)?;
    put(&mut memb, &project.pocket(), known.card.map(|c| c.node), card.node(&project.name))?;
    Known::from_nodes(&memb.nodes(&project.pocket())?).cache(&project);
    println!(
        "The run card of {} is saved as a draft. Once the user agrees with it: `{}`.",
        project.name,
        crate::command("runcard approve")
    );
    Ok(0)
}

fn runcard_approve() -> Result<i32, String> {
    let project = here()?;
    let (mut memb, known) = read_nodes(&project)?;
    let Some(card) = known.card else { return Err("there is no run card to approve".into()) };
    memb.call("update", json!({"pocket": project.pocket(), "id": card.node, "properties": {"approved": true}}))?;
    Known::from_nodes(&memb.nodes(&project.pocket())?).cache(&project);
    println!("The run card of {} is approved.", project.name);
    Ok(0)
}

// ---- doctor

/// What doctor says of the program that is to be Claude Code, after its answer to `--version`.
fn told_version(program: &std::path::Path, success: bool, said: &str) -> Result<String, String> {
    match said.trim() {
        version if success && !version.is_empty() => Ok(format!("{version} at {}", program.display())),
        _ => Err(format!("{} does not tell its version, so it may not be Claude Code", program.display())),
    }
}

fn doctor() -> Result<i32, String> {
    let mut failed = 0;
    let mut say = |name: &str, result: Result<String, String>| match result {
        Ok(text) => println!("ok    {name}: {text}"),
        Err(why) => {
            failed += 1;
            println!("FAIL  {name}: {why}");
        }
    };
    say(
        "assay",
        Ok(format!("{} at {}", env!("CARGO_PKG_VERSION"), std::env::current_exe().unwrap_or_default().display())),
    );
    let home = files::home();
    let probe = home.join("doctor.tmp");
    say(
        "folder",
        files::replace(&probe, "x")
            .map(|()| home.display().to_string())
            .map_err(|e| format!("{} cannot be written: {e}", home.display())),
    );
    let _ = std::fs::remove_file(&probe);
    let config = Config::read();
    say(
        "config.toml",
        config
            .as_ref()
            .map(|c| {
                format!(
                    "model {}, at most ${} and {} minutes for one audit",
                    c.model, c.max_budget_usd, c.timeout_minutes
                )
            })
            .map_err(Clone::clone),
    );
    say("git", project::git(&std::env::temp_dir(), &["--version"]));
    say("memb", memb::version().map(|v| format!("{v} at {}", memb::program().display())));
    let config = config.unwrap_or_default();
    match auditor::browser(&config) {
        Some(path) if std::path::Path::new(&path).is_file() => say("browser", Ok(path)),
        Some(path) => {
            say("browser", Err(format!("there is no {path}; set `browser_path` in config.toml to its full path")))
        }
        None if config.browser != Config::default().browser => println!("info  browser: {}", config.browser.join(" ")),
        None => {
            println!("info  browser: Google Chrome, where it is installed; `browser_path` in config.toml names another")
        }
    }
    say("sandbox", sandbox::check(&config));
    say(
        "claude",
        auditor::startable(&config).and_then(|p| {
            let out = project::quiet(&p).arg("--version").output().map_err(|e| format!("{}: {e}", p.display()))?;
            told_version(&p, out.status.success(), &String::from_utf8_lossy(&out.stdout))
        }),
    );
    say("credentials", mask::Masker::load().map(|_| "the rules that hide them are loaded".into()));
    match Repo::find(&folder()?) {
        None => println!("info  project: this folder is not in a git repository"),
        Some(_) => match here() {
            Err(why) => println!("info  project: {why}"),
            Ok(project) => {
                say(
                    "project",
                    Ok(format!(
                        "{}, {} working on it",
                        project.name,
                        if runner::is_running(&project.name) { "an auditor is" } else { "nobody is" }
                    )),
                );
                say(
                    "pocket",
                    Memb::start().and_then(|mut m| {
                        Ok(match m.pocket(&project.pocket())? {
                            memb::Pocket::Open => format!("{} can be read and written", project.pocket()),
                            memb::Pocket::ReadOnly(why) => format!("{why}; results wait until that changes"),
                        })
                    }),
                );
                say(
                    "state",
                    State::read(&project.dir()).map(|s| {
                        format!(
                            "{} commits cleared, {} failed rounds open",
                            s.cleared.iter().filter(|c| c.base != EMPTY_TREE || c.kind == Kind::Pass).count(),
                            s.chains.len()
                        )
                    }),
                );
            }
        },
    }
    match record::waiting().len() {
        0 => println!("ok    outbox: empty"),
        n => println!("info  outbox: {n} result(s) wait to be saved"),
    }
    let errors = std::fs::read_to_string(home.join("errors.log")).unwrap_or_default();
    let last: Vec<&str> = errors.lines().rev().take(5).collect();
    if last.is_empty() {
        println!("ok    errors.log: nothing went wrong so far");
    } else {
        println!("info  errors.log: {} line(s), the latest:", errors.lines().count());
        for line in last.iter().rev() {
            println!("        {line}");
        }
    }
    Ok(i32::from(failed > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_that_tells_its_version_is_ok() {
        let program = std::path::Path::new("claude.exe");
        assert_eq!(
            told_version(program, true, "2.1.358 (Claude Code)\r\n").unwrap(),
            "2.1.358 (Claude Code) at claude.exe"
        );
        for (success, said) in [(false, ""), (true, ""), (true, " \r\n"), (false, "2.1.358 (Claude Code)")] {
            assert!(told_version(program, success, said).is_err(), "{success} {said:?}");
        }
    }
}
