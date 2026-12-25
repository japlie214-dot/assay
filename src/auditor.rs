//! The auditor: a Claude Code process of its own that knows nothing of the person's settings,
//! plugins or memories.

use crate::config::Config;
use crate::files;
use crate::sandbox;
use crate::verdict::{Ran, SCHEMA};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub const PROMPT: &str = include_str!("../assets/auditor.md");
/// Always both shells: on Windows there may be only PowerShell, elsewhere only Bash.
const TOOLS: [&str; 6] = ["PowerShell", "Bash", "Read", "Grep", "Glob", "Write"];
const BROWSER: &str = "browser";

pub struct Job<'a> {
    pub message: &'a str,
    pub prompt_file: &'a Path,
    pub work: &'a Path,
    pub temp: &'a Path,
    pub source: &'a Path,
    pub browser: bool,
    pub config: &'a Config,
}

pub enum Trouble {
    /// Claude Code could not do its work at all: sign-in, network, usage limit.
    Broken(String),
    /// It ran and did not finish.
    NoResult(String),
    /// It came to an end and gave no verdict that can be read. That is rare, and a matter of chance.
    NoVerdict(String),
}

#[derive(Default)]
pub struct Report {
    pub verdict: Option<Value>,
    pub trouble: Option<Trouble>,
    pub ran: Vec<Ran>,
    pub used_browser: bool,
    /// It was asked for and did not start.
    pub browser_missing: bool,
    pub wrote: Vec<String>,
    pub cost: f64,
    pub turns: u64,
    /// The largest single request, in tokens.
    pub largest: u64,
    pub transcript: String,
}

/// Where Claude Code is: the setting, the search path, its usual place, the running session's own.
pub fn program(config: &Config) -> Option<PathBuf> {
    if let Some(path) = &config.claude {
        return Some(PathBuf::from(path));
    }
    let name = if cfg!(windows) { "claude.exe" } else { "claude" };
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(name));
    on_path
        .chain([files::user_folder().join(".local").join("bin").join(name)])
        .chain(std::env::var_os("CLAUDE_CODE_EXECPATH").map(PathBuf::from))
        .find(|p| p.is_file())
}

/// The same, or why no audit can be done with it. `assay doctor` asks this too, so that it calls nothing
/// good that an audit refuses.
pub fn startable(config: &Config) -> Result<PathBuf, String> {
    let program = program(config).ok_or("Claude Code was not found. Set `claude` in config.toml to its full path")?;
    if cfg!(windows) && !is_full_exe(&program) {
        return Err(format!("`claude` in config.toml is {}. Set it to the full path of claude.exe", program.display()));
    }
    Ok(program)
}

/// Windows would look for any other name in the copy of the commit first, and a script would lose what
/// follows the first line of a message.
fn is_full_exe(program: &Path) -> bool {
    program.is_absolute() && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

/// The browser that is given to the server: the setting, or what is installed. Nothing where the server
/// finds Google Chrome by itself, or where the person set up a server of their own.
pub fn browser(config: &Config) -> Option<String> {
    if config.browser_path.is_some() || cfg!(windows) || config.browser != Config::default().browser {
        return config.browser_path.clone();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    installed(&std::env::split_paths(&path).collect::<Vec<_>>())
}

fn installed(folders: &[PathBuf]) -> Option<String> {
    // Chromium last: on Ubuntu it is a Snap, which cannot see every folder.
    const KNOWN: [&str; 6] = ["helium", "brave-browser", "microsoft-edge", "vivaldi", "chromium", "chromium-browser"];
    let find = |name: &str| folders.iter().map(|f| f.join(name)).find(|p| p.is_file());
    if find("google-chrome").is_some() {
        return None;
    }
    KNOWN.iter().find_map(|name| find(name)).map(|p| p.to_string_lossy().into_owned())
}

fn arguments(job: &Job) -> Vec<String> {
    let mut args: Vec<String> = vec!["-p".into()];
    let mut tools: Vec<String> = TOOLS.map(String::from).into();
    if job.browser {
        // Not with --safe-mode: that also removes a server given on purpose.
        let path = browser(job.config);
        let path = path.iter().flat_map(|p| ["--executable-path", p]).map(String::from);
        // Chromium cannot make a sandbox of its own inside ours.
        let ours = job.config.browser == Config::default().browser;
        let bare = ours.then(|| "--no-sandbox".to_owned());
        let server: Vec<String> = job.config.browser.iter().cloned().chain(path).chain(bare).collect();
        let mut server = server.iter();
        let command = server.next().cloned().unwrap_or_default();
        let rest: Vec<&String> = server.collect();
        // npx and its like are scripts on Windows, which only cmd can start.
        let (command, rest) = if cfg!(windows) && !command.to_lowercase().ends_with(".exe") {
            ("cmd".to_owned(), [&"/c".to_owned(), &command].into_iter().chain(rest).cloned().collect::<Vec<_>>())
        } else {
            (command, rest.into_iter().cloned().collect())
        };
        args.push("--mcp-config".into());
        args.push(serde_json::json!({"mcpServers": {BROWSER: {"command": command, "args": rest}}}).to_string());
        tools.push(format!("mcp__{BROWSER}"));
    } else {
        args.push("--safe-mode".into());
    }
    args.extend(
        ["--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands", "--system-prompt-file"]
            .map(String::from),
    );
    args.push(job.prompt_file.to_string_lossy().into_owned());
    args.extend(["--tools".into(), TOOLS.join(","), "--allowedTools".into()]);
    args.extend(tools);
    args.extend(["--model".into(), job.config.model.clone(), "--effort".into(), job.config.effort.clone()]);
    args.extend(
        ["--output-format", "stream-json", "--verbose", "--no-session-persistence", "--max-budget-usd"]
            .map(String::from),
    );
    args.push(job.config.max_budget_usd.to_string());
    args.extend(["--max-turns".into(), job.config.max_steps.to_string()]);
    args.push("--json-schema".into());
    // One line: the file is laid out for people.
    args.push(serde_json::from_str::<Value>(SCHEMA).map(|v| v.to_string()).unwrap_or_default());
    args
}

/// Whether a variable of the session must not reach the auditor.
fn is_private(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let sign_in = ["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_GIT_BASH_PATH", "CLAUDE_CONFIG_DIR"]
        .contains(&name.as_str())
        || ["CLAUDE_CODE_USE_", "CLAUDE_CODE_SKIP_", "CLAUDE_CODE_CLIENT_", "CLAUDE_CODE_API_KEY"]
            .iter()
            .any(|p| name.starts_with(p));
    !sign_in
        && (["MEMB_", "ASSAY_", "CLAUDE", "KANBAN_"].iter().any(|p| name.starts_with(p))
            || ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"].contains(&name.as_str()))
}

fn clean(command: &mut Command, temp: &Path, config: &Config) {
    for (name, _) in std::env::vars_os() {
        if is_private(&name.to_string_lossy()) {
            command.env_remove(name);
        }
    }
    for name in ["TEMP", "TMP", "TMPDIR"] {
        command.env(name, temp);
    }
    // Without them memb and Assay use the person's real folders, and an audit of either would, too.
    command.env("MEMB_DATA_DIR", temp.join("memb").join("data")).env("ASSAY_HOME", temp.join("assay"));
    command
        .env("CLAUDE_CODE_AUTO_COMPACT_WINDOW", config.compact_at_tokens.max(100_000).to_string())
        .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PYTHONDONTWRITEBYTECODE", "1");
}

pub fn run(job: &Job) -> Report {
    let mut report = Report::default();
    let program = match startable(job.config) {
        Ok(program) => program,
        Err(why) => {
            report.trouble = Some(Trouble::Broken(why));
            return report;
        }
    };
    let needs = sandbox::Needs { work: job.work, temp: job.temp, source: job.source };
    let mut command = match sandbox::command(&program, job.config, &needs) {
        Ok(command) => command,
        Err(why) => {
            report.trouble = Some(Trouble::Broken(why));
            return report;
        }
    };
    command
        .args(arguments(job))
        .current_dir(job.work)
        // The message holds the whole case. Of a file Claude Code shows a page at a time, and an auditor
        // may stop after the first; an argument may have 32,000 characters on Windows.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    clean(&mut command, job.temp, job.config);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            report.trouble = Some(Trouble::Broken(format!("Claude Code could not be started: {e}")));
            return report;
        }
    };
    if let Some(mut to) = child.stdin.take() {
        let message = job.message.to_owned();
        // In a thread of its own: a program that does not read would hold this one.
        std::thread::spawn(move || {
            let _ = to.write_all(message.as_bytes());
        });
    }
    // Ends everything the auditor started, too: a server it left running keeps the copy locked.
    let family = Family::of(&child, job.temp);
    let (tell, lines) = channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                if tell.send(String::from_utf8_lossy(&line).into_owned()).is_err() {
                    break;
                }
            }
        });
    }
    let complaint = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = err.read_to_end(&mut text);
            String::from_utf8_lossy(&text).trim().to_owned()
        })
    });
    let deadline = Instant::now() + Duration::from_secs(job.config.timeout_minutes.max(1) * 60);
    let mut reader = Reader::default();
    loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                reader.line(&line, &mut report);
                report.transcript.push_str(&line);
                report.transcript.push('\n');
                if reader.ended {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                report.trouble = Some(Trouble::NoResult(format!(
                    "the auditor was still busy after {} minutes",
                    job.config.timeout_minutes
                )));
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if reader.ended {
        // It has said everything; a moment to leave by itself.
        for _ in 0..30 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    drop(family);
    let _ = child.kill();
    let _ = child.wait();
    report.browser_missing = job.browser && !reader.has_browser && !report.used_browser;
    if report.verdict.is_none() && report.trouble.is_none() {
        let said = complaint.and_then(|t| t.join().ok()).unwrap_or_default();
        report.trouble = Some(match reader.failure {
            Some(trouble) => trouble,
            None if reader.started => Trouble::NoVerdict("the auditor stopped without a verdict".into()),
            None => Trouble::Broken(format!("Claude Code gave no answer. {}", files::cut(&said, 300))),
        });
    }
    report
}

/// The text of a tool's answer, which is a string or a list of parts.
fn said(content: &Value) -> String {
    match content.as_str() {
        Some(text) => text.to_owned(),
        None => {
            content.as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n")
        }
    }
}

/// Whether a command that ended with an error did run something. Wrong input on purpose is part of an
/// audit, and a program that refuses it ends with an error; a script goes on after a step that
/// failed. Only when nothing is left but the complaint that something is missing, nothing ran.
fn did_run(text: &str) -> bool {
    const MISSING: [&str; 8] = [
        "is not recognized",
        "command not found",
        "No module named",
        "can't open file",
        "No such file or directory",
        "could not compile",
        "Cannot find path",
        "because it does not exist",
    ];
    let mut rest = text;
    // PowerShell wraps its own complaints in a block that ends with this line.
    while let Some(end) = rest.find("FullyQualifiedErrorId") {
        let block = &rest[..end];
        // What a program writes to its error stream looks the same, and that program did run.
        if block.contains("NotSpecified") && !MISSING.iter().any(|m| block.contains(m)) {
            return true;
        }
        rest = rest[end..].split_once('\n').map_or("", |(_, after)| after);
    }
    rest.lines().any(|l| {
        let l = l.trim();
        !l.is_empty() && !l.starts_with("Exit code") && !MISSING.iter().any(|m| l.contains(m))
    })
}

/// Reads the stream of events.
#[derive(Default)]
struct Reader {
    started: bool,
    ended: bool,
    has_browser: bool,
    failure: Option<Trouble>,
    /// Commands without an answer yet: the call and its place in the list.
    waiting: Vec<(String, usize)>,
}

impl Reader {
    fn line(&mut self, line: &str, report: &mut Report) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "init" => {
                let prefix = format!("mcp__{BROWSER}__");
                self.has_browser = event["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|t| t.as_str().is_some_and(|t| t.starts_with(&prefix)));
            }
            Some("assistant") => {
                let usage = &event["message"]["usage"];
                let tokens = |name: &str| usage[name].as_u64().unwrap_or_default();
                let size =
                    tokens("input_tokens") + tokens("cache_creation_input_tokens") + tokens("cache_read_input_tokens");
                self.started |= size > 0;
                report.largest = report.largest.max(size);
                for part in event["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] == "tool_use" {
                        self.call(part, report);
                    }
                }
            }
            Some("user") => {
                for part in event["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] != "tool_result" {
                        continue;
                    }
                    let id = part["tool_use_id"].as_str().unwrap_or_default();
                    if let Some(at) = self.waiting.iter().position(|(w, _)| w == id) {
                        let (_, place) = self.waiting.swap_remove(at);
                        report.ran[place].ok = part["is_error"] != true || did_run(&said(&part["content"]));
                    }
                }
            }
            Some("result") => {
                self.ended = true;
                report.cost = event["total_cost_usd"].as_f64().unwrap_or_default();
                report.turns = event["num_turns"].as_u64().unwrap_or_default();
                if event["structured_output"].is_object() && event["is_error"] != true {
                    report.verdict = Some(event["structured_output"].clone());
                    return;
                }
                let kind = event["subtype"].as_str().unwrap_or("unknown");
                let said = event["result"].as_str().unwrap_or_default();
                self.failure = Some(match kind {
                    "error_max_turns" => Trouble::NoResult("the auditor used all its steps".into()),
                    "error_max_budget_usd" => {
                        Trouble::NoResult("the auditor reached the most one audit may cost".into())
                    }
                    "error_max_structured_output_retries" => {
                        Trouble::NoVerdict("the auditor gave no verdict in the right form".into())
                    }
                    // The service refused: sign-in, usage limit, network.
                    _ if event["is_error"] == true => Trouble::Broken(format!(
                        "Claude Code reported: {}",
                        files::cut(if said.is_empty() { kind } else { said }, 300)
                    )),
                    _ => Trouble::NoVerdict("the auditor ended without a verdict".into()),
                });
            }
            _ => {}
        }
    }

    fn call(&mut self, part: &Value, report: &mut Report) {
        let input = &part["input"];
        match part["name"].as_str().unwrap_or_default() {
            "PowerShell" | "Bash" => {
                self.waiting.push((part["id"].as_str().unwrap_or_default().to_owned(), report.ran.len()));
                report.ran.push(Ran { command: input["command"].as_str().unwrap_or_default().to_owned(), ok: false });
            }
            "Write" => report.wrote.push(input["file_path"].as_str().unwrap_or_default().to_owned()),
            name if name.starts_with("mcp__") => report.used_browser = true,
            _ => {}
        }
    }
}

/// A Windows job: when it is dropped, every process in it ends.
#[cfg(windows)]
struct Family(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Family {
    fn of(child: &std::process::Child, _: &Path) -> Self {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: plain calls with a zeroed structure of the size that is passed, and a live handle.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            AssignProcessToJobObject(job, child.as_raw_handle());
            Self(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Family {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Everything that was started with the auditor's own `ASSAY_HOME`, which no other process has. Claude
/// Code gives each command a session of its own, so neither a process group nor the parent tells who
/// belongs to it: a server in the background has lost both.
#[cfg(not(windows))]
struct Family(Vec<u8>);

#[cfg(not(windows))]
impl Family {
    fn of(_: &std::process::Child, temp: &Path) -> Self {
        Self(format!("ASSAY_HOME={}", temp.join("assay").display()).into_bytes())
    }

    fn members(&self) -> Vec<libc::pid_t> {
        let is_member = |pid: &libc::pid_t| {
            std::fs::read(format!("/proc/{pid}/environ"))
                .is_ok_and(|all| all.split(|b| *b == 0).any(|one| one == self.0.as_slice()))
        };
        let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        all.filter_map(|e| e.file_name().to_str()?.parse().ok()).filter(is_member).collect()
    }
}

#[cfg(not(windows))]
impl Drop for Family {
    fn drop(&mut self) {
        // Again, for what one of them started in the meantime.
        for _ in 0..20 {
            let members = self.members();
            if members.is_empty() {
                return;
            }
            for pid in members {
                // SAFETY: a plain call; a process that has just ended is no harm.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(browser: bool) -> Vec<String> {
        let config = Config::default();
        let here = Path::new("x");
        arguments(&Job {
            message: "go",
            prompt_file: here,
            work: here,
            temp: here,
            source: here,
            browser,
            config: &config,
        })
    }

    #[cfg(windows)]
    #[test]
    fn only_a_full_path_to_an_exe_is_started() {
        for good in ["C:\\Users\\me\\.local\\bin\\claude.exe", "D:/tools/Claude.EXE"] {
            assert!(is_full_exe(Path::new(good)), "{good}");
        }
        for wrong in
            ["claude", "claude.exe", "bin\\claude.exe", "C:claude.exe", "C:\\npm\\claude.cmd", "C:\\npm\\claude"]
        {
            assert!(!is_full_exe(Path::new(wrong)), "{wrong}");
        }
    }

    #[test]
    fn safe_mode_goes_with_a_browser_never() {
        let plain = job(false);
        assert!(plain.iter().any(|a| a == "--safe-mode") && !plain.iter().any(|a| a == "--mcp-config"));
        let browser = job(true);
        assert!(!browser.iter().any(|a| a == "--safe-mode") && browser.iter().any(|a| a == "--mcp-config"));
        assert!(browser.iter().any(|a| a == "mcp__browser"));
        for args in [plain, browser] {
            for flag in
                ["--strict-mcp-config", "--setting-sources", "--disable-slash-commands", "--no-session-persistence"]
            {
                assert!(args.iter().any(|a| a == flag), "{flag}");
            }
        }
    }

    #[test]
    fn another_browser_is_given_to_the_server() {
        let here = Path::new("x");
        let config: Config = toml::from_str("browser_path = '/usr/bin/helium'").unwrap();
        let args = arguments(&Job {
            message: "go",
            prompt_file: here,
            work: here,
            temp: here,
            source: here,
            browser: true,
            config: &config,
        });
        assert!(args.iter().any(|a| a.contains(r#""--isolated","--executable-path","/usr/bin/helium""#)), "{args:?}");
        // A server of the person's own gets nothing that they did not ask for.
        let own: Config = toml::from_str("browser = ['other']").unwrap();
        assert_eq!(browser(&own), None);
    }

    #[test]
    fn a_browser_is_found_where_there_is_no_chrome() {
        let dir = std::env::temp_dir().join(format!("assay-browser-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folders = [dir.join("nowhere"), dir.clone()];
        assert_eq!(installed(&folders), None);
        for name in ["chromium", "helium"] {
            std::fs::write(dir.join(name), "").unwrap();
            assert_eq!(installed(&folders).as_deref(), dir.join(name).to_str());
        }
        std::fs::write(dir.join("google-chrome"), "").unwrap();
        assert_eq!(installed(&folders), None);
        assert!(files::remove_folder(&dir));
    }

    #[test]
    fn the_session_stays_outside() {
        for name in
            ["MEMB_DATA_DIR", "ASSAY_HOME", "CLAUDE_PLUGIN_ROOT", "CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "GIT_DIR"]
        {
            assert!(is_private(name), "{name}");
        }
        for name in
            ["PATH", "USERPROFILE", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR", "HTTPS_PROXY"]
        {
            assert!(!is_private(name), "{name}");
        }
    }

    #[test]
    fn a_refused_input_is_a_run_and_a_missing_program_is_not() {
        // From real audits.
        assert!(did_run(
            "Exit code 255\nNo entries yet. Add one with: tally add 12.50 food\nrc=0\nAdded EUR 12.50 for food."
        ));
        assert!(did_run("Exit code 1\n'abc' is not an amount. Write it like 12.50."));
        let block = "Exit code 1\nSet-Location : Cannot find path \n'C:\\work\\work' \nbecause it does not exist.\nAt line:1 char:587\n+ CategoryInfo : ObjectNotFound\n    + FullyQualifiedErrorId : PathNotFound\n";
        assert!(did_run(&format!("{block}18 passed in 0.10s\nKeyError 'pear'")));
        assert!(did_run(
            "Exit code 2\npython : .....\nAt line:2 char:1\n+ CategoryInfo : NotSpecified: (.....:String)\n+ FullyQualifiedErrorId : NativeCommandError"
        ));
        for text in [
            "Exit code 1",
            "",
            block,
            "Exit code 1\nbash: tool: command not found",
            "Exit code 1\nC:\\python.exe: No module named tally",
        ] {
            assert!(!did_run(text), "{text}");
        }
        assert_eq!(said(&serde_json::json!([{"type": "text", "text": "a"}])), "a");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_auditor_left_running_ends_with_it() {
        let temp = std::env::temp_dir().join(format!("assay-family-{}", std::process::id()));
        let start = |home: &Path| {
            // The shell leaves at once, and what it started has another session and another parent.
            let mut shell = Command::new("sh");
            shell.args(["-c", "setsid sleep 60 >/dev/null 2>&1 &"]).env("ASSAY_HOME", home.join("assay"));
            let mut shell = shell.spawn().unwrap();
            shell.wait().unwrap();
            (Family::of(&shell, home), shell)
        };
        let (ours, _a) = start(&temp);
        let (other, _b) = start(&temp.with_extension("2"));
        let begun = |f: &Family| {
            (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(20));
                !f.members().is_empty()
            })
        };
        assert!(begun(&ours) && begun(&other));
        let again = Family(ours.0.clone());
        drop(ours);
        assert!(again.members().is_empty());
        assert_eq!(other.members().len(), 1, "somebody else's goes on");
    }

    /// Lines as Claude Code 2.1.357 wrote them, shortened.
    #[test]
    fn the_stream_is_read() {
        let mut report = Report::default();
        let mut reader = Reader::default();
        for line in include_str!("../tests/fixtures/stream.jsonl").lines() {
            reader.line(line, &mut report);
        }
        assert!(reader.ended && reader.started);
        assert_eq!(report.verdict.as_ref().unwrap()["result"], "fail");
        assert_eq!(report.ran.len(), 1);
        assert!(report.ran[0].ok && report.ran[0].command.starts_with("Set-Content"));
        assert!(report.largest > 8000 && report.cost > 0.002);
    }
}
