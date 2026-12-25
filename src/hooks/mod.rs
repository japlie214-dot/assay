//! What Claude Code calls. A hook that fails or takes too long leaves a line in `errors.log` and ends
//! well: Assay must never be the reason that work stops. Only the push speaks up, because there
//! silence would look like a pass.

mod gate;
mod record;
mod session;
mod tool;

use crate::files::{ascii_json, note_error};
use crate::memb;
#[cfg(windows)]
use crate::runner;
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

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

/// How long a hook may take. It must be less than its `timeout` in `hooks.json`: there Claude Code ends
/// the process, drops what it wanted to say, and lets the push go on without a word.
fn limit(name: &str) -> Duration {
    Duration::from_secs(match name {
        "ui" => 4,
        // Waits for the audit, and has a limit of its own for that.
        "tool" => tool::LONGEST.as_secs() + 20,
        _ => 8,
    })
}

/// Gives the exit code. The work is done in a thread of its own, so that whatever hangs (memb, git, a
/// lock) cannot hold this one.
pub fn run(name: &str) -> i32 {
    // A git that hangs would keep the output open after this process has ended, and Claude Code waits
    // for that and not for the process.
    #[cfg(windows)]
    runner::keep_own_handles();
    let limit = limit(name);
    // A second earlier, so that a memb that hangs is named as the reason and is not left behind.
    memb::answer_before(Instant::now() + limit.saturating_sub(Duration::from_secs(1)));
    let (tell, said) = channel();
    let hook = name.to_owned();
    std::thread::spawn(move || {
        let _ = tell.send(answer(&hook));
    });
    let result = said.recv_timeout(limit).unwrap_or_else(|e| {
        Err(match e {
            RecvTimeoutError::Timeout => format!("Assay was not ready after {} seconds", limit.as_secs()),
            RecvTimeoutError::Disconnected => "Assay itself failed".into(),
        })
    });
    let answer = result.unwrap_or_else(|why| {
        note_in_time(name, &why);
        if name == "gate" { gate::open_because(&why) } else { Answer::default() }
    });
    if let Some(text) = answer.wake {
        eprintln!("{text}");
        return 2;
    }
    if let Some(value) = answer.json {
        println!("{}", ascii_json(&value));
    }
    0
}

/// What hangs may be the disk or the lock of the log itself.
fn note_in_time(name: &str, why: &str) {
    let (tell, done) = channel();
    let (name, why) = (name.to_owned(), why.to_owned());
    std::thread::spawn(move || {
        note_error(&name, &why);
        let _ = tell.send(());
    });
    let _ = done.recv_timeout(Duration::from_millis(500));
}

fn answer(name: &str) -> Result<Answer, String> {
    let mut text = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut text);
    let Ok(event) = serde_json::from_slice::<Value>(&text).map(Event) else {
        let why = "the event could not be read";
        if name == "gate" && String::from_utf8_lossy(&text).contains("push") {
            return Err(why.into());
        }
        note_error(name, why);
        return Ok(Answer::default());
    };
    match name {
        "session" | "identity-1" | "identity-2" => session::start(name, &event),
        "ui" => session::interface(&event),
        "prompt" => record::prompt(&event),
        "file" => record::file(&event),
        "stop" => record::stop(&event),
        "answers" => record::answers(&event),
        "tool" => tool::after(&event),
        "gate" => gate::before(&event),
        _ => Err(format!("there is no hook {name}")),
    }
}
