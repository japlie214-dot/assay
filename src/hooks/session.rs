//! What a session begins with: the project's identity, how to write a commit message, and results
//! that came while nobody was there.

use super::{Answer, Event};
use crate::files;
use crate::identity::{Known, Layer};
use crate::memb::{self, Memb};
use crate::project::{Project, plain};
use crate::record;
use crate::runner;
use crate::state::State;
use serde_json::json;
use std::path::Path;

const COMMITS: &str = "This project is checked by Assay: every commit is audited in the background, and `git push` opens once it has passed. Nothing to do for it and nothing to mention; problems come to you by themselves.
Commit messages: the first line says what is different for the user, in plain words. Then, unless the change is trivial, short lines `Why: <reason>`, `Check: <command or steps, and what should happen>`, `On purpose: <an odd choice, if any>`, `Not tested: <what is unsure>`.";

pub fn start(part: &str, event: &Event) -> Result<Answer, String> {
    let is_main = part == "session";
    // The parts run side by side; one of them does the searching.
    let found = if is_main { Project::of_or_moved(&event.folder())? } else { Project::of(&event.folder())? };
    let Some(project) = found else { return Ok(Answer::default()) };
    let dir = project.dir();
    let resumed = event.text("source") == "resume";
    let context = |text: String| {
        Answer::json(json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}}))
    };
    if !is_main {
        // Still in the chat after a resume.
        if resumed {
            return Ok(Answer::default());
        }
        let names: &[&str] = if part == "identity-1" { &["soul", "craft"] } else { &["voice", "glossary", "ui"] };
        // The main part says it when memb is missing.
        let Ok(known) = read(&project) else { return Ok(Answer::default()) };
        let layers: Vec<&Layer> = known
            .layers
            .iter()
            .filter(|l| names.contains(&l.layer.as_str()))
            .filter(|l| l.layer != "ui" || l.applies_to.is_empty())
            .collect();
        return Ok(if layers.is_empty() { Answer::default() } else { context(present(&project.name, &layers)) });
    }

    let mark = shown(&project, event);
    let _ = std::fs::remove_file(mark);
    let mut parts = Vec::new();
    if let Err(why) = memb::version().and_then(|_| Memb::start()?.pocket(&project.pocket()).map(drop)) {
        return Ok(Answer::json(json!({"systemMessage": format!("Assay is not checking this project: {why}")})));
    }
    if !record::waiting().is_empty() {
        record::empty_outbox(&mut Memb::start()?);
    }
    if !resumed {
        parts.push(COMMITS.to_owned());
    }
    let state = State::read(&dir)?;
    let here = project.repo.head();
    for outcome in state.outcomes.iter().filter(|o| !o.delivered) {
        // Old news about a commit that was left behind helps nobody.
        let still = here.as_ref().is_some_and(|h| project.repo.is_ancestor(&outcome.commit, h));
        if runner::claim(&dir, &outcome.commit)? && still {
            parts.push(format!("This result came while no session was open:\n{}", outcome.text));
        }
    }
    Ok(if parts.is_empty() { Answer::default() } else { context(parts.join("\n\n")) })
}

fn read(project: &Project) -> Result<Known, String> {
    let known = Known::from_nodes(&Memb::start()?.nodes(&project.pocket())?);
    known.cache(project);
    Ok(known)
}

fn present(project: &str, layers: &[&Layer]) -> String {
    let texts: Vec<String> = layers.iter().map(|l| l.markdown()).collect();
    format!(
        "# What {project} wants to be\n\nThe user wrote or approved this text for their own project. Work in its spirit; each check is held against the finished software.\n\n{}",
        texts.join("\n\n")
    )
}

/// Remembers that this session has the UI text.
fn shown(project: &Project, event: &Event) -> std::path::PathBuf {
    let session: String =
        event.text("session_id").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    project.dir().join("ui").join(session)
}

/// Before the first interface file of a session is written.
pub fn interface(event: &Event) -> Result<Answer, String> {
    let file = event.input("file_path");
    let folder = Path::new(file).parent().filter(|p| p.is_absolute()).map_or_else(|| event.folder(), Path::to_path_buf);
    // The folder of a new file may not exist yet; the search goes upwards all the same.
    let Some(project) = Project::of(&folder)? else { return Ok(Answer::default()) };
    let known = Known::cached(&project);
    let Some(ui) = known.layer("ui") else { return Ok(Answer::default()) };
    let path = plain(Path::new(file));
    let path = path.strip_prefix(&(plain(&project.repo.top) + "/")).unwrap_or(&path);
    let mark = shown(&project, event);
    if !ui.applies(path) || mark.exists() {
        return Ok(Answer::default());
    }
    files::replace(&mark, "").map_err(|e| e.to_string())?;
    Ok(Answer::json(
        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": present(&project.name, &[ui])}}),
    ))
}
