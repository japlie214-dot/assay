//! memb, spoken to like any other client does: `memb mcp` over standard input and output.
//! Reading a whole pocket goes through `memb export`, one call instead of one per node.

use crate::config::Config;
use crate::files;
use crate::project::quiet;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const LEAST: (u32, u32, u32) = (0, 64, 0);
const PATIENCE: Duration = Duration::from_secs(20);
pub const SILENT: &str = "memb does not answer";
static UNTIL: OnceLock<Instant> = OnceLock::new();

/// For a process that must be done by then, whatever memb does.
pub fn answer_before(until: Instant) {
    let _ = UNTIL.set(until);
}

/// Half of the last second is still good for telling what is known.
pub fn is_too_late() -> bool {
    UNTIL.get().is_some_and(|until| Instant::now() >= *until + Duration::from_millis(500))
}

fn within(patience: Duration) -> Duration {
    UNTIL.get().map_or(patience, |until| patience.min(until.saturating_duration_since(Instant::now())))
}

/// Runs memb for one short answer and ends it when none comes. For commands that print little: nobody
/// reads along.
fn once(command: &mut Command, patience: Duration) -> Result<Output, String> {
    let failed = |e: std::io::Error| format!("memb could not be started: {e}");
    let mut child =
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(failed)?;
    let until = Instant::now() + within(patience);
    while child.try_wait().map_err(failed)?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SILENT.into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    child.wait_with_output().map_err(failed)
}

/// The four forms, in the order in which one may point to the other.
pub const FORMS: [&str; 4] = [
    include_str!("../assets/forms/assay-identity.json"),
    include_str!("../assets/forms/assay-runcard.json"),
    include_str!("../assets/forms/assay-verdict.json"),
    include_str!("../assets/forms/assay-finding.json"),
];

pub fn program() -> PathBuf {
    Config::load().memb.map(PathBuf::from).unwrap_or_else(|| {
        let name = if cfg!(windows) { "memb.exe" } else { "memb" };
        files::user_folder().join(".memberBerries").join("bin").join(name)
    })
}

/// The version found, or one line that says what is missing.
pub fn version() -> Result<String, String> {
    version_within(PATIENCE)
}

fn version_within(patience: Duration) -> Result<String, String> {
    let program = program();
    if !program.is_file() {
        return Err(format!("Assay needs memb, and there is none at {}. Install memb first.", program.display()));
    }
    let out = once(quiet(&program).arg("--version"), patience)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let found = text.trim().strip_prefix("memb ").unwrap_or("").to_owned();
    let parts: Vec<u32> = found.split(['.', '-']).take(3).filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [a, b, c] if (*a, *b, *c) >= LEAST => Ok(found),
        [_, _, _] => Err(format!("Assay needs memb 0.64.0 or later, and this one is {found}. Update memb.")),
        _ => Err("memb did not say its version, so Assay leaves it alone. Run `memb doctor`.".into()),
    }
}

/// Whether the pocket can be used now.
#[derive(Debug, PartialEq)]
pub enum Pocket {
    Open,
    /// Readable; results wait. The text is memb's own.
    ReadOnly(String),
}

pub struct Memb {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
    next: u64,
    patience: Duration,
}

impl Drop for Memb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Memb {
    pub fn start() -> Result<Self, String> {
        Self::start_within(PATIENCE)
    }

    /// For callers that somebody waits for.
    pub fn start_within(patience: Duration) -> Result<Self, String> {
        version_within(patience)?;
        let mut child = quiet(program())
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("memb could not be started: {e}"))?;
        let input = child.stdin.take().ok_or("memb has no input")?;
        let output = child.stdout.take().ok_or("memb has no output")?;
        let (tell, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if tell.send(line).is_err() {
                    break;
                }
            }
        });
        let mut memb = Self { child, input, lines, next: 0, patience };
        memb.ask(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "assay", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        memb.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(memb)
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.input, "{message}")
            .and_then(|()| self.input.flush())
            .map_err(|_| "memb stopped while Assay was talking to it".to_owned())
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let line = self.lines.recv_timeout(within(self.patience)).map_err(|_| SILENT.to_owned())?;
            let Ok(mut reply) = serde_json::from_str::<Value>(&line) else { continue };
            if reply["id"] != id {
                continue;
            }
            if let Some(why) = reply["error"]["message"].as_str() {
                return Err(format!("memb: {why}"));
            }
            return Ok(reply["result"].take());
        }
    }

    /// Calls a tool. A refusal is an error in memb's own words.
    pub fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let reply = self.ask("tools/call", json!({"name": tool, "arguments": arguments}))?;
        let text = reply["content"][0]["text"].as_str().unwrap_or_default();
        if reply["isError"] == true {
            return Err(text.to_owned());
        }
        Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())))
    }

    /// An error when the pocket is off, missing or damaged: the user's choice, or theirs to repair.
    pub fn pocket(&mut self, id: &str) -> Result<Pocket, String> {
        let reply = self.call("list_pockets", json!({"id": id})).map_err(|e| {
            if e.starts_with("no such pocket") {
                format!("memb has no pocket {id}. Run `{}` in the project to make it.", crate::command("init"))
            } else {
                e
            }
        })?;
        let pocket = &reply["pocket"];
        let state = pocket["state"].as_str().unwrap_or("unknown");
        if state != "on" {
            let why = pocket["off_reason"].as_str().unwrap_or("the pocket itself is switched off");
            return Err(format!("the pocket {id} is {state}: {why}"));
        }
        if pocket["mode"] == "read-only" {
            let why = pocket["mode_reason"].as_str().unwrap_or("that pocket is read-only");
            return Ok(Pocket::ReadOnly(why.to_owned()));
        }
        Ok(Pocket::Open)
    }

    /// Makes the forms and the pocket where they are missing. Gives what was made.
    pub fn prepare(&mut self, id: &str, title: &str) -> Result<Vec<String>, String> {
        let mut made = Vec::new();
        let mut names = Vec::new();
        for text in FORMS {
            let form: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
            let name = form["name"].as_str().unwrap_or_default().to_owned();
            if self.call("describe_form", json!({"form": name})).is_err() {
                self.call("define_form", json!({"definition": form}))?;
                made.push(format!("form {name}"));
            }
            names.push(name);
        }
        match self.call("list_pockets", json!({"id": id})) {
            Ok(_) => {
                self.pocket(id)?;
            }
            Err(e) if e.starts_with("no such pocket") => {
                self.call(
                    "create_pocket",
                    json!({"id": id, "title": title, "attach": names,
                           "description": "What this project wants to be, and what each audit found."}),
                )?;
                made.push(format!("pocket {id}"));
            }
            Err(e) => return Err(e),
        }
        Ok(made)
    }

    /// Writes a node and gives its number.
    pub fn remember(&mut self, pocket: &str, mut node: Value) -> Result<u64, String> {
        node["pocket"] = json!(pocket);
        let reply = self.call("remember", node)?;
        reply["node"]["id"].as_u64().ok_or_else(|| "memb gave no number for the new node".into())
    }

    /// Every node of the pocket, after making sure that it may be read.
    pub fn nodes(&mut self, pocket: &str) -> Result<Vec<Node>, String> {
        self.pocket(pocket)?;
        let folder = files::home().join("tmp");
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let file = folder.join(format!("{pocket}-{}-{}.json", std::process::id(), files::now_ms()));
        let out = once(quiet(program()).args(["export", pocket, "--out"]).arg(&file), PATIENCE)?;
        let read = files::read_json::<Value>(&file);
        let _ = std::fs::remove_file(&file);
        let Some(all) = read? else {
            return Err(format!("memb could not read the pocket: {}", String::from_utf8_lossy(&out.stderr).trim()));
        };
        Ok(all["nodes"].as_array().into_iter().flatten().map(Node::from).collect())
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: u64,
    pub form: String,
    pub active: bool,
    pub desc: String,
    pub properties: Value,
    pub updated: u64,
    /// The nodes it points to, by memb's lasting name.
    pub to: Vec<String>,
    pub uid: String,
}

impl From<&Value> for Node {
    fn from(v: &Value) -> Self {
        let text = |name: &str| v[name].as_str().unwrap_or_default().to_owned();
        Self {
            id: v["number"].as_u64().unwrap_or_default(),
            form: text("form"),
            active: v["status"] == "active",
            desc: text("desc"),
            properties: v["properties"].clone(),
            updated: v["updated_at_ms"].as_u64().unwrap_or_default(),
            to: v["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e["to"].as_str()?.to_owned()))
                .collect(),
            uid: text("uid"),
        }
    }
}

impl Node {
    pub fn text(&self, name: &str) -> &str {
        self.properties[name].as_str().unwrap_or_default()
    }
    pub fn list(&self, name: &str) -> Vec<String> {
        self.properties[name].as_array().into_iter().flatten().filter_map(|v| Some(v.as_str()?.to_owned())).collect()
    }
}
