//! The sandbox on Windows. Every file has a level, and a program at the level "low" may read what is
//! above it but not change it: Windows itself refuses, whatever rights the person has. The auditor runs
//! at that level, and only the folders it needs are marked as low.
//!
//! A program cannot start another one at a lower level, but it can lower itself, and what it then starts
//! is as low. So Assay starts itself once more (`assay in-sandbox <program> ...`), and that process does it.

use super::{Needs, shared};
use crate::config::Config;
use crate::{files, project};
use std::ffi::{OsStr, OsString};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, LUID, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, AdjustTokenPrivileges, GetSecurityDescriptorSacl, GetSidSubAuthority, GetTokenInformation,
    LABEL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, PSECURITY_DESCRIPTOR, PSID,
    SE_PRIVILEGE_REMOVED, SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_MANDATORY_LABEL, TOKEN_PRIVILEGES, TOKEN_QUERY, TokenIntegrityLevel,
    TokenPrivileges,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
    JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
    JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::StationsAndDesktops::CreateDesktopW;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken,
    PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};

/// The level "low", as a number and as the name of the mark.
const LOW: u32 = 0x1000;
const LOW_SID: &str = "S-1-16-4096";
/// The words of `main` for the process that lowers itself, and for the one that tries the result.
const LOWER: &str = "in-sandbox";
const PROBE: &str = "sandbox-probe";
/// Everybody on this desktop, and programs at the level "low" too.
const DESKTOP: &str = "D:(A;;GA;;;WD)S:(ML;;NW;;;LW)";
const GENERIC_ALL: u32 = 0x1000_0000;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn failed(what: &str) -> String {
    // SAFETY: reads a number of this thread.
    format!("{what} (Windows error {})", unsafe { GetLastError() })
}

fn own_token(rights: u32) -> Result<HANDLE, String> {
    let mut token = std::ptr::null_mut();
    // SAFETY: the handle of this process needs no closing, and `token` is ours.
    if unsafe { OpenProcessToken(GetCurrentProcess(), rights, &mut token) } == 0 {
        return Err(failed("its own rights could not be read"));
    }
    Ok(token)
}

/// What Windows says about a token, in memory that is aligned for its structures.
fn ask(token: HANDLE, what: i32) -> Result<Vec<u64>, String> {
    let mut size = 0;
    // SAFETY: first asks for the size, then hands over that much.
    unsafe {
        GetTokenInformation(token, what, std::ptr::null_mut(), 0, &mut size);
        let mut room = vec![0u64; (size as usize).div_ceil(8).max(1)];
        if GetTokenInformation(token, what, room.as_mut_ptr().cast(), size, &mut size) == 0 {
            return Err(failed("its own rights could not be read"));
        }
        Ok(room)
    }
}

/// Assay's own tests run in its audits, where everything is at this level already and cannot be lowered
/// once more.
fn is_low() -> bool {
    let Ok(token) = own_token(TOKEN_QUERY) else {
        return false;
    };
    let told = ask(token, TokenIntegrityLevel);
    // SAFETY: the memory holds the structure that was asked for; a level has one number.
    unsafe {
        CloseHandle(token);
        told.is_ok_and(|room| *GetSidSubAuthority((*room.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid, 0) <= LOW)
    }
}

/// For good, for this process and everything it starts.
fn lower() -> Result<(), String> {
    let token = own_token(TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_PRIVILEGES)?;
    // Rights of an administrator, such as restoring backups, pass over levels. One is needed to walk
    // through folders.
    let mut room = ask(token, TokenPrivileges)?;
    // SAFETY: the memory holds the structure that was asked for, with as many entries as it says; the
    // texts end with a zero, and the memory of the level is given back.
    unsafe {
        let mut walk: LUID = std::mem::zeroed();
        LookupPrivilegeValueW(std::ptr::null(), wide("SeChangeNotifyPrivilege").as_ptr(), &mut walk);
        let rights = room.as_mut_ptr().cast::<TOKEN_PRIVILEGES>();
        let first: *mut LUID_AND_ATTRIBUTES = (&raw mut (*rights).Privileges).cast();
        for right in std::slice::from_raw_parts_mut(first, (*rights).PrivilegeCount as usize) {
            if (right.Luid.LowPart, right.Luid.HighPart) != (walk.LowPart, walk.HighPart) {
                right.Attributes = SE_PRIVILEGE_REMOVED;
            }
        }
        if AdjustTokenPrivileges(token, 0, rights, 0, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            return Err(failed("its rights could not be given up"));
        }
        let mut sid: PSID = std::ptr::null_mut();
        if ConvertStringSidToSidW(wide(LOW_SID).as_ptr(), &mut sid) == 0 {
            return Err(failed("the level is not known"));
        }
        let level = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0x20 } };
        let size = size_of_val(&level) as u32;
        let done = SetTokenInformation(token, TokenIntegrityLevel, (&raw const level).cast(), size);
        let why = failed("the level could not be lowered");
        LocalFree(sid);
        CloseHandle(token);
        if done == 0 { Err(why) } else { Ok(()) }
    }
}

/// A description in Windows' own language for them, to be given back with `LocalFree`.
fn description(text: &str) -> Result<PSECURITY_DESCRIPTOR, String> {
    let mut made = std::ptr::null_mut();
    // SAFETY: the text ends with a zero and `made` is ours.
    let done = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(text).as_ptr(),
            SDDL_REVISION_1,
            &mut made,
            std::ptr::null_mut(),
        )
    };
    if done == 0 { Err(failed("the mark could not be made")) } else { Ok(made) }
}

fn is_open(folder: &[u16]) -> bool {
    let (mut held, mut text) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both are ours and are given back; the text ends with a zero.
    unsafe {
        let none = std::ptr::null_mut();
        let what = LABEL_SECURITY_INFORMATION;
        if GetNamedSecurityInfoW(folder.as_ptr(), SE_FILE_OBJECT, what, none, none, none.cast(), none.cast(), &mut held)
            != 0
        {
            return false;
        }
        let mut length = 0;
        let done =
            ConvertSecurityDescriptorToStringSecurityDescriptorW(held, SDDL_REVISION_1, what, &mut text, &mut length);
        LocalFree(held);
        if done == 0 {
            return false;
        }
        let mark = String::from_utf16_lossy(std::slice::from_raw_parts(text, length as usize));
        LocalFree(text.cast());
        mark.contains("OICI") && mark.contains(";LW)")
    }
}

/// Marks a folder, with everything in it now and later, as one that the auditor may change.
fn open(folder: &Path) -> Result<(), String> {
    let name = wide(folder);
    if is_open(&name) {
        return Ok(());
    }
    let mark = description("S:(ML;OICI;NW;;;LW)")?;
    let (mut there, mut list, mut usual): (i32, *mut ACL, i32) = (0, std::ptr::null_mut(), 0);
    // SAFETY: `list` points into `mark`, which is given back after its last use.
    let code = unsafe {
        GetSecurityDescriptorSacl(mark, &mut there, &mut list, &mut usual);
        let none = std::ptr::null_mut();
        let code = SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            none,
            none,
            std::ptr::null(),
            list,
        );
        LocalFree(mark);
        code
    };
    if code == 0 {
        Ok(())
    } else if code == ERROR_ACCESS_DENIED {
        Err(format!("you need the right \"Full control\" on {} to open it for the auditor", folder.display()))
    } else {
        Err(format!("{} could not be opened for the auditor (Windows error {code})", folder.display()))
    }
}

/// The words of `main` that are only for Assay itself. They come before everything else there: what
/// follows is another program's command line, which is passed on as it is.
pub fn inner(words: &[&str]) -> Option<i32> {
    match words {
        [LOWER, _, ..] => Some(run_low().unwrap_or_else(|why| {
            eprintln!("The sandbox could not be made: {why}");
            1
        })),
        [PROBE, inside, outside] => {
            let _ = std::fs::write(outside, "x");
            Some(i32::from(std::fs::write(inside, "x").is_err()))
        }
        _ => None,
    }
}

fn run_low() -> Result<i32, String> {
    // The rest of the own command line, as it was written: quoting it anew could change it.
    // SAFETY: Windows keeps this text, which ends with a zero, as long as the process lives.
    let line: Vec<u16> = unsafe {
        let start = windows_sys::Win32::System::Environment::GetCommandLineW();
        let length = (0..).take_while(|i| *start.add(*i) != 0).count();
        std::slice::from_raw_parts(start, length).to_vec()
    };
    let mark: Vec<u16> = format!(" {LOWER} ").encode_utf16().collect();
    // Behind the own path, which could hold the same word.
    let quote = u16::from(b'"');
    let own = if line.first() == Some(&quote) { line.iter().skip(1).position(|c| *c == quote).unwrap_or(0) } else { 0 };
    let at = line[own..].windows(mark.len()).position(|w| w == mark).ok_or("there is nothing to start")? + own;
    let mut rest: Vec<u16> = line[at + mark.len()..].iter().copied().chain([0]).collect();

    // A desktop that nobody sees: a window that the auditor opens is not on the person's screen.
    let name = format!("assay-{}", std::process::id());
    let guard = description(DESKTOP)?;
    let access = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: guard,
        bInheritHandle: 0,
    };
    // SAFETY: zeroed structures of the size that is passed, texts that end with a zero, and handles that
    // live until this process ends. That end closes the job, which ends everything in it.
    unsafe {
        let none = std::ptr::null();
        let desktop = CreateDesktopW(wide(&name).as_ptr(), none, std::ptr::null(), 0, GENERIC_ALL, &access);
        if desktop.is_null() {
            return Err(failed("there is no room for a desktop of its own"));
        }
        let job = CreateJobObjectW(std::ptr::null(), none);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let screen = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
        };
        let size = size_of_val(&limits) as u32;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) == 0
            || SetInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                (&raw const screen).cast(),
                size_of_val(&screen) as u32,
            ) == 0
        {
            return Err(failed("its programs could not be held together"));
        }
        lower()?;
        let mut place = wide(&name);
        let mut start: STARTUPINFOW = std::mem::zeroed();
        start.cb = size_of::<STARTUPINFOW>() as u32;
        start.lpDesktop = place.as_mut_ptr();
        start.dwFlags = STARTF_USESTDHANDLES;
        start.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        start.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        start.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        let mut made: PROCESS_INFORMATION = std::mem::zeroed();
        let done = CreateProcessW(
            none,
            rest.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            CREATE_SUSPENDED,
            std::ptr::null(),
            none,
            &start,
            &mut made,
        );
        if done == 0 {
            return Err(failed("the program could not be started"));
        }
        if AssignProcessToJobObject(job, made.hProcess) == 0 {
            let why = failed("its programs could not be held together");
            TerminateProcess(made.hProcess, 1);
            return Err(why);
        }
        ResumeThread(made.hThread);
        WaitForSingleObject(made.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(made.hProcess, &mut code);
        Ok(code as i32)
    }
}

/// The folder of Git for Windows, when it has the Bash that Claude Code uses.
fn git_folder() -> Option<PathBuf> {
    let set = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path = std::env::split_paths(&path).map(|d| d.join("git.exe")).filter(|p| p.is_file());
    let usual = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Git").join("cmd").join("git.exe"));
    let programs: Vec<PathBuf> = set.into_iter().chain(on_path).chain(usual).collect();
    programs.iter().flat_map(|p| p.ancestors().skip(2).take(2)).find(|d| has_bash(d)).map(PathBuf::from)
}

fn has_bash(folder: &Path) -> bool {
    folder.join("bin").join("bash.exe").is_file() && folder.join("usr/bin/msys-2.0.dll").is_file()
}

/// All programs of one Git Bash share memory under a name made from their folder, at the level of the
/// first one that runs. The person's own Bash is above the auditor's, which then ends at once. So the
/// auditor gets a copy of the programs in a folder of its own, with the rest linked.
fn git_copy(git: &Path) -> Result<PathBuf, String> {
    let say = |e: std::io::Error| format!("Git Bash could not be copied for the auditor: {e}");
    // Another copy for every version of Git, and for every place: the links lead there.
    let mut key = DefaultHasher::new();
    git.to_string_lossy().to_lowercase().hash(&mut key);
    for name in ["usr/bin/msys-2.0.dll", "bin/bash.exe", "cmd/git.exe"] {
        let seen = git.join(name).metadata().ok();
        seen.map(|m| (m.len(), m.modified().ok())).hash(&mut key);
    }
    let all = files::home().join("git");
    let done = all.join(format!("{:016x}", key.finish()));
    if has_bash(&done) {
        return Ok(done);
    }
    let fresh = all.join(format!("new-{}", std::process::id()));
    let _ = files::remove_folder(&fresh);
    std::fs::create_dir_all(fresh.join("usr")).map_err(say)?;
    for name in ["bin", "cmd", "usr/bin"] {
        copy(&git.join(name), &fresh.join(name)).map_err(say)?;
    }
    for (from, to) in [(git.to_path_buf(), fresh.clone()), (git.join("usr"), fresh.join("usr"))] {
        for entry in std::fs::read_dir(from).map_err(say)?.flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() && !target.exists() {
                link(&target, &entry.path())?;
            }
        }
    }
    // One that is not whole; links are removed, not followed. Only one audit runs at a time.
    let _ = std::fs::remove_dir_all(&done);
    std::fs::rename(&fresh, &done).map_err(say)?;
    // Those of earlier versions of Git.
    for old in std::fs::read_dir(&all).into_iter().flatten().flatten().filter(|e| e.path() != done) {
        let _ = std::fs::remove_dir_all(old.path());
    }
    Ok(done)
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// A junction, which unlike a symbolic link needs no special right.
fn link(at: &Path, to: &Path) -> Result<(), String> {
    let line = format!("/d /c mklink /J \"{}\" \"{}\"", at.display(), to.display()).replace('/', "\\");
    let line = line.replacen("\\d \\c", "/d /c", 1).replacen("\\J", "/J", 1);
    let done = project::quiet("cmd").raw_arg(line).output().map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    Err(format!("Git Bash could not be linked for the auditor: {}", String::from_utf8_lossy(&done.stderr).trim()))
}

/// The search path with the copy in the place of the person's own Git.
fn path_with(copy: &Path, git: &Path, path: &OsStr) -> OsString {
    let own = git.to_string_lossy().to_lowercase().replace('/', "\\");
    let swap = |entry: PathBuf| {
        let text = entry.to_string_lossy().replace('/', "\\");
        match text.to_lowercase().strip_prefix(&own) {
            // The same length in both: only then does the rest begin in the same place.
            Some(rest) if text.len() == own.len() + rest.len() && (rest.is_empty() || rest.starts_with('\\')) => {
                copy.join(text[own.len()..].trim_start_matches('\\'))
            }
            _ => entry,
        }
    };
    std::env::join_paths(std::env::split_paths(path).map(swap)).unwrap_or_else(|_| path.to_owned())
}

/// What several audits share: what package managers have loaded, and builds that a run card puts there.
fn common() -> [PathBuf; 2] {
    ["cache", "build"].map(|name| files::home().join(name))
}

/// Tries it with a real process: it must be able to write into a folder that is open, and not into the
/// person's own.
pub fn check(config: &Config) -> Result<String, String> {
    let say = |why: String| format!("the sandbox that protects your files from the auditor does not work here: {why}");
    const OPEN: &str = "the sandbox does not protect your files, so the auditor was not started";
    let named = shared(config, &files::user_folder())?;
    let name = format!(".assay-probe-{}-{}", std::process::id(), files::now_ms());
    let (inside, outside) = (common()[0].join(&name), files::user_folder().join(&name));
    if is_low() {
        // Held back already, so what it starts is, too. That is tried as well.
        let leaks = std::fs::write(&outside, "x").is_ok();
        let _ = std::fs::remove_file(&outside);
        return if leaks { Err(OPEN.into()) } else { Ok("already in one, which cannot change your files".into()) };
    }
    for folder in common().into_iter().chain(named) {
        std::fs::create_dir_all(&folder).map_err(|e| say(format!("{}: {e}", folder.display())))?;
        open(&folder).map_err(say)?;
    }
    let own = std::env::current_exe().map_err(|e| say(e.to_string()))?;
    let done = project::quiet(&own)
        .arg(LOWER)
        .arg(&own)
        .arg(PROBE)
        .args([&inside, &outside])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| say(e.to_string()))?;
    let (works, leaks) = (inside.exists(), outside.exists());
    let _ = std::fs::remove_file(&inside);
    if leaks {
        let _ = std::fs::remove_file(&outside);
        return Err(OPEN.into());
    }
    if !works || !done.status.success() {
        return Err(say(files::cut(String::from_utf8_lossy(&done.stderr).trim(), 300)));
    }
    Ok("the auditor cannot change your files".into())
}

pub fn command(program: &Path, config: &Config, needs: &Needs) -> Result<Command, String> {
    // Windows would look for another name in the copy of the commit first, and a script would lose what
    // follows the first line of a message.
    if !program.is_absolute() || !program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return Err(format!("`claude` in config.toml is {}. Set it to the full path of claude.exe", program.display()));
    }
    check(config)?;
    if is_low() {
        return Ok(project::quiet(program));
    }
    open(needs.work)?;
    open(needs.temp)?;
    let mut command = project::quiet(std::env::current_exe().map_err(|e| e.to_string())?);
    command.arg(LOWER).arg(program);
    if let Some(git) = git_folder() {
        let copy = git_copy(&git)?;
        command.env("CLAUDE_CODE_GIT_BASH_PATH", copy.join("bin").join("bash.exe"));
        command.env("PATH", path_with(&copy, &git, &std::env::var_os("PATH").unwrap_or_default()));
    }
    // These stop when they cannot write to their usual folders.
    let [cache, _] = common();
    for (name, folder) in
        [("npm_config_cache", "npm"), ("PIP_CACHE_DIR", "pip"), ("UV_CACHE_DIR", "uv"), ("GOCACHE", "go")]
    {
        command.env(name, cache.join(folder));
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_own_git_is_swapped_on_the_search_path() {
        let path = "C:\\Tools;c:\\program files\\Git\\cmd;C:\\Program Files\\Git;C:\\Program Files\\GitHub\\cmd;C:/Program Files/Git/usr/bin";
        let new = path_with(Path::new("D:\\copy"), Path::new("C:\\Program Files\\Git"), OsStr::new(path));
        assert_eq!(
            new,
            "C:\\Tools;D:\\copy\\cmd;D:\\copy\\;C:\\Program Files\\GitHub\\cmd;D:\\copy\\usr/bin"
                .replace("usr/bin", "usr\\bin")
                .as_str()
        );
    }

    #[test]
    fn a_folder_is_opened_with_what_is_in_it() {
        let dir = std::env::temp_dir().join(format!("assay-open-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a").join("old.txt"), "x").unwrap();
        // In the sandbox of an audit everything is open from the start.
        assert_eq!(is_open(&wide(&dir)), is_low());
        open(&dir).unwrap();
        assert!(is_open(&wide(&dir)) && is_open(&wide(dir.join("a"))));
        assert!(files::remove_folder(&dir));
    }
}
