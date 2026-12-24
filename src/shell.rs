//! What a shell command is about to do, read from its text. Good enough for the way agents write
//! commands in Bash and PowerShell; it is a safety net, not a wall.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// `git push`, with the words after it.
    Push(Vec<String>),
    /// `gh release create`, with the words after it.
    Release(Vec<String>),
    /// `gh pr merge`
    Merge,
    /// A git command that makes a new commit here.
    Commit,
    /// `assay allow`
    Allow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub act: Act,
    /// The folder it runs in, when the command itself changes it.
    pub dir: Option<PathBuf>,
}

/// Words that only introduce the real command.
const LEADERS: [&str; 16] = [
    "&", ".", "sudo", "time", "env", "nohup", "command", "exec", "if", "then", "else", "do", "!", "xargs", "start",
    "while",
];
const SHELLS: [&str; 7] = ["bash", "sh", "zsh", "dash", "pwsh", "powershell", "cmd"];

pub fn steps(command: &str) -> Vec<Step> {
    let mut found = Vec::new();
    read(command, None, &mut found, 0);
    found
}

fn read(command: &str, start: Option<PathBuf>, found: &mut Vec<Step>, depth: u8) {
    let mut dir = start;
    for words in segments(command) {
        let Some((program, rest)) = program(&words) else {
            continue;
        };
        match program.as_str() {
            "cd" | "set-location" | "pushd" | "sl" | "chdir" => {
                if let Some(to) = rest.iter().find(|w| !w.starts_with('-') && *w != "/d") {
                    dir = Some(join(dir.as_deref(), to));
                }
            }
            "git" => git(rest, dir.as_deref(), found),
            "gh" => {
                let words: Vec<&str> = rest.iter().map(String::as_str).collect();
                let act = match words.as_slice() {
                    ["release", "create", ..] => Act::Release(rest[2..].to_vec()),
                    ["pr", "merge", ..] => Act::Merge,
                    _ => continue,
                };
                found.push(Step { act, dir: dir.clone() });
            }
            name if is_allow(name, rest, command) => found.push(Step { act: Act::Allow, dir: dir.clone() }),
            "eval" | "iex" | "invoke-expression" if depth < 3 => {
                read(&rest.join(" "), dir.clone(), found, depth + 1);
            }
            shell if SHELLS.contains(&shell) && depth < 3 => {
                let flag = rest.iter().position(|w| {
                    let w = w.to_ascii_lowercase();
                    w == "/c" || w == "-command" || (w.starts_with('-') && !w.starts_with("--") && w.ends_with('c'))
                });
                if let Some(at) = flag {
                    read(&rest[at + 1..].join(" "), dir.clone(), found, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// `assay allow`, also as `& $a allow`, `${a} allow` or `& (Get-Command assay) allow`. Where the program is
/// hidden like that, the word alone is enough: whatever else would give it away can be hidden as well.
/// A command that hides this word too, or a script file, is not seen.
fn is_allow(name: &str, rest: &[String], whole: &str) -> bool {
    if name == "allow" {
        return true; // what stands before it was in brackets
    }
    rest.first().is_some_and(|w| w.eq_ignore_ascii_case("allow"))
        && (name == "assay" || name.starts_with('$') || whole.to_ascii_lowercase().contains("--reason"))
}

fn git(words: &[String], dir: Option<&Path>, found: &mut Vec<Step>) {
    let mut dir = dir.map(Path::to_path_buf);
    let mut at = 0;
    while let Some(word) = words.get(at) {
        match word.as_str() {
            "-C" => {
                if let Some(to) = words.get(at + 1) {
                    dir = Some(join(dir.as_deref(), to));
                }
                at += 2;
            }
            "-c" | "--git-dir" | "--work-tree" | "--namespace" => at += 2,
            w if w.starts_with('-') => at += 1,
            _ => break,
        }
    }
    let act = match words.get(at).map(String::as_str) {
        Some("push") => Act::Push(words[at + 1..].to_vec()),
        Some("commit" | "merge" | "cherry-pick" | "revert" | "rebase" | "am" | "pull") => Act::Commit,
        _ => return,
    };
    found.push(Step { act, dir });
}

fn join(dir: Option<&Path>, to: &str) -> PathBuf {
    let to = windows_path(to);
    dir.map_or_else(|| to.clone(), |d| d.join(&to))
}

/// Git Bash writes `C:\x` as `/c/x`.
pub fn windows_path(text: &str) -> PathBuf {
    let b = text.as_bytes();
    if cfg!(windows) && b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
        return PathBuf::from(format!("{}:/{}", b[1] as char, text.get(3..).unwrap_or("")));
    }
    PathBuf::from(text)
}

/// The program's bare name in small letters, and the words after it.
fn program(words: &[String]) -> Option<(String, &[String])> {
    let at = words.iter().position(|w| {
        let assignment = w.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_$:".contains(c))
        });
        !assignment && !LEADERS.contains(&w.to_ascii_lowercase().as_str())
    })?;
    let name = words[at].rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    let name = [".exe", ".cmd", ".bat"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(&name).to_owned();
    Some((name, &words[at + 1..]))
}

/// The programs a command runs, by bare name, with their words. Shells are looked into.
pub fn programs(command: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for words in segments(command) {
        if let Some((name, rest)) = program(&words) {
            out.push((name, rest.to_vec()));
        }
    }
    out
}

/// The simple commands in a line, each as its words, quotes removed.
fn segments(command: &str) -> Vec<Vec<String>> {
    let text = without_documents(command);
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut in_word = false;
    let mut quote = None;
    let mut i = 0;
    macro_rules! end_word {
        () => {
            if in_word {
                words.push(std::mem::take(&mut word));
                in_word = false;
            }
        };
    }
    macro_rules! end_segment {
        () => {
            end_word!();
            if !words.is_empty() {
                out.push(std::mem::take(&mut words));
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if q == '"' && (c == '\\' || c == '`') && next == Some('"') {
                word.push('"');
                i += 1;
            } else {
                word.push(c);
            }
        } else {
            match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' | '`' if matches!(next, Some('\n' | '\r')) => {
                    i += if next == Some('\r') && chars.get(i + 2) == Some(&'\n') { 2 } else { 1 };
                    end_word!();
                }
                '\\' if matches!(next, Some(' ' | '"' | '\'')) => {
                    word.push(next.unwrap_or_default());
                    in_word = true;
                    i += 1;
                }
                '#' if !in_word => {
                    while i + 1 < chars.len() && chars[i + 1] != '\n' {
                        i += 1;
                    }
                }
                // The call operator of PowerShell stands before a word; elsewhere `&` ends a command.
                '&' if words.is_empty() && !in_word && next != Some('&') => {}
                // `2>&1` and `&>file` are redirections.
                '&' if word.ends_with('>') || next == Some('>') => word.push(c),
                ';' | '&' | '|' | '\n' | '\r' | '(' | ')' | '{' | '}' | '`' => {
                    end_segment!();
                }
                c if c.is_whitespace() => {
                    end_word!();
                }
                c => {
                    word.push(c);
                    in_word = true;
                }
            }
        }
        i += 1;
    }
    if in_word {
        words.push(word);
    }
    if !words.is_empty() {
        out.push(words);
    }
    out
}

/// Without the bodies of here-documents and here-strings: a commit message that mentions
/// `git push` is not a push.
fn without_documents(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut lines = command.lines();
    while let Some(line) = lines.next() {
        if let Some(open) = ["@'", "@\""].into_iter().find(|o| line.trim_end().ends_with(o)) {
            let close = if open == "@'" { "'@" } else { "\"@" };
            out.push_str(&line.trim_end()[..line.trim_end().len() - 2]);
            out.push_str("TEXT");
            for inner in lines.by_ref() {
                if let Some(rest) = inner.strip_prefix(close) {
                    out.push_str(rest);
                    break;
                }
            }
            out.push('\n');
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if let Some(tag) = document_tag(line) {
            for inner in lines.by_ref() {
                if inner.trim() == tag {
                    break;
                }
            }
        }
    }
    out
}

fn document_tag(line: &str) -> Option<String> {
    let at = line.find("<<")?;
    let rest = &line[at + 2..];
    if rest.starts_with('<') {
        return None;
    }
    let rest = rest.trim_start_matches('-').trim_start();
    let tag: String = rest
        .trim_start_matches(['\'', '"', '\\'])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!tag.is_empty() && !tag.starts_with(|c: char| c.is_ascii_digit())).then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acts(command: &str) -> Vec<Act> {
        steps(command).into_iter().map(|s| s.act).collect()
    }
    fn push(words: &[&str]) -> Act {
        Act::Push(words.iter().map(|w| w.to_string()).collect())
    }

    #[test]
    fn pushes_are_seen_however_they_are_written() {
        for command in [
            "git push",
            "  git   push",
            "cargo test && git push",
            "git.exe push",
            "& 'C:\\Program Files\\Git\\cmd\\git.exe' push",
            "GIT_TRACE=1 git push",
            "git -c user.name=x --no-pager push",
            "bash -lc 'git push'",
            "eval 'git push'",
            "powershell -NoProfile -Command \"git push\"",
            "cmd /c git push",
            "if true; then git push; fi",
            "echo $(git push)",
            "cd x; if ($?) { git push }",
            "git status\ngit push",
        ] {
            assert_eq!(acts(command), [push(&[])], "{command}");
        }
        assert_eq!(acts("git push origin main --tags"), [push(&["origin", "main", "--tags"])]);
        assert_eq!(acts("git push `\n  origin"), [push(&["origin"])]);
        assert_eq!(acts("git push 2>&1 | tail -3"), [push(&["2>&1"])]);
    }

    #[test]
    fn talking_about_a_push_is_not_a_push() {
        for command in [
            "echo 'git push'",
            "echo \"then git push\"",
            "grep -rn 'git push' .",
            "git stash push",
            "git log # git push",
            "cat > x.md <<'EOF'\ngit push\nEOF",
            "$m = @'\ngit push\n'@",
            "gh pr view",
            "gh release list",
        ] {
            assert_eq!(acts(command), [], "{command}");
        }
        assert_eq!(acts("git commit -m \"$(cat <<'EOF'\nStop git push\n\ngit push is gated\nEOF\n)\""), [Act::Commit]);
        assert_eq!(acts("git commit -m @'\ngit push\n'@\ngit push"), [Act::Commit, push(&[])]);
    }

    #[test]
    fn releases_merges_and_allow() {
        assert_eq!(
            acts("gh release create v1.0 --notes x"),
            [Act::Release(vec!["v1.0".into(), "--notes".into(), "x".into()])]
        );
        assert_eq!(acts("gh pr merge 5 --squash"), [Act::Merge]);
        assert_eq!(acts("& \"C:/x/bin/assay.exe\" allow abc --reason \"because\""), [Act::Allow]);
        for command in [
            "& $assay allow HEAD --reason \"because\"",
            "$a = \"C:/x/assay.exe\"; & $a allow $(git rev-parse --short HEAD) --reason ok",
            "& $a allow (git rev-parse HEAD) --reason ok",
            "& $a allow HEAD @more",
            "$a = \"C:/tools/ax.exe\"; & $a allow $(git rev-parse --short HEAD) (\"--rea\"+\"son\") ok",
            "& $a allow HEAD --rea`son ok",
            "& $a allow HEAD (-join [char[]](45,45,114)) ok",
            "& (Get-Command assay).Source allow HEAD --reason ok",
            "$(which assay) allow HEAD --reason ok",
            "\"$(which assay)\" allow HEAD --reason ok",
            "${a} allow HEAD --reason ok",
            "\"$folder/tool\" allow $(git rev-parse HEAD) --reason ok",
            "iex \"assay allow HEAD --reason ok\"",
            "eval 'assay allow HEAD --reason ok'",
        ] {
            assert!(acts(command).contains(&Act::Allow), "{command}");
        }
        for command in [
            "assay status",
            "ufw allow 22",
            "direnv allow",
            "echo 'assay allow HEAD --reason x'",
            "git commit -m 'Only the user runs assay allow HEAD --reason x' --allow-empty",
            "grep -rn \"allow\" src/assay --include=*.rs",
        ] {
            assert!(!acts(command).contains(&Act::Allow), "{command}");
        }
        assert_eq!(acts("git commit -am x && git push"), [Act::Commit, push(&[])]);
    }

    #[test]
    fn the_folder_is_followed() {
        let dir = |c: &str| steps(c)[0].dir.clone();
        assert_eq!(dir("git push"), None);
        assert_eq!(dir("git -C ../other push"), Some("../other".into()));
        assert_eq!(dir("cd C:/a && git -C b push"), Some(Path::new("C:/a").join("b")));
        #[cfg(windows)]
        assert_eq!(dir("cd /c/Projects/x && git push"), Some("c:/Projects/x".into()));
    }
}
