//! Files that several processes touch at once: whole-file replacement, one-line appends and locks.

use serde::{Serialize, de::DeserializeOwned};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// On Windows a file cannot be replaced while an editor or a virus scanner has it open. Those locks
/// are brief, so the replacement is tried again for about a second and a half.
const TRY_AGAIN_MS: [u64; 6] = [20, 50, 100, 200, 400, 750];

pub const DAY_MS: u64 = 86_400_000;

/// `ASSAY_HOME`, or `.assay` in the person's own folder.
pub fn home() -> PathBuf {
    if let Some(dir) = std::env::var_os("ASSAY_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    user_folder().join(".assay")
}

pub fn user_folder() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// `20261223-143501`, in UTC: used in names that must sort by time.
pub fn stamp(ms: u64) -> String {
    let (y, m, d, h, min, s) = civil(ms);
    format!("{y:04}{m:02}{d:02}-{h:02}{min:02}{s:02}")
}

/// `2026-12-23 14:35 UTC`, for people.
pub fn when(ms: u64) -> String {
    let (y, m, d, h, min, _) = civil(ms);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02} UTC")
}

/// The time on the person's own clock: `21:07`, with the day in front when it is not today.
pub fn clock(ms: u64, now: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d, h, min, _) = civil(local(ms));
    let (ny, nm, nd, ..) = civil(local(now));
    let time = format!("{h:02}:{min:02}");
    if (y, m, d) == (ny, nm, nd) { time } else { format!("{d} {} {time}", MONTHS[(m - 1) as usize % 12]) }
}

#[cfg(windows)]
fn local(ms: u64) -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    /// From 1601, where Windows begins to count, to 1970, in units of 100 ns.
    const GAP: u64 = 116_444_736_000_000_000;
    let ticks = ms * 10_000 + GAP;
    let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut here = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: two plain structures of this function.
    if unsafe { FileTimeToLocalFileTime(&utc, &mut here) } == 0 {
        return ms;
    }
    ((u64::from(here.dwHighDateTime) << 32 | u64::from(here.dwLowDateTime)).saturating_sub(GAP)) / 10_000
}

#[cfg(unix)]
fn local(ms: u64) -> u64 {
    let Ok(secs) = libc::time_t::try_from(ms / 1000) else { return ms };
    // SAFETY: a zeroed structure of this function, filled in by the call.
    let gap = unsafe {
        let mut here: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut here).is_null() {
            return ms;
        }
        here.tm_gmtoff
    };
    #[allow(clippy::useless_conversion)] // not everywhere the same type
    ms.saturating_add_signed(i64::from(gap) * 1000)
}

/// Makes a folder and those above it. The log holds what the person said, so where a home folder may be
/// read by others, these may not.
pub fn make_folder(dir: &Path) -> io::Result<()> {
    let mut maker = fs::DirBuilder::new();
    maker.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    maker.create(dir)
}

fn civil(ms: u64) -> (i64, i64, i64, u64, u64, u64) {
    let secs = ms / 1000;
    // Howard Hinnant's days-to-date calculation.
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs % 86_400 / 3600, secs % 3600 / 60, secs % 60)
}

/// Writes a sibling file and swaps it in, so a reader sees the old text or the new, never half.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        make_folder(dir)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!(".{name}.{}.{}.tmp", std::process::id(), now_ms()));
    fs::write(&temp, text)?;
    for ms in TRY_AGAIN_MS {
        match fs::rename(&temp, path) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(ms));
            }
            other => return other,
        }
    }
    fs::rename(&temp, path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// A new folder for the temporary files of one audit. Outside Windows not in `beside`, but in the
/// system's own place: Chromium and others put a socket there, whose path may have about 100 characters.
pub fn temp_folder(beside: &Path) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let _ = beside;
        let mut name = std::env::temp_dir().join("assay-XXXXXX").as_os_str().as_bytes().to_vec();
        name.push(0);
        // SAFETY: a text of this function that ends with a zero; the call changes only the six letters. It
        // makes a folder that was not there and that nobody else can open.
        if unsafe { libc::mkdtemp(name.as_mut_ptr().cast()) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        name.pop();
        Ok(std::ffi::OsString::from_vec(name).into())
    }
    #[cfg(not(unix))]
    {
        let dir = beside.join("temp");
        make_folder(&dir)?;
        Ok(dir)
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).map(Some).map_err(|e| format!("{} cannot be read: {e}", path.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read: {e}", path.display())),
    }
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    replace(path, &text).map_err(|e| format!("{} cannot be written: {e}", path.display()))
}

/// A lock held for as long as the value lives. The system drops it when the process ends, however it
/// ends, so a crash never leaves one behind.
pub struct Lock(#[allow(dead_code)] File);

fn lock_file(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        make_folder(dir)?;
    }
    OpenOptions::new().create(true).truncate(false).write(true).open(path)
}

impl Lock {
    pub fn wait(path: &Path) -> Result<Self, String> {
        let file = lock_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        file.lock().map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(file))
    }

    /// `None` when somebody else holds it.
    pub fn attempt(path: &Path) -> Option<Self> {
        let file = lock_file(path).ok()?;
        match file.try_lock() {
            Ok(()) => Some(Self(file)),
            Err(TryLockError::WouldBlock | TryLockError::Error(_)) => None,
        }
    }
}

/// Adds one line. A single write in append mode, under the lock that a clean-up also takes.
pub fn append_line(path: &Path, line: &str) -> Result<(), String> {
    let _lock = Lock::wait(&path.with_extension("lock"))?;
    let mut file =
        OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes a folder with git's read-only files in it, trying again while a program that has just
/// ended still holds something open.
pub fn remove_folder(dir: &Path) -> bool {
    for attempt in 0..8 {
        if !dir.exists() {
            return true;
        }
        if fs::remove_dir_all(dir).is_err() {
            make_writable(dir);
            std::thread::sleep(Duration::from_millis(100 * attempt));
        }
    }
    !dir.exists()
}

#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = entry.path().symlink_metadata() else {
            continue;
        };
        if meta.is_dir() {
            // Outside Windows a file is removed by changing its folder.
            #[cfg(unix)]
            let _ = fs::set_permissions(entry.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700));
            make_writable(&entry.path());
        } else if cfg!(windows) && meta.permissions().readonly() {
            let mut open = meta.permissions();
            open.set_readonly(false);
            let _ = fs::set_permissions(entry.path(), open);
        }
    }
}

/// Cut to at most `max` bytes on a whole character, saying that something is missing.
pub fn cut(text: &str, max: usize) -> String {
    const MARK: &str = " […]";
    if text.len() <= max {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(max.saturating_sub(MARK.len()));
    format!("{}{MARK}", text[..end].trim_end())
}

/// Where a text that is too long is best ended: after a paragraph, a line, a sentence or a word, the
/// first of these that lies in the last quarter before `max`.
pub fn good_end(text: &str, max: usize) -> usize {
    let end = text.floor_char_boundary(max);
    if end == text.len() {
        return end;
    }
    let from = text.floor_char_boundary(end - end / 4);
    let part = &text[from..end];
    let after = |mark: &str| part.rfind(mark).map(|at| from + at + mark.len());
    let sentence = [". ", "! ", "? ", "。", "！", "？"].iter().filter_map(|m| after(m)).max();
    after("\n\n").or_else(|| after("\n")).or(sentence).or_else(|| after(" ")).unwrap_or(end)
}

/// The same for a text of which the last `max` bytes are kept: where it is best begun.
pub fn good_start(text: &str, max: usize) -> usize {
    let start = text.ceil_char_boundary(text.len().saturating_sub(max));
    if start == 0 {
        return 0;
    }
    let part = &text[start..text.ceil_char_boundary(start + (text.len() - start) / 4)];
    let after = |mark: &str| part.find(mark).map(|at| start + at + mark.len());
    let sentence = [". ", "! ", "? ", "。", "！", "？"].iter().filter_map(|m| after(m)).min();
    after("\n\n").or_else(|| after("\n")).or(sentence).or_else(|| after(" ")).unwrap_or(start)
}

/// The beginning and the end of a text that is too long: what is wanted often comes last, after what was
/// pasted. `rest` says what became of the middle.
pub fn without_middle(text: &str, max: usize, rest: &str) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let (head, tail) = (good_end(text, max / 2), good_start(text, max / 2));
    let gone = text[head..tail].chars().count();
    format!("{}\n[CUT: {gone} characters. {rest}]\n{}", text[..head].trim_end(), &text[tail..])
}

/// JSON in plain ASCII. A Windows pipe may be read in the machine's old code page, which turns every
/// other character into nonsense.
pub fn ascii_json(value: &serde_json::Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// What went wrong where nobody was looking: `errors.log` in Assay's folder, shown by `assay doctor`.
pub fn note_error(place: &str, why: &str) {
    let line = format!("{} {place}: {}", when(now_ms()), why.replace(['\r', '\n'], " "));
    let _ = append_line(&home().join("errors.log"), &cut(&line, 1000));
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("assay-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_text_is_cut_where_a_thought_ends() {
        let end = |text: &str, max| text[..good_end(text, max)].to_owned();
        assert_eq!(end("One two. Three four. Five six", 24), "One two. Three four. ");
        assert_eq!(end("First part.\n\nSecond part. More of it here", 16), "First part.\n\n");
        assert_eq!(end("another word goes in further", 23), "another word goes in ");
        assert_eq!(end("ééééé", 5), "éé");
        assert_eq!(end("short", 50), "short");
        let start = |text: &str, max| text[good_start(text, max)..].to_owned();
        assert_eq!(start("One two. Three. Five six seven eight", 25), "Five six seven eight");
        assert_eq!(start("short", 50), "short");
        let long = format!("Begin. {}The wish.", "One line. ".repeat(100));
        let cut = without_middle(&long, 200, "Gone");
        assert!(cut.starts_with("Begin. One line.") && cut.ends_with("One line. The wish."), "{cut}");
        assert!(cut.contains("One line.\n[CUT: ") && cut.contains(" characters. Gone]\nOne line."), "{cut}");
        assert_eq!(without_middle("short", 200, "Gone"), "short");
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(stamp(1_798_036_348_144), "20261223-143228");
        assert_eq!(when(951_782_400_000), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn a_clock_names_the_day_only_when_it_is_another() {
        let now = 1_798_036_348_144;
        assert_eq!(clock(now, now).len(), 5);
        assert!(clock(now - 3 * DAY_MS, now).ends_with(&clock(now, now)));
        assert!(clock(now - 3 * DAY_MS, now).contains(" Dec "));
    }

    #[test]
    fn json_is_ascii_and_means_the_same() {
        let value = serde_json::json!({"a": "é → 🙂"});
        let text = ascii_json(&value);
        assert!(text.is_ascii());
        assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), value);
    }

    #[test]
    fn a_cut_never_splits_a_character_and_stays_within_the_limit() {
        assert_eq!(cut("abc", 3), "abc");
        for max in 8..20 {
            assert!(cut(&"é".repeat(40), max).len() <= max);
        }
    }

    #[test]
    fn a_lock_is_exclusive_and_ends_with_its_holder() {
        let dir = scratch("lock");
        let path = dir.join("x.lock");
        let held = Lock::attempt(&path).unwrap();
        assert!(Lock::attempt(&path).is_none());
        drop(held);
        assert!(Lock::attempt(&path).is_some());
        assert!(remove_folder(&dir));
    }

    #[cfg(unix)]
    #[test]
    fn folders_are_private_and_read_only_ones_can_go() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("modes");
        let made = dir.join("a").join("b");
        make_folder(&made).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700);
        let temp = temp_folder(&dir).unwrap();
        assert_eq!(fs::metadata(&temp).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(remove_folder(&temp));
        // As the module cache of Go leaves them.
        fs::write(made.join("x"), "x").unwrap();
        fs::set_permissions(&made, fs::Permissions::from_mode(0o500)).unwrap();
        assert!(remove_folder(&dir));
    }

    #[test]
    fn many_writers_leave_whole_lines() {
        let dir = scratch("append");
        let path = dir.join("log.jsonl");
        std::thread::scope(|s| {
            for w in 0..8 {
                let path = &path;
                s.spawn(move || (0..25).for_each(|_| append_line(path, &format!("{w}").repeat(300)).unwrap()));
            }
        });
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 200);
        assert!(text.lines().all(|l| l.len() == 300 && l.bytes().all(|b| b == l.as_bytes()[0])));
        assert!(remove_folder(&dir));
    }
}
