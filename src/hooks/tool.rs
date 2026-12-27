//! After a shell command: write it down, and look whether it made a commit.

use super::{Answer, Event, record};
use crate::files::cut;
use crate::project::Project;
use crate::recorder::{What, tail};
use crate::runner::{self, Look, Waited};
use crate::state::End;
use crate::{files, shell};
use serde_json::json;
use std::time::{Duration, Instant};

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
        if shell::is_unknown(&here.join(&dir)) {
            continue;
        }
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
    // Nearly always one; `git -C ../other commit` in the same command makes it two.
    let end = Instant::now() + LONGEST;
    let (mut news, mut quiet) = (Vec::new(), Vec::new());
    for (project, commit) in waits {
        match runner::wait(&project, &commit, end.saturating_duration_since(Instant::now())) {
            Ok(Waited::Done(outcome)) => {
                // Not written down as told, so the next session tells it. What the others brought is kept.
                let is_mine = runner::claim(&project.dir(), &commit).unwrap_or_else(|why| {
                    files::note_error("tool", &why);
                    false
                });
                if !is_mine {
                    continue;
                }
                let is_open = matches!(outcome.end, End::Pass | End::Broken);
                // Somebody tried to push since the last pass, perhaps before a repair: tell them it is open.
                let is_awaited = is_open && runner::no_longer_awaited(&project, &commit).unwrap_or(false);
                if is_open && !is_awaited && runner::is_overtaken(&project, &outcome) {
                    quiet.push(outcome.text);
                } else if outcome.end == End::Pass {
                    news.push(format!("{}\n{GO_ON}", outcome.text));
                } else if outcome.end == End::Broken {
                    news.push(format!("{}\n{TELL_THEM}", outcome.text));
                } else {
                    news.push(outcome.text);
                }
            }
            Ok(Waited::Joined(_)) => {}
            Ok(Waited::TooLong) => files::note_error(
                "tool",
                &format!(
                    "the audit of {} took longer than {} minutes; its result comes with the next session or push",
                    crate::project::short(&commit),
                    LONGEST.as_secs() / 60
                ),
            ),
            Err(why) => files::note_error("tool", &why),
        }
    }
    Ok(if !news.is_empty() {
        news.append(&mut quiet);
        Answer { wake: Some(news.join("\n\n")), json: None }
    } else if !quiet.is_empty() {
        Answer::json(json!({"systemMessage": quiet.join("\n")}))
    } else {
        Answer::default()
    })
}

/// A pass wakes the agent, and most of the time there is nothing left to do. Claude Code does not accept a turn
/// without a visible answer: it asks once more. So one line is asked for, and not silence.
const GO_ON: &str = "If something waited for this, go on with it now. If not, answer only `Assay passed.` and end your turn. A pass is no request to push, so do not offer it either.";

/// The agent hears this one, and silence toward the person would look like a pass.
const TELL_THEM: &str = "Tell the user in one sentence that nobody has checked it, and why.";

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
