//! The silent hooks: they write one line and say nothing.

use super::{Answer, Event};
use crate::files::cut;
use crate::project::{Project, plain};
use crate::recorder::{self, What};
use std::path::Path;

pub fn write(project: &Project, event: &Event, what: What) -> Result<(), String> {
    recorder::record(&project.dir(), event.text("session_id"), &plain(&project.repo.top), event.text("agent_id"), what)
}

pub fn prompt(event: &Event) -> Result<Answer, String> {
    // A finding that wakes the agent arrives as a prompt, too.
    if !recorder::is_automatic(event.text("prompt"))
        && let Some(project) = Project::of(&event.folder())?
    {
        write(&project, event, What::Message { text: cut(event.text("prompt"), 8000) })?;
    }
    Ok(Answer::default())
}

pub fn stop(event: &Event) -> Result<Answer, String> {
    let text = event.text("last_assistant_message");
    if !text.is_empty()
        && let Some(project) = Project::of(&event.folder())?
    {
        write(&project, event, What::Report { text: cut(text, 6000) })?;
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
        let inside = plain(Path::new(path))
            .strip_prefix(&(plain(&project.repo.top) + "/"))
            .map(|r| path[path.len() - r.len()..].replace('\\', "/"));
        write(&project, event, What::File { path: inside.unwrap_or_else(|| path.to_owned()), ok })?;
    }
    Ok(Answer::default())
}
