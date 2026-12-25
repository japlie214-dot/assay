//! After a shell command: write it down, and look whether it made a commit.

use super::{Answer, Event, record};
use crate::files::cut;
use crate::project::Project;
use crate::recorder::{What, tail};
use crate::runner::{self, Look, Waited};
use crate::state::End;
use crate::{files, shell};
use serde_json::json;
use std::time::Duration;

/// A little less than the hook's own limit in `hooks.json`.
pub const LONGEST: Duration = Duration::from_secs(3540);

pub fn after(event: &Event) -> Result<Answer, String> {
    let command = event.input("command");
    let here = event.folder();
    let mut projects: Vec<Project> = Project::of(&here)?.into_iter().collect();
    if let Some(project) = projects.first() {
        record::write(project, event, what(event))?;
    }
    // `git -C ../other commit` works on another working copy.
    for dir in shell::steps(command, event.text("tool_name") == "PowerShell").into_iter().filter_map(|s| s.dir) {
        if let Some(project) = Project::of(&here.join(dir))?
            && !projects.iter().any(|p| p.repo == project.repo)
        {
            projects.push(project);
        }
    }
    let mut waits = Vec::new();
    for project in projects {
        match runner::look(&project, event.text("session_id")) {
            Ok(Look::Queued(commit)) => waits.push((project, commit)),
            Ok(Look::Nothing) => {}
            Err(why) => files::note_error("tool", &why),
        }
    }
    let Some((project, commit)) = waits.into_iter().next() else { return Ok(Answer::default()) };
    match runner::wait(&project, &commit, LONGEST)? {
        Waited::Done(outcome) if runner::claim(&project.dir(), &commit)? => {
            // Somebody tried to push since the last pass, perhaps before a repair: tell them it is open.
            let is_open = matches!(outcome.end, End::Pass | End::Broken);
            let quiet = is_open && !runner::no_longer_awaited(&project, &commit).unwrap_or(true);
            Ok(if quiet {
                Answer::json(json!({"systemMessage": outcome.text}))
            } else {
                Answer { wake: Some(outcome.text), json: None }
            })
        }
        Waited::TooLong => Err(format!(
            "the audit of {} took longer than {} minutes; its result comes with the next session or push",
            crate::project::short(&commit),
            LONGEST.as_secs() / 60
        )),
        _ => Ok(Answer::default()),
    }
}

fn what(event: &Event) -> What {
    let failed = event.text("hook_event_name") == "PostToolUseFailure";
    let response = &event.0["tool_response"];
    let output = if failed {
        event.text("error").to_owned()
    } else if let Some(text) = response.as_str() {
        text.to_owned()
    } else {
        ["stdout", "stderr"]
            .iter()
            .filter_map(|k| response[k].as_str())
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    What::Command {
        command: cut(event.input("command"), 2000),
        about: cut(event.input("description"), 200),
        ok: !failed,
        ms: event.0["duration_ms"].as_f64().unwrap_or_default() as u64,
        tail: tail(&output),
    }
}
