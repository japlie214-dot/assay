//! Which identity a chat is working from: a record of the text each session was really given, held
//! against the pocket as it is now. The pane only draws what comes out of here.

use crate::depth::Depth;
use crate::files::{self, Lock, now_ms};
use crate::identity::{Known, LAYERS, Layer};
use crate::memb::Memb;
use crate::project::{Project, Repo, short};
use crate::runner;
use crate::state::{End, Kind, MAX_ROUNDS, State, base_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Occasion {
    Start,
    Clear,
    Compaction,
    /// The first file that the layer applies to.
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Given {
    /// Exactly what the chat got, also when the pocket has something newer.
    #[serde(flatten)]
    layer: Layer,
    first: (Occasion, u64),
    /// The last time it was given again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    again: Option<u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    given: Vec<Given>,
}

fn folder(project: &Project) -> PathBuf {
    project.dir().join("sessions")
}

fn path(project: &Project, session: &str) -> PathBuf {
    let name: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    folder(project).join(format!("{name}.json"))
}

fn read(project: &Project, session: &str) -> Record {
    files::read_json(&path(project, session)).ok().flatten().unwrap_or_default()
}

pub fn has(project: &Project, session: &str, layer: &str) -> bool {
    read(project, session).given.iter().any(|g| g.layer.layer == layer)
}

/// Writes down what a chat gets now. Of `names`, those that are not among `layers` are no longer in
/// the chat: a new start and a compaction leave nothing behind but what is given again.
pub fn give(
    project: &Project,
    session: &str,
    occasion: Occasion,
    names: &[&str],
    layers: &[&Layer],
) -> Result<(), String> {
    if session.is_empty() {
        return Ok(());
    }
    // The parts of a session start run side by side.
    let _lock = Lock::wait(&project.dir().join("sessions.lock"))?;
    let mut record = read(project, session);
    apply(&mut record, occasion, names, layers, now_ms());
    files::write_json(&path(project, session), &record)
}

fn apply(record: &mut Record, occasion: Occasion, names: &[&str], layers: &[&Layer], now: u64) {
    let before: Vec<Given> = std::mem::take(&mut record.given);
    let old = |name: &str| before.iter().find(|g| g.layer.layer == name).cloned();
    for name in LAYERS {
        let next = if names.contains(&name) {
            layers.iter().find(|l| l.layer == name).map(|l| {
                let earlier = old(name).filter(|_| occasion == Occasion::Compaction);
                Given {
                    layer: (*l).clone(),
                    again: earlier.as_ref().map(|_| now),
                    first: earlier.map_or((occasion, now), |g| g.first),
                }
            })
        } else {
            old(name)
        };
        record.given.extend(next);
    }
}

/// Records of chats that ended long ago.
pub fn forget_old(project: &Project) {
    for entry in std::fs::read_dir(folder(project)).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_millis(30 * files::DAY_MS)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn when(given: &Given, now: u64) -> String {
    let (occasion, at) = given.first;
    let at = files::clock(at, now);
    let first = match occasion {
        Occasion::Start => format!("at the start {at}"),
        Occasion::Clear => format!("after /clear {at}"),
        Occasion::Compaction => format!("after compaction {at}"),
        Occasion::File => format!("with the first interface file {at}"),
    };
    match given.again {
        Some(again) => format!("{first}, again after compaction {}", files::clock(again, now)),
        None => first,
    }
}

const NEW_TEXT: &str = "a new chat, /clear or a compaction brings the new text";

fn note(given: &Given, now: Option<&Known>) -> String {
    let Some(known) = now else { return String::new() };
    match known.layer(&given.layer.layer) {
        None => "taken away since: this chat still has it".into(),
        Some(l) if (&l.text, &l.checks) != (&given.layer.text, &given.layer.checks) => {
            format!("changed since: this chat has the older text; {NEW_TEXT}")
        }
        Some(_) => String::new(),
    }
}

fn why_missing(layer: &Layer) -> String {
    if layer.applies_to.is_empty() {
        "not given to this chat: a new chat, /clear or a compaction brings it".into()
    } else {
        format!("comes with the first interface file ({})", layer.applies_to.join(", "))
    }
}

/// Everything the pane shows, or one line instead.
pub fn describe(folder: &Path, session: &str) -> Value {
    let line = |text: String| json!({"project": "", "on": false, "line": text, "problem": "", "given": [], "missing": [], "audit": "", "busy": false});
    let project = match Project::of(folder) {
        Ok(Some(project)) => project,
        Ok(None) => {
            let Some(repo) = Repo::find(folder) else {
                return line("Assay is off here: this folder is not in a git repository.".into());
            };
            let mut out = line("Nothing is checked here. Ask Claude to switch it on.".into());
            out["project"] = json!(repo.top.file_name().unwrap_or_default().to_string_lossy());
            return out;
        }
        Err(why) => return line(why),
    };
    let known = Memb::start().and_then(|mut m| m.nodes(&project.pocket())).map(|nodes| Known::from_nodes(&nodes));
    let problem = known.as_ref().err().cloned().unwrap_or_default();
    let (audit, busy) = audit_line(&project).unwrap_or_else(|why| (why, false));
    let mut out = join(&read(&project, session), known.as_ref().ok(), now_ms());
    out["project"] = json!(project.name);
    out["on"] = json!(true);
    out["problem"] = json!(problem);
    out["audit"] = json!(audit);
    out["busy"] = json!(busy);
    out
}

fn join(record: &Record, known: Option<&Known>, now: u64) -> Value {
    let given: Vec<Value> = record
        .given
        .iter()
        .map(|g| {
            json!({"layer": g.layer.layer, "when": when(g, now), "note": note(g, known),
                   "text": g.layer.text, "checks": g.layer.checks})
        })
        .collect();
    let missing: Vec<Value> = known
        .into_iter()
        .flat_map(|k| &k.layers)
        .filter(|l| !record.given.iter().any(|g| g.layer.layer == l.layer))
        .map(|l| json!({"layer": l.layer, "why": why_missing(l)}))
        .collect();
    let has_none = given.is_empty() && known.is_some_and(|k| k.layers.is_empty());
    let line = if has_none { "This project has no identity yet. Ask Claude to write one with you." } else { "" };
    json!({"line": line, "given": given, "missing": missing})
}

/// One line about the current commit, and whether it will change by itself.
fn audit_line(project: &Project) -> Result<(String, bool), String> {
    let repo = &project.repo;
    let state = State::read(&project.dir())?;
    let Some(head) = repo.head() else { return Ok(("no commit yet".into(), false)) };
    let name = short(&head);
    let unchecked = state.unchecked(repo, &head)?;
    let chain = base_of(repo, &unchecked)
        .and_then(|base| state.chain(repo, &head, &base, repo.branch().as_deref()))
        .map(|at| &state.chains[at]);
    if runner::is_running(&project.name) {
        if let Some((commit, since)) = &state.running {
            let round =
                chain.filter(|_| *commit == head).map_or(1, |c| if c.stopped.is_some() { 1 } else { c.round + 1 });
            let minutes = now_ms().saturating_sub(*since) / 60_000;
            let time = if minutes == 0 { "since a moment ago".into() } else { format!("for {minutes} min") };
            return Ok((format!("{}  round {round} of {MAX_ROUNDS}, running {time}", short(commit)), true));
        }
        if state.wanted.iter().any(|w| w.commit == head) {
            return Ok((format!("{name}  waiting for its turn"), true));
        }
    }
    let last = state.outcome(&head);
    let stopped = chain.and_then(|c| c.stopped.as_ref()).filter(|_| !unchecked.is_empty());
    let text = match last.map(|o| o.end) {
        _ if unchecked.is_empty() => match state.cleared.iter().find(|c| c.commit == head) {
            Some(c) if c.kind == Kind::Start => "Assay started from here".into(),
            Some(c) if c.kind == Kind::Allowed => "let through by you".into(),
            Some(c) => format!("passed{}", if c.depth == Some(Depth::Journey) { ", by using it" } else { "" }),
            None => state.how_open(repo, &head).into(),
        },
        None | Some(End::Fail) if stopped.is_some() => {
            format!("stopped, you decide. {}", stopped.map(|w| w.text()).unwrap_or_default())
        }
        Some(End::Fail) => {
            let open = chain.map_or(0, |c| c.findings.len());
            let round = chain.map_or(1, |c| c.round);
            format!(
                "failed round {round} of {MAX_ROUNDS}, {open} open {}",
                if open == 1 { "finding" } else { "findings" }
            )
        }
        Some(End::NoResult) => "no result: push stays closed".into(),
        Some(End::Broken) => "nobody could check it: push is open".into(),
        Some(End::Pass) => "passed".into(),
        None => "not checked yet".into(),
    };
    Ok((format!("{name}  {text}"), false))
}

/// Waits until the audit is no longer where it was, so that an open pane hears of the end. Gives up
/// before Claude Code's own limit for a program that a mod started.
pub fn wait_for_change(folder: &Path) {
    let Ok(Some(project)) = Project::of(folder) else { return };
    let look = || {
        State::read(&project.dir())
            .map(|s| (s.running, s.wanted.len(), s.outcomes.last().map(|o| (o.commit.clone(), o.at))))
            .ok()
    };
    let (first, start) = (look(), Instant::now());
    while start.elapsed() < Duration::from_secs(540) && look() == first && runner::is_running(&project.name) {
        std::thread::sleep(Duration::from_millis(1000));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, text: &str) -> Layer {
        Layer { layer: name.into(), text: text.into(), ..Layer::default() }
    }
    const HOUR: u64 = 3_600_000;

    #[test]
    fn the_record_follows_what_a_chat_has() {
        let (soul, voice) = (layer("soul", "a"), layer("voice", "b"));
        let ui = Layer { applies_to: vec!["*.css".into()], ..layer("ui", "c") };
        let known = Known { layers: vec![soul.clone(), voice.clone(), ui.clone()], card: None };
        let mut r = Record::default();
        apply(&mut r, Occasion::Start, &["soul", "craft"], &[&soul], HOUR);
        apply(&mut r, Occasion::Start, &["voice", "glossary", "ui"], &[&voice], HOUR);
        let seen = |r: &Record, known: &Known| {
            let v = join(r, Some(known), 2 * HOUR);
            let names = |key: &str| {
                v[key].as_array().unwrap().iter().map(|x| x["layer"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
            };
            (names("given"), names("missing"), v)
        };
        let (given, missing, v) = seen(&r, &known);
        assert_eq!((given, missing), (vec!["soul".to_owned(), "voice".to_owned()], vec!["ui".to_owned()]));
        assert_eq!(v["missing"][0]["why"], "comes with the first interface file (*.css)");
        assert_eq!(v["given"][0]["note"], "");

        apply(&mut r, Occasion::File, &["ui"], &[&ui], HOUR + 1);
        assert_eq!(seen(&r, &known).0, ["soul", "voice", "ui"]);

        // Somebody edits the soul: this chat has the older text until it is given again.
        let newer = Known { layers: vec![layer("soul", "new"), voice.clone(), ui.clone()], card: None };
        let v = seen(&r, &newer).2;
        assert!(v["given"][0]["note"].as_str().unwrap().starts_with("changed since"));
        assert_eq!((v["given"][0]["text"].clone(), v["given"][1]["note"].clone()), (json!("a"), json!("")));
        apply(&mut r, Occasion::Compaction, &["soul", "craft"], &[&newer.layers[0]], 2 * HOUR);
        apply(&mut r, Occasion::Compaction, &["voice", "glossary", "ui"], &[&voice], 2 * HOUR);
        let (given, missing, v) = seen(&r, &newer);
        assert_eq!((given, missing), (vec!["soul".to_owned(), "voice".to_owned()], vec!["ui".to_owned()]));
        assert_eq!(v["given"][0]["note"], "");
        let text = v["given"][0]["when"].as_str().unwrap();
        assert!(text.starts_with("at the start ") && text.contains(", again after compaction "), "{text}");

        // A new start forgets the old one.
        apply(&mut r, Occasion::Clear, &["soul", "craft"], &[], 3 * HOUR);
        assert_eq!(seen(&r, &newer).0, ["voice"]);
        assert_eq!(
            join(&Record::default(), Some(&Known::default()), 0)["line"],
            "This project has no identity yet. Ask Claude to write one with you."
        );
    }
}
