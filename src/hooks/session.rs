//! What a session begins with: the project's identity, how to write a commit message, and results
//! that came while nobody was there.

use super::{Answer, Event};
use crate::files;
use crate::identity::{Known, Layer};
use crate::loaded::{self, Occasion};
use crate::memb::{self, Memb};
use crate::project::{Project, inside};
use crate::record;
use crate::runner;
use crate::state::State;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

const COMMITS: &str = "This project is checked by Assay: every commit is audited in the background, and `git push` opens once it has passed. Nothing to do for it and nothing to mention. The result of your newest commit comes to you by itself, a pass too: do not wait or ask for it.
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
        // The main part tells the person when memb is missing.
        let known = read(&project).unwrap_or_else(|why| {
            files::note_error(part, &why);
            // Slow is not off: then the text that was read last is better than none.
            if why == memb::SILENT { Known::cached(&project) } else { Known::default() }
        });
        let layers: Vec<&Layer> = known
            .layers
            .iter()
            .filter(|l| names.contains(&l.layer.as_str()))
            .filter(|l| l.layer != "ui" || l.applies_to.is_empty())
            .collect();
        let occasion = match event.text("source") {
            "clear" => Occasion::Clear,
            "compact" => Occasion::Compaction,
            _ => Occasion::Start,
        };
        loaded::give(&project, event.text("session_id"), occasion, names, &layers)?;
        return Ok(if layers.is_empty() { Answer::default() } else { context(present(&project.name, &layers)) });
    }

    loaded::forget_old(&project);
    let mut parts = Vec::new();
    // Half of the time there is, so that a memb that hangs leaves enough for the waiting results.
    let asked = Memb::start_within(Duration::from_secs(4)).and_then(|mut m| {
        m.pocket(&project.pocket())?;
        Ok(m)
    });
    let memb = match asked {
        Ok(memb) => Some(memb),
        Err(why) => {
            files::note_error(part, &why);
            if why != memb::SILENT {
                return Ok(Answer::json(
                    json!({"systemMessage": format!("Assay is not checking this project: {}", crate::runnable(&why))}),
                ));
            }
            None
        }
    };
    if !resumed {
        parts.push(COMMITS.to_owned());
    }
    let state = State::read(&dir)?;
    let here = project.repo.head();
    // Old news about a commit that was left behind helps nobody.
    let is_here = |commit: &str| here.as_ref().is_some_and(|h| project.repo.is_ancestor(commit, h));
    let news: Vec<_> = state.outcomes.iter().filter(|o| !o.delivered).map(|o| (o, is_here(&o.commit))).collect();
    if let Some(mut memb) = memb {
        record::empty_outbox(&mut memb);
    }
    // Taken last, when nothing slow can come between that and telling it.
    for (outcome, still) in news {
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
    let voice = if layers.iter().any(|l| l.layer == "voice") {
        " The voice is how the software speaks to its users, not how you answer in this chat."
    } else {
        ""
    };
    format!(
        "# What {project} wants to be\n\nThe user wrote or approved this text for their own project. Work in its spirit; each check is held against the finished software.{voice}\n\n<project_identity>\n{}\n</project_identity>",
        texts.join("\n\n")
    )
}

/// Before the first interface file of a session is written.
pub fn interface(event: &Event) -> Result<Answer, String> {
    let file = event.input("file_path");
    let folder = Path::new(file).parent().filter(|p| p.is_absolute()).map_or_else(|| event.folder(), Path::to_path_buf);
    // The folder of a new file may not exist yet; the search goes upwards all the same.
    let Some(project) = Project::of(&folder)? else { return Ok(Answer::default()) };
    let known = Known::cached(&project);
    let Some(ui) = known.layer("ui") else { return Ok(Answer::default()) };
    let path = inside(&project.repo.top, Path::new(file)).unwrap_or_else(|| file.to_owned());
    let session = event.text("session_id");
    if !ui.applies(&path) || loaded::has(&project, session, "ui") {
        return Ok(Answer::default());
    }
    // Once in a session it is worth asking whether memb may still be read. Switched off is off; a memb
    // that is only slow is no reason to go without the text that was read last.
    let asked = Memb::start_within(Duration::from_secs(2)).and_then(|mut m| m.pocket(&project.pocket()).map(drop));
    if let Err(why) = asked {
        if why != memb::SILENT {
            return Err(why);
        }
        files::note_error("ui", &why);
    }
    loaded::give(&project, session, Occasion::File, &["ui"], &[ui])?;
    Ok(Answer::json(
        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": present(&project.name, &[ui])}}),
    ))
}
