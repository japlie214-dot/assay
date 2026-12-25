//! The silent hooks: they write one line and say nothing.

use super::{Answer, Event};
use crate::files::without_middle;
use crate::project::{self, Project, plain};
use crate::recorder::{self, What};
use serde_json::Value;
use std::path::Path;

/// More than a person writes: a whole log that was pasted. Its middle is not kept.
const LONGEST_TEXT: usize = 60_000;

fn kept(text: &str) -> String {
    without_middle(text, LONGEST_TEXT, "Assay did not keep them")
}

pub fn write(project: &Project, event: &Event, what: What) -> Result<(), String> {
    recorder::record(&project.dir(), event.text("session_id"), &plain(&project.repo.top), event.text("agent_id"), what)
}

pub fn prompt(event: &Event) -> Result<Answer, String> {
    // A finding that wakes the agent arrives as a prompt, too.
    if !recorder::is_automatic(event.text("prompt"))
        && let Some(project) = Project::of(&event.folder())?
    {
        write(&project, event, What::Message { text: kept(event.text("prompt")) })?;
    }
    Ok(Answer::default())
}

/// The user's answers to questions that the agent asked with buttons are requests like any other.
pub fn answers(event: &Event) -> Result<Answer, String> {
    let given =
        event.0["tool_response"]["answers"].as_object().or_else(|| event.0["tool_input"]["answers"].as_object());
    let lines: Vec<String> = given
        .into_iter()
        .flatten()
        .map(|(question, answer)| {
            let answer = match answer {
                Value::String(text) => text.clone(),
                Value::Array(several) => several.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
                other => other.to_string(),
            };
            format!("(The agent asked: {question})\n{answer}")
        })
        .collect();
    if !lines.is_empty()
        && let Some(project) = Project::of(&event.folder())?
    {
        write(&project, event, What::Message { text: kept(&lines.join("\n\n")) })?;
    }
    Ok(Answer::default())
}

pub fn stop(event: &Event) -> Result<Answer, String> {
    let text = event.text("last_assistant_message");
    if !text.is_empty()
        && let Some(project) = Project::of(&event.folder())?
    {
        write(&project, event, What::Report { text: kept(text) })?;
    }
    Ok(Answer::default())
}

/// The file may lie in another project than the one the session was started in.
pub fn file(event: &Event) -> Result<Answer, String> {
    let path = [event.input("file_path"), event.input("notebook_path")]
        .into_iter()
        .find(|p| !p.is_empty())
        .unwrap_or_default();
    let folder = Path::new(path).parent().filter(|p| p.is_absolute()).map_or_else(|| event.folder(), Path::to_path_buf);
    if let Some(project) = Project::of(&folder)? {
        let ok = event.text("hook_event_name") != "PostToolUseFailure";
        let inside = project::inside(&project.repo.top, Path::new(path));
        write(&project, event, What::File { path: inside.unwrap_or_else(|| path.to_owned()), ok })?;
    }
    Ok(Answer::default())
}
