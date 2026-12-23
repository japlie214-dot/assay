//! What Claude Code calls. A hook that fails says nothing to the agent and leaves a line in
//! `errors.log`: Assay must never be the reason that work stops.

mod gate;
mod record;
mod session;
mod tool;

use crate::files::{ascii_json, note_error};
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;

/// The event as Claude Code describes it.
pub struct Event(Value);

impl Event {
    fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or_default()
    }
    fn input(&self, name: &str) -> &str {
        self.0["tool_input"][name].as_str().unwrap_or_default()
    }
    fn folder(&self) -> PathBuf {
        match self.text("cwd") {
            "" => std::env::current_dir().unwrap_or_default(),
            cwd => PathBuf::from(cwd),
        }
    }
}

/// What a hook answers.
#[derive(Default)]
pub struct Answer {
    pub json: Option<Value>,
    /// Wakes the agent with this text.
    pub wake: Option<String>,
}

impl Answer {
    fn json(value: Value) -> Self {
        Self { json: Some(value), wake: None }
    }
}

/// Gives the exit code.
pub fn run(name: &str) -> i32 {
    let mut text = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut text);
    let Ok(event) = serde_json::from_slice::<Value>(&text).map(Event) else {
        note_error(name, "the event could not be read");
        return 0;
    };
    let answer = match name {
        "session" | "identity-1" | "identity-2" => session::start(name, &event),
        "ui" => session::interface(&event),
        "prompt" => record::prompt(&event),
        "file" => record::file(&event),
        "stop" => record::stop(&event),
        "tool" => tool::after(&event),
        "gate" => std::panic::catch_unwind(|| gate::before(&event))
            .unwrap_or_else(|_| Err("Assay itself failed".into()))
            .or_else(|why| Ok(gate::open_because(&why))),
        _ => Err(format!("there is no hook {name}")),
    };
    match answer {
        Ok(Answer { wake: Some(text), .. }) => {
            eprintln!("{text}");
            2
        }
        Ok(Answer { json: Some(value), .. }) => {
            println!("{}", ascii_json(&value));
            0
        }
        Ok(_) => 0,
        Err(why) => {
            note_error(name, &why);
            0
        }
    }
}
