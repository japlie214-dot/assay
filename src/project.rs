//! Which project a folder belongs to, and what git knows about it.
//!
//! The hooks run on every tool call, so the everyday questions (which project, which commit) are
//! answered by reading files in `.git`. Git itself is started only when something has changed.

use crate::files::{self, Lock};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// memb allows 32 characters for a pocket and `assay-` takes six.
const NAME_MAX: usize = 26;

/// One working copy of a repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Repo {
    pub top: PathBuf,
    pub git_dir: PathBuf,
    /// The same for every working copy of the repository.
    pub common_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub name: String,
    pub enabled: bool,
    #[serde(default)]
    pub root_commit: String,
    /// The `.git` folders seen for it.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub repo: Repo,
}

/// A path in one spelling, to compare it. Windows knows several for the same folder: large and small
/// letters, both slashes, and short names (`RUNNER~1`).
pub fn plain(path: &Path) -> String {
    let text = real(path);
    if cfg!(windows) { text.to_lowercase() } else { text }
}

/// The path as the disk has it, with forward slashes. Of a file that does not exist yet, the folders
/// that do.
fn real(path: &Path) -> String {
    // Windows takes `x/..` away before it looks; elsewhere `x` must be there.
    let tidied;
    let path = if cfg!(windows) || path.exists() {
        path
    } else {
        tidied = tidy(path);
        &tidied
    };
    let mut missing = Vec::new();
    let mut at = path;
    let mut found = loop {
        if let Ok(real) = fs::canonicalize(at) {
            break real;
        }
        match (at.parent(), at.file_name()) {
            (Some(up), Some(name)) if !up.as_os_str().is_empty() => {
                missing.push(name);
                at = up;
            }
            _ => break at.to_path_buf(),
        }
    };
    found.extend(missing.iter().rev());
    let text = found.to_string_lossy().replace('\\', "/");
    let text = match text.strip_prefix("//?/UNC/") {
        Some(share) => format!("//{share}"),
        None => text.strip_prefix("//?/").unwrap_or(&text).to_owned(),
    };
    text.trim_end_matches('/').to_owned()
}

/// Where a file lies inside a folder, in its own letters.
pub fn inside(folder: &Path, file: &Path) -> Option<String> {
    let (folder, file) = (real(folder) + "/", real(file));
    let start = file.get(..folder.len())?;
    let same = if cfg!(windows) { start.to_lowercase() == folder.to_lowercase() } else { start == folder };
    same.then(|| file[folder.len()..].to_owned())
}

impl Repo {
    pub fn find(folder: &Path) -> Option<Self> {
        let folder = std::path::absolute(folder).ok()?;
        folder.ancestors().find_map(|top| {
            let dot = top.join(".git");
            let git_dir = if dot.is_dir() {
                dot
            } else {
                let text = fs::read_to_string(&dot).ok()?;
                top.join(text.strip_prefix("gitdir:")?.trim())
            };
            git_dir.join("HEAD").exists().then(|| {
                let common_dir = fs::read_to_string(git_dir.join("commondir"))
                    .map(|t| tidy(&git_dir.join(t.trim())))
                    .unwrap_or_else(|_| git_dir.clone());
                Self { top: top.to_path_buf(), git_dir, common_dir }
            })
        })
    }

    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        git(&self.top, args)
    }

    /// The branch, or nothing when a commit is checked out by itself.
    pub fn branch(&self) -> Option<String> {
        let head = fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        Some(head.trim().strip_prefix("ref: refs/heads/")?.to_owned())
    }

    /// The current commit. `None` in a repository without commits.
    pub fn head(&self) -> Option<String> {
        let head = fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        let head = head.trim();
        let Some(name) = head.strip_prefix("ref: ") else {
            return is_commit(head).then(|| head.to_owned());
        };
        for dir in [&self.git_dir, &self.common_dir] {
            if let Ok(text) = fs::read_to_string(dir.join(name))
                && is_commit(text.trim())
            {
                return Some(text.trim().to_owned());
            }
        }
        let packed = fs::read_to_string(self.common_dir.join("packed-refs")).unwrap_or_default();
        packed
            .lines()
            .find_map(|l| l.strip_suffix(name)?.strip_suffix(' ').map(str::to_owned))
            // Newer ways of storing branches: ask git.
            .or_else(|| self.common_dir.join("reftable").exists().then(|| self.git(&["rev-parse", "HEAD"]).ok())?)
    }

    /// In the middle of a rebase the current commit is not a finished one.
    pub fn is_rebasing(&self) -> bool {
        ["rebase-merge", "rebase-apply"].iter().any(|d| self.git_dir.join(d).exists())
    }

    pub fn commit(&self, name: &str) -> Result<String, String> {
        let spec = format!("{name}^{{commit}}");
        self.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", &spec])
            .map_err(|_| format!("{name} is not a commit in this repository"))
    }

    pub fn is_ancestor(&self, old: &str, new: &str) -> bool {
        old == new || self.git(&["merge-base", "--is-ancestor", old, new]).is_ok()
    }

    pub fn subject(&self, commit: &str) -> String {
        self.git(&["log", "-1", "--format=%s", commit]).unwrap_or_default()
    }
}

/// Resolves `..` in a path without asking the disk.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Runs git in `folder`; the error is what git said.
pub fn git(folder: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = quiet("git");
    command.current_dir(folder).args(args).stdin(Stdio::null());
    command.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0");
    // Set while git itself runs a hook; they would point this call at another repository.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        command.env_remove(name);
    }
    let out = command.output().map_err(|e| format!("git could not be started: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// A command that opens no window.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
}

// ---- the list of projects

fn list_path() -> PathBuf {
    files::home().join("projects.json")
}

pub fn list() -> Result<Vec<Entry>, String> {
    Ok(files::read_json(&list_path())?.unwrap_or_default())
}

fn change_list<T>(change: impl FnOnce(&mut Vec<Entry>) -> T) -> Result<T, String> {
    let _lock = Lock::wait(&files::home().join("projects.lock"))?;
    let mut all = list()?;
    let out = change(&mut all);
    files::write_json(&list_path(), &all)?;
    Ok(out)
}

impl Project {
    /// The switched-on project of a folder, without starting git.
    pub fn of(folder: &Path) -> Result<Option<Self>, String> {
        let list = list()?;
        if list.is_empty() {
            return Ok(None);
        }
        let Some(repo) = Repo::find(folder) else { return Ok(None) };
        let key = plain(&repo.common_dir);
        Ok(list
            .into_iter()
            .find(|e| e.folders.contains(&key))
            .filter(|e| e.enabled)
            .map(|e| Self { name: e.name, repo }))
    }

    /// The same, and a repository that was moved or cloned again is recognised by its first commit.
    pub fn of_or_moved(folder: &Path) -> Result<Option<Self>, String> {
        if let Some(found) = Self::of(folder)? {
            return Ok(Some(found));
        }
        let list = list()?;
        let Some(repo) = Repo::find(folder).filter(|_| !list.is_empty()) else { return Ok(None) };
        let key = plain(&repo.common_dir);
        if list.iter().any(|e| e.folders.contains(&key)) {
            return Ok(None); // switched off
        }
        let root = first_commit(&repo);
        if root.is_empty() || !list.iter().any(|e| e.enabled && e.root_commit == root) {
            return Ok(None);
        }
        change_list(|all| {
            if let Some(entry) = all.iter_mut().find(|e| e.root_commit == root) {
                entry.folders.push(key);
            }
        })?;
        Self::of(folder)
    }

    pub fn dir(&self) -> PathBuf {
        dir_of(&self.name)
    }

    pub fn pocket(&self) -> String {
        format!("assay-{}", self.name)
    }

    /// Switches a repository on. Gives the name it already has, or a new one.
    pub fn switch_on(repo: Repo, wanted: Option<&str>) -> Result<Self, String> {
        let key = plain(&repo.common_dir);
        let root = first_commit(&repo);
        let name = change_list(|all| {
            let known = all
                .iter()
                .position(|e| e.folders.contains(&key))
                .or_else(|| all.iter().position(|e| !root.is_empty() && e.root_commit == root));
            if let Some(at) = known {
                let entry = &mut all[at];
                entry.enabled = true;
                if entry.root_commit.is_empty() {
                    entry.root_commit = root;
                }
                if !entry.folders.contains(&key) {
                    entry.folders.push(key);
                }
                return entry.name.clone();
            }
            let folder = if repo.common_dir.ends_with(".git") {
                repo.common_dir.parent().unwrap_or(&repo.top)
            } else {
                &repo.common_dir
            };
            let plain_name = slug(wanted.unwrap_or(&folder.file_name().unwrap_or_default().to_string_lossy()));
            let mut name = plain_name.clone();
            for n in 2.. {
                if !all.iter().any(|e| e.name == name) {
                    break;
                }
                name = format!("{}-{n}", &plain_name[..plain_name.len().min(NAME_MAX - 4)]);
            }
            all.push(Entry { name: name.clone(), enabled: true, root_commit: root, folders: vec![key] });
            name
        })?;
        Ok(Self { name, repo })
    }

    pub fn switch_off(&self) -> Result<(), String> {
        change_list(|all| {
            if let Some(entry) = all.iter_mut().find(|e| e.name == self.name) {
                entry.enabled = false;
            }
        })
    }
}

pub fn dir_of(name: &str) -> PathBuf {
    files::home().join("projects").join(name)
}

fn first_commit(repo: &Repo) -> String {
    let all = repo.git(&["rev-list", "--max-parents=0", "HEAD"]).unwrap_or_default();
    all.lines().last().unwrap_or_default().to_owned()
}

/// A name memb accepts: a to z, 0 to 9 and `-`.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.truncate(NAME_MAX);
    let out = out.trim_end_matches('-');
    if out.is_empty() { "project".into() } else { out.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_memb() {
        assert_eq!(slug("Board Notes"), "board-notes");
        assert_eq!(slug("memberBerries"), "memberberries");
        assert_eq!(slug("--É?"), "project");
        assert!(slug(&"a b".repeat(40)).len() <= NAME_MAX);
    }

    #[test]
    fn one_folder_has_one_name() {
        let dir = std::env::temp_dir().join(format!("assay-names-{}", std::process::id()));
        fs::create_dir_all(dir.join("Sub Folder")).unwrap();
        let sub = dir.join("Sub Folder");
        assert_eq!(plain(&sub), plain(&dir.join("x").join("..").join("Sub Folder").join(".")));
        assert_eq!(inside(&dir, &sub.join("New").join("A.txt")).as_deref(), Some("Sub Folder/New/A.txt"));
        assert_eq!(inside(&sub, &dir.join("Sub Folder 2").join("a")), None);
        if cfg!(windows) {
            assert_eq!(plain(&sub), plain(Path::new(&sub.to_string_lossy().to_uppercase())));
            // Where the disk makes short names, they are the same folder too.
            let short = dir.join("SUBFOL~1");
            if short.exists() {
                assert_eq!(plain(&sub), plain(&short));
            }
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn head_is_read_from_files_in_every_form() {
        let dir = std::env::temp_dir().join(format!("assay-head-{}", std::process::id()));
        let _ = files::remove_folder(&dir);
        fs::create_dir_all(dir.join("main/sub")).unwrap();
        let top = dir.join("main");
        let run = |args: &[&str]| git(&top, args).unwrap();
        run(&["init", "-q", "-b", "main"]);
        assert_eq!(Repo::find(&top).unwrap().head(), None);
        let commit = |text: &str| {
            fs::write(top.join("a"), text).unwrap();
            run(&["add", "-A"]);
            run(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", text]);
            run(&["rev-parse", "HEAD"])
        };
        let one = commit("one");
        let repo = Repo::find(&top.join("sub")).unwrap();
        assert_eq!((repo.head(), repo.branch()), (Some(one.clone()), Some("main".into())));
        run(&["pack-refs", "--all"]);
        assert_eq!(repo.head(), Some(one.clone()));
        run(&["checkout", "-q", "--detach"]);
        assert_eq!((repo.head(), repo.branch()), (Some(one.clone()), None));
        // A second working copy has its own commit and shares the repository.
        run(&["worktree", "add", "-q", "-b", "side", "../side"]);
        let side = Repo::find(&dir.join("side")).unwrap();
        assert_eq!((side.head(), side.branch()), (Some(one), Some("side".into())));
        assert_eq!(plain(&side.common_dir), plain(&repo.common_dir));
        assert!(files::remove_folder(&dir));
    }
}
