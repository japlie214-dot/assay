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

/// They start the program that comes after them and their options.
const STARTERS: [&str; 9] = ["timeout", "nice", "stdbuf", "winpty", "watch", "sudo", "env", "xargs", "time"];

pub fn steps(command: &str, is_powershell: bool) -> Vec<Step> {
    // Braces also stand around commands.
    let command = &command.replace("${HOME}", "$HOME");
    let mut found = Vec::new();
    read(command, None, &mut found, 0, is_powershell);
    found
}

fn read(command: &str, start: Option<PathBuf>, found: &mut Vec<Step>, depth: u8, is_powershell: bool) {
    let mut dir = start;
    for Segment { words, inner } in segments(command, is_powershell) {
        // What runs inside a text: `echo "done: $(git push)"`.
        for text in inner.iter().filter(|_| depth < 3) {
            read(text, dir.clone(), found, depth + 1, is_powershell);
        }
        let Some((mut program, mut rest)) = program(&words) else {
            continue;
        };
        if STARTERS.contains(&program.as_str()) || program.starts_with('-') {
            let known = |name: &str| {
                ["git", "gh", "assay", "eval"].contains(&name) || SHELLS.contains(&name) || name.starts_with('$')
            };
            let real = rest.iter().position(|w| known(&bare(w)));
            if let Some(at) = real {
                (program, rest) = (bare(&rest[at]), &rest[at + 1..]);
            }
        }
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
                read(&rest.join(" "), dir.clone(), found, depth + 1, is_powershell);
            }
            shell if SHELLS.contains(&shell) && depth < 3 => {
                let is_powershell = ["pwsh", "powershell"].contains(&shell);
                let flag = rest.iter().position(|w| {
                    let w = w.to_ascii_lowercase();
                    let is_short = w.starts_with('-') && !w.starts_with("--") && w.len() <= 5;
                    match shell {
                        "cmd" => w == "/c" || w == "//c" || w == "/k",
                        // PowerShell takes any beginning of a name.
                        "pwsh" | "powershell" => w.len() > 1 && "-command".starts_with(&w),
                        _ => is_short && w.contains('c'),
                    }
                });
                // Windows PowerShell also runs what follows without a flag.
                let text = flag
                    .map(|at| at + 1)
                    .or_else(|| is_powershell.then(|| rest.iter().position(|w| w.contains(' '))).flatten());
                if let Some(at) = text {
                    read(&rest[at..].join(" "), dir.clone(), found, depth + 1, is_powershell);
                }
            }
            _ => {}
        }
    }
}

/// `assay allow`, also where the program cannot be read, as in `& $a allow`. Then something else has to say
/// that Assay is meant, because `$ufw allow 22` and `case $x in allow)` are none of its business.
/// Not seen: a command that hides more than that, gives Assay another name, or starts a script file. This
/// stops a shortcut, and not somebody who sets out to get around it.
fn is_allow(name: &str, rest: &[String], whole: &str) -> bool {
    let first = |w: &str| w.trim_matches(['"', '\'', ' ']).split([',', ' ']).next().unwrap_or_default().to_lowercase();
    let has_allow = || rest.iter().any(|w| first(w) == "allow");
    let is_next = rest.first().is_some_and(|w| first(w) == "allow");
    let whole = whole.to_lowercase();
    // After brackets, `(Get-Command assay).Source`, only the end of the program is left, or nothing.
    let is_hidden = name.starts_with(['$', '.', '[', '%']);
    let is_cut_off = first(name) == "allow" && (name.contains(',') || !rest.is_empty());
    match name {
        "assay" => has_allow(),
        "start-process" | "saps" => has_allow() && whole.contains("assay"),
        _ if is_cut_off || (is_hidden && is_next) => whole.contains("assay") || whole.contains("--reason"),
        _ => is_next && rest.iter().any(|w| w == "--reason"),
    }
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
    let to = at_home(to).unwrap_or_else(|| windows_path(to));
    dir.map_or_else(|| to.clone(), |d| d.join(&to))
}

/// The person's own folder in the ways a shell writes it. Taken for a name, `~/other` lies inside the
/// project where the chat stands, and that one would be judged in place of the other.
fn at_home(to: &str) -> Option<PathBuf> {
    let names = ["~", "$HOME", "$env:USERPROFILE", "$env:HOME"];
    let rest = names.iter().find_map(|name| {
        let is_name = to.get(..name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name));
        is_name.then(|| &to[name.len()..]).filter(|r| r.is_empty() || r.starts_with(['/', '\\']))
    })?;
    let rest = rest.trim_start_matches(['/', '\\']);
    let home = crate::files::user_folder();
    Some(if rest.is_empty() { home } else { home.join(rest) })
}

/// Git Bash writes `C:\x` as `/c/x`.
pub fn windows_path(text: &str) -> PathBuf {
    let b = text.as_bytes();
    if cfg!(windows) && b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
        return PathBuf::from(format!("{}:/{}", b[1] as char, text.get(3..).unwrap_or("")));
    }
    PathBuf::from(text)
}

fn bare(word: &String) -> String {
    program(std::slice::from_ref(word)).map(|(name, _)| name).unwrap_or_default()
}

/// Where the command ends that begins at `at` after `$(`. It has quotes of its own, and a bracket in them
/// ends nothing; a text in it may hold the next command.
fn end_of_brackets(chars: &[char], mut at: usize, is_powershell: bool) -> usize {
    let escape = if is_powershell { '`' } else { '\\' };
    let mut open = 1;
    let mut quote = None;
    while let Some(&c) = chars.get(at) {
        let next = chars.get(at + 1);
        match quote {
            Some('\'') if c != '\'' => {}
            _ if c == escape => at += 1,
            Some(q) if c == q => quote = None,
            Some(_) if c == '$' && next == Some(&'(') => at = end_of_brackets(chars, at + 2, is_powershell),
            Some(_) => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '(' => open += 1,
            None if c == ')' => {
                open -= 1;
                if open == 0 {
                    return at;
                }
            }
            None => {}
        }
        at += 1;
    }
    chars.len()
}

/// Where the command ends that begins at `at` after a backtick of Bash.
fn end_of_backticks(chars: &[char], mut at: usize) -> usize {
    while let Some(&c) = chars.get(at) {
        match c {
            '\\' => at += 1,
            '`' => return at,
            _ => {}
        }
        at += 1;
    }
    chars.len()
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
    // Which shell it was is not known here; only PowerShell writes a quote like this.
    for Segment { words, .. } in segments(command, command.contains("`\"")) {
        if let Some((name, rest)) = program(&words) {
            out.push((name, rest.to_vec()));
        }
    }
    out
}

/// A simple command: its words, quotes removed, and the commands that run inside its texts.
struct Segment {
    words: Vec<String>,
    inner: Vec<String>,
}

/// The simple commands in a line.
fn segments(command: &str, is_powershell: bool) -> Vec<Segment> {
    let text = without_documents(command);
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut inner = Vec::new();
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
                out.push(Segment { words: std::mem::take(&mut words), inner: std::mem::take(&mut inner) });
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if q == '"'
                && next.is_some_and(|n| if is_powershell { c == '`' } else { c == '\\' && "\"\\`$".contains(n) })
            {
                word.push(next.unwrap_or_default());
                i += 1;
            } else if q == '"' && ((c == '$' && next == Some('(')) || (c == '`' && !is_powershell)) {
                let (from, end) = if c == '$' {
                    (i + 2, end_of_brackets(&chars, i + 2, is_powershell))
                } else {
                    (i + 1, end_of_backticks(&chars, i + 1))
                };
                let end = end.min(chars.len());
                inner.push(chars[from.min(end)..end].iter().collect());
                word.extend(&chars[i..(end + 1).min(chars.len())]);
                i = end;
            } else {
                word.push(c);
            }
        } else {
            match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' | '`' if matches!(next, Some('\n' | '\r')) && (c == '`' || !is_powershell) => {
                    i += if next == Some('\r') && chars.get(i + 2) == Some(&'\n') { 2 } else { 1 };
                    end_word!();
                }
                '\\' if !is_powershell && matches!(next, Some(' ' | '"' | '\'' | '|' | ';' | '&' | '\\' | '`')) => {
                    word.push(next.unwrap_or_default());
                    in_word = true;
                    i += 1;
                }
                '`' if is_powershell && next.is_some() => {
                    word.push(next.unwrap_or_default());
                    in_word = true;
                    i += 1;
                }
                '<' if is_powershell && next == Some('#') => {
                    while i + 1 < chars.len() && !(chars[i] == '#' && chars[i + 1] == '>') {
                        i += 1;
                    }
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
        out.push(Segment { words, inner });
    }
    out
}

/// Without the bodies of here-documents and here-strings: a commit message that mentions
/// `git push` is not a push. What has no end is no document, and what a shell reads is a script.
fn without_documents(command: &str) -> String {
    let lines: Vec<&str> = command.lines().collect();
    let mut out = String::with_capacity(command.len());
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        at += 1;
        let text = line.trim_end();
        let comment = comment_at(line);
        let close = if text.ends_with("@'") { Some("'@") } else { text.ends_with("@\"").then_some("\"@") };
        if let Some(close) = close
            && comment == line.len()
            && let Some(end) = lines[at..].iter().position(|l| l.starts_with(close))
        {
            out.push_str(&text[..text.len() - 2]);
            out.push_str("TEXT");
            out.push_str(&lines[at + end][2..]);
            out.push('\n');
            at += end + 1;
            continue;
        }
        out.push_str(line);
        out.push('\n');
        // The first `<<` may stand in a text, and then its document has no end.
        let end = line[..comment]
            .match_indices("<<")
            .filter_map(|(i, _)| document_tag(&line[i + 2..]))
            .find_map(|tag| lines[at..].iter().position(|l| l.trim() == tag));
        if let Some(end) = end {
            let before: Vec<String> =
                line.split("<<").next().unwrap_or_default().split_whitespace().map(str::to_owned).collect();
            if program(&before).is_some_and(|(name, _)| SHELLS.contains(&name.as_str())) {
                out.push_str(&lines[at..at + end].join("\n"));
                out.push('\n');
            }
            at += end + 1;
        }
    }
    out
}

/// Where a comment begins in a line, or its end.
fn comment_at(line: &str) -> usize {
    let mut quote = None;
    let mut before = ' ';
    for (at, c) in line.char_indices() {
        match quote {
            Some(q) if q == c && before != '\\' => quote = None,
            Some(_) => {}
            None if before == '\\' || before == '`' => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '#' && (before.is_whitespace() || ";&|()".contains(before)) => return at,
            None => {}
        }
        before = c;
    }
    line.len()
}

fn document_tag(rest: &str) -> Option<String> {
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
        steps(command, false).into_iter().map(|s| s.act).collect()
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
            "timeout 60 git push",
            "sudo -u me git push",
            "timeout 60 bash -c 'git push'",
            "bash -ce 'git push'",
            "powershell \"git push\"",
            "powershell -NoProfile -com 'git push'",
            "echo \"done: $(git push)\"",
            "bash <<'EOF'\ngit push\nEOF",
            "echo 'see a<<b'\ngit push",
            "echo $((1<<x))\ngit push",
            "echo b # cat <<EOF\ngit push\nEOF",
            "echo 'a<<b' && cat <<EOF\nit's\nEOF\ngit push",
            "echo a\\\\; git push",
            "echo a\\\\ && git push",
            "echo \"a\\\\\"; git push",
            "echo \"`date`\"; git push",
            "echo \"done: `git push`\"",
            "echo \"$(date \"+%H\")\"; git push",
            "echo \"$(echo \")\")\"; git push",
            "echo \"$(echo \"(\")\"; git push",
            "echo \"$(echo ')')\" && git push",
            "echo \"$(echo \"$(echo ')')\")\"; git push",
            "echo \"$(echo \"a) $(git push)\")\"",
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
    fn powershell_has_quotes_of_its_own() {
        let acts = |c: &str| steps(c, true).into_iter().map(|s| s.act).collect::<Vec<_>>();
        assert_eq!(acts("cd \"C:\\x\\\"; git push"), [push(&[])]);
        assert_eq!(acts("echo `\"; git push"), [push(&[])]);
        assert_eq!(acts("echo a\\\\; git push"), [push(&[])]);
        assert_eq!(acts("echo a\\\ngit push"), [push(&[])]);
        assert_eq!(acts("echo \"$(git push)\""), [push(&[])]);
        assert_eq!(acts("echo \"run `$(git push) or ``git push``\""), []);
        assert_eq!(acts("<# it's off:\ngit push #>\ngit status"), []);
        assert_eq!(acts("git push `\n  origin"), [push(&["origin"])]);
        assert_eq!(acts("Copy-Item a \"C:\\tmp\\\"; git commit -m \"Rules (allow) and assay\""), [Act::Commit]);
    }

    #[test]
    fn talking_about_a_push_is_not_a_push() {
        for command in [
            "echo 'git push'",
            "echo \"then git push\"",
            "grep -rn 'git push' .",
            "echo '$(git push)'",
            "echo '`git push`'",
            "echo \"run \\`git push\\` or \\$(git push)\"",
            "echo a\\; git push",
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
            "$a = 'C:/x/assay.exe'; & $a allow HEAD (\"--rea\"+\"son\") ok",
            "& (Get-Command assay).Source allow HEAD (\"--rea\"+\"son\") ok",
            "& (Get-Command assay)[0] allow HEAD @more",
            "\"$(which assay)\" allow HEAD --reason ok",
            "${a} allow HEAD --reason ok",
            "\"$folder/tool\" allow HEAD --reason ok",
            "iex \"assay allow HEAD --reason ok\"",
            "eval 'assay allow HEAD --reason ok'",
            "timeout 60 assay allow HEAD --reason ok",
            "timeout 60 bash -c 'assay allow HEAD --reason ok'",
            "echo \"$(assay allow HEAD --reason ok)\"",
            "assay 2>&1 allow HEAD --reason ok",
            "assay @('allow','HEAD','--reason','ok')",
            "Start-Process assay -ArgumentList 'allow','HEAD','--reason','ok'",
            "Start-Process assay -ArgumentList 'allow HEAD --reason ok' -Wait",
            "Start-Process assay -Args @('allow','HEAD')",
        ] {
            for is_powershell in [false, true] {
                let found = steps(command, is_powershell);
                assert!(found.iter().any(|s| s.act == Act::Allow), "{is_powershell} {command}");
            }
        }
        for command in [
            "assay status",
            "ufw allow 22",
            "$ufw allow 22",
            "direnv allow; gh issue close 5 --reason done",
            "$(which direnv) allow",
            "case $x in deny|allow) echo assay;; esac",
            "switch ($d) {\n  \"allow\" { 1 }\n}; cd C:/Projects/Assay",
            "$rules | ForEach-Object { \"allow\" }",
            "grep -rnE deny\\|allow src/",
            "grep -n allow C:/Projects/Assay/README.md",
            "timeout 60 grep -rn \"$PATTERN\" allow",
            "Start-Process notepad C:/x/allow.txt",
            "echo 'assay allow HEAD --reason x'",
            "git commit -m 'Only the user runs assay allow HEAD --reason x' --allow-empty",
        ] {
            assert!(!steps(command, false).iter().any(|s| s.act == Act::Allow), "{command}");
        }
        assert_eq!(acts("git commit -am x && git push"), [Act::Commit, push(&[])]);
    }

    #[test]
    fn the_folder_is_followed() {
        let dir = |c: &str| steps(c, false)[0].dir.clone();
        assert_eq!(dir("git push"), None);
        assert_eq!(dir("git -C ../other push"), Some("../other".into()));
        assert_eq!(dir("cd C:/a && git -C b push"), Some(Path::new("C:/a").join("b")));
        let home = crate::files::user_folder();
        for there in ["~/x", "\"$HOME/x\"", "${HOME}/x"] {
            assert_eq!(dir(&format!("cd {there} && git push")), Some(home.join("x")), "{there}");
            assert_eq!(dir(&format!("git -C {there} push")), Some(home.join("x")), "{there}");
        }
        assert_eq!(dir("cd ~; git push"), Some(home));
        assert_eq!(dir("cd ~other/x; git push"), Some("~other/x".into()));
        #[cfg(windows)]
        assert_eq!(dir("cd /c/Projects/x && git push"), Some("c:/Projects/x".into()));
    }
}
