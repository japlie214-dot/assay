//! What the auditor cannot reach. An instruction does not hold a mistake back: one auditor removed a
//! person's whole project folder while it tidied up after a test.
//!
//! On Linux `bwrap` (Bubblewrap) puts a layer over the person's own folder. The auditor sees everything
//! in it and may change or remove it, but only the layer changes, and that is gone when the audit ends.
//! Really written are the copy of the commit, the audit's temporary folder, Claude Code's sign-in (it is
//! renewed at times, and a renewal that is lost would sign the person out) and `shared_folders`.
//! Everything else is read-only, `/tmp` and `/run` are empty, and no process outside can be ended.
//!
//! On Windows the auditor runs at a level that can read everything and change nothing, except in the same
//! few folders (`sandbox_windows.rs`).

use crate::config::Config;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folders of one audit, and what it needs to see.
#[cfg_attr(windows, allow(dead_code))]
pub struct Needs<'a> {
    pub work: &'a Path,
    pub temp: &'a Path,
    /// Where the copy of the commit has its stored commits from.
    pub source: &'a Path,
}

/// For the auditor, after its instructions.
pub const NOTE: &str = if cfg!(windows) {
    "
## Your surroundings
You run in a sandbox. You can read everything, but Windows lets you write only in this folder, in TEMP, and in `.assay\\build` and `.assay\\cache` in the home folder. One other place is really open, `AppData\\LocalLow` in the home folder: it holds the person's own data, so never change or remove anything there that you did not make. Everywhere else, the registry too, \"Access is denied\" comes from the sandbox: do not try to get around it. When software that you test writes into the home folder or AppData, set USERPROFILE, APPDATA and LOCALAPPDATA to a folder in TEMP for that program. Windows that you open are on a desktop that nobody sees, and there is no clipboard. What fails only because of that is not a finding: name it under what you did not check.
"
} else {
    "
## Your surroundings
You run in a sandbox. The home folder looks real, but what you change there is thrown away after the audit; it is kept in memory, so put large files in this folder or in TEMP. /tmp starts empty, the system is read-only, and the person's screen, keyring and other processes are out of reach. What fails only because of that is not a finding: name it under what you did not check.
"
};

/// Whether an auditor that may write there could change what Assay knows. Builds and downloads may be lost.
fn holds_records(own: &Path, path: &Path) -> bool {
    let spare = ["build", "cache"].iter().any(|name| path.starts_with(own.join(name)));
    own.starts_with(path) || (path.starts_with(own) && !spare)
}

/// The folders of `shared_folders`. One that holds the person's own folder would undo everything.
fn shared(config: &Config, home: &Path) -> Result<Vec<PathBuf>, String> {
    let one = |text: &String| {
        let path = match text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\").filter(|_| cfg!(windows))) {
            Some(rest) => home.join(rest),
            None => PathBuf::from(text),
        };
        let say = |why: &str| format!("`shared_folders` in config.toml names {text}, {why}");
        if !path.is_absolute() {
            return Err(say("which is not a full path. Begin it with ~/ or write the full path"));
        }
        let path = path.canonicalize().ok().filter(|p| p.is_dir());
        let path = path.ok_or_else(|| say("but there is no such folder. Make it, or remove the name"))?;
        if home.canonicalize().is_ok_and(|home| home.starts_with(&path)) {
            return Err(say("which holds your own home folder. Name a folder that may be lost"));
        }
        if crate::files::home().canonicalize().is_ok_and(|own| holds_records(&own, &path)) {
            return Err(say("which holds what Assay keeps. Name a folder that may be lost"));
        }
        Ok(path)
    };
    config.shared_folders.iter().map(one).collect()
}

#[cfg(windows)]
#[path = "sandbox_windows.rs"]
mod system;

/// Assay's own words for the process that makes the sandbox; `None` for every other command.
#[cfg(windows)]
pub use system::inner;

#[cfg(not(windows))]
pub fn inner(_: &[&str]) -> Option<i32> {
    None
}

#[cfg(not(windows))]
mod system {
    use super::*;
    use crate::files;
    use std::ffi::OsString;

    /// Only a sandbox has it: elsewhere nobody but root can write in `/run`. Assay's own tests run in its
    /// audits, where a second sandbox inside the first is not possible and not needed.
    const MARK: &str = "/run/assay-sandbox";

    /// Ways to the person's desktop, keys and terminal.
    const DOORS: [&str; 8] = [
        "DBUS_SESSION_BUS_ADDRESS",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "SSH_AUTH_SOCK",
        "GPG_AGENT_INFO",
        "TMUX",
        "ICEAUTHORITY",
    ];

    #[derive(Default)]
    struct Words(Vec<OsString>);

    impl Words {
        fn plain(&mut self, words: &[&str]) {
            self.0.extend(words.iter().map(OsString::from));
        }

        fn mount(&mut self, how: &str, path: &Path) {
            self.0.extend([how.into(), path.into(), path.into()]);
        }

        fn layer(&mut self, path: &Path) {
            self.0.extend(["--overlay-src".into(), path.into(), "--tmp-overlay".into(), path.into()]);
        }
    }

    fn real(path: &Path) -> Result<PathBuf, String> {
        path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))
    }

    fn words(config: &Config, needs: Option<&Needs>) -> Result<Words, String> {
        let home = real(&files::user_folder())?;
        if home.parent().is_none() {
            return Err("the home folder is /, which cannot be protected".into());
        }
        let mut words = Words::default();
        words.plain(&["--unshare-pid", "--unshare-ipc", "--new-session", "--die-with-parent", "--cap-drop", "ALL"]);
        words.plain(&["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]);
        words.plain(&["--perms", "1777", "--tmpfs", "/tmp", "--perms", "1777", "--dir", "/tmp/.X11-unix"]);
        words.plain(&["--perms", "1777", "--tmpfs", "/var/tmp", "--tmpfs", "/run", "--dir", MARK]);
        // Names of computers are looked up through these.
        for name in ["/run/systemd/resolve", "/run/NetworkManager", "/run/resolvconf"] {
            words.mount("--ro-bind-try", Path::new(name));
        }
        // Answers whether a program may do something, and is asked by writing: without it a private D-Bus
        // starts nothing on Ubuntu, and so no window manager does.
        words.mount("--bind-try", Path::new("/sys/kernel/security/apparmor/.access"));
        if let Some(own) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| Path::new(d).starts_with("/run")) {
            words.plain(&["--perms", "0700", "--dir"]);
            words.0.push(own);
        }
        words.layer(&home);
        let claude = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
        let claude = claude.unwrap_or_else(|| home.join(".claude"));
        if let Ok(claude) = real(&claude) {
            if !claude.starts_with(&home) {
                words.layer(&claude);
            }
            if let Ok(sign_in) = real(&claude.join(".credentials.json")) {
                words.mount("--bind", &sign_in);
            }
        }
        // These may lie in a place that is empty in there.
        let programs = crate::auditor::program(config).into_iter().chain(config.browser_path.iter().map(PathBuf::from));
        for path in programs.filter_map(|p| p.canonicalize().ok()) {
            words.mount("--ro-bind", &path);
        }
        if let Some(needs) = needs {
            words.mount("--ro-bind", &real(needs.source)?);
        }
        for path in shared(config, &home)? {
            words.mount("--bind", &path);
        }
        if let Some(needs) = needs {
            let work = real(needs.work)?;
            if let Some(dir) = work.parent() {
                words.mount("--ro-bind", dir);
            }
            words.mount("--bind", &work);
            words.mount("--bind", &real(needs.temp)?);
        }
        for name in DOORS {
            words.plain(&["--unsetenv", name]);
        }
        words.plain(&["--"]);
        Ok(words)
    }

    /// Tries it: a file that is written into the person's own folder in there must not be found outside.
    fn try_it(config: &Config, needs: Option<&Needs>) -> Result<String, String> {
        if Path::new(MARK).is_dir() {
            return Ok("already in the sandbox of an audit".into());
        }
        let probe = files::user_folder().join(format!(".assay-probe-{}-{}", std::process::id(), files::now_ms()));
        let mut command = Command::new("bwrap");
        command.args(words(config, needs)?.0).args(["sh", "-c", "echo x > \"$1\"", "sh"]).arg(&probe);
        let done = command.stdin(std::process::Stdio::null()).output().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "The sandbox that protects your files from the auditor is missing. Install Bubblewrap 0.11 or newer, for instance with `sudo apt install bubblewrap`".to_owned(),
            _ => format!("the sandbox that protects your files from the auditor could not be started: {e}"),
        })?;
        if probe.exists() {
            let _ = std::fs::remove_file(&probe);
            return Err("the sandbox does not protect your files, so the auditor was not started".into());
        }
        if !done.status.success() {
            let said = String::from_utf8_lossy(&done.stderr);
            let said = files::cut(said.trim(), 300);
            return Err(if said.contains("overlay") && said.to_lowercase().contains("unknown option") {
                "The sandbox that protects your files from the auditor needs Bubblewrap 0.11 or newer, and `bwrap --version` shows an older one. Update the package `bubblewrap`".into()
            } else {
                format!(
                    "the sandbox that protects your files from the auditor does not work here. `bwrap` says: {said}"
                )
            });
        }
        Ok("the auditor cannot change your files".into())
    }

    pub fn check(config: &Config) -> Result<String, String> {
        try_it(config, None)
    }

    pub fn command(program: &Path, config: &Config, needs: &Needs) -> Result<Command, String> {
        try_it(config, Some(needs))?;
        if Path::new(MARK).is_dir() {
            return Ok(Command::new(program));
        }
        let mut command = Command::new("bwrap");
        command.args(words(config, Some(needs))?.0).arg(program);
        Ok(command)
    }
}

/// Whether the sandbox works here, tried for real.
pub fn check(config: &Config) -> Result<String, String> {
    system::check(config)
}

/// The program, to be started in the sandbox. Where that does not work it is not started at all.
pub fn command(program: &Path, config: &Config, needs: &Needs) -> Result<Command, String> {
    system::command(program, config, needs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_assay_keeps_is_not_shared() {
        let own = Path::new("/home/me/.assay");
        for (path, expected) in [
            ("/home/me/.assay", true),
            ("/home/me", true),
            ("/home/me/.assay/projects", true),
            ("/home/me/.assay/audits/1", true),
            ("/home/me/.assay/build", false),
            ("/home/me/.assay/build/mine", false),
            ("/home/me/.assay-other", false),
            ("/home/me/builds", false),
        ] {
            assert_eq!(holds_records(own, Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn a_shared_folder_never_holds_the_home_folder() {
        let dir = std::env::temp_dir().join(format!("assay-shared-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("home").join("build")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let home = dir.join("home");
        let ask = |text: &str| shared(&Config { shared_folders: vec![text.into()], ..Config::default() }, &home);
        assert_eq!(ask("~/build").unwrap(), [home.join("build")]);
        let root = if cfg!(windows) { "C:/" } else { "/" };
        for wrong in [root, "~/", "~/build/..", "build", "~/nowhere", dir.to_str().unwrap(), home.to_str().unwrap()] {
            assert!(ask(wrong).is_err(), "{wrong}");
        }
        assert!(crate::files::remove_folder(&dir));
    }
}
