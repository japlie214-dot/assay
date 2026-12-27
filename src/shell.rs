//! What a shell command is about to do, read from its text. Good enough for the way agents write
//! commands in Bash and PowerShell; it is a safety net, not a wall.

use std::collections::BTreeMap;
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
    /// `git <name>` that is no command of git's own: perhaps an alias, with the words after it.
    Alias(String, Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub act: Act,
    /// The folder it runs in, when the command itself changes it.
    pub dir: Option<PathBuf>,
}

/// Words that only introduce the real command.
const LEADERS: [&str; 21] = [
    "&", ".", "sudo", "time", "env", "nohup", "command", "exec", "if", "then", "else", "do", "!", "xargs", "start",
    "while", "until", "elif", "coproc", "builtin", "doas",
];
const SHELLS: [&str; 8] = ["bash", "sh", "zsh", "dash", "ksh", "pwsh", "powershell", "cmd"];

/// They start the program that comes after them and their options.
const STARTERS: [&str; 26] = [
    "timeout",
    "gtimeout",
    "nice",
    "ionice",
    "stdbuf",
    "unbuffer",
    "winpty",
    "watch",
    "sudo",
    "doas",
    "env",
    "xargs",
    "time",
    "setsid",
    "chrt",
    "taskset",
    "strace",
    "flock",
    "runuser",
    "busybox",
    "systemd-run",
    "caffeinate",
    "chronic",
    "parallel",
    "tmux",
    "screen",
];
/// They hand the text after `-c` to a shell.
const TAKE_TEXT: [&str; 4] = ["su", "runuser", "script", "flock"];
/// They run a program that is written in the text after such an option.
const LANGUAGES: [&str; 7] = ["python", "node", "perl", "ruby", "php", "deno", "bun"];

/// Commands inside commands are followed so far.
const DEEPEST: u8 = 8;
/// So many values of a loop.
const MOST_VALUES: usize = 30;

pub fn steps(command: &str, is_powershell: bool) -> Vec<Step> {
    let mut found = Vec::new();
    read(command, Place::default(), &mut found, 0, is_powershell);
    found
}

/// What an alias of git stands for, with the words that came after it.
pub fn alias(value: &str, rest: &[String], dir: Option<PathBuf>) -> Vec<Step> {
    let mut found = Vec::new();
    spelled_out(value, rest, &Place { dir, ..Place::default() }, &mut found, 0);
    found
}

fn spelled_out(value: &str, rest: &[String], place: &Place, found: &mut Vec<Step>, depth: u8) {
    if depth >= DEEPEST {
        return;
    }
    let text = match value.trim().strip_prefix('!') {
        Some(command) => command.to_owned(),
        None => format!("git {value}"),
    };
    // Its own words end where the shell says; those that follow belong to its last command.
    let mut parts = segments(&text, false);
    if let Some(last) = parts.last_mut() {
        last.words.extend_from_slice(rest);
    }
    follow(parts, place.clone(), found, depth + 1, false);
}

/// Where a command runs, and what its variables hold.
#[derive(Debug, Clone, Default)]
struct Place {
    dir: Option<PathBuf>,
    /// The folders before, for `cd -` and `popd`.
    left: Vec<Option<PathBuf>>,
    /// Set in the command itself. More than one value: those of a loop.
    vars: BTreeMap<String, Vec<String>>,
    /// The whole text it stands in.
    whole: String,
}

impl Place {
    fn go(&mut self, to: Option<PathBuf>) {
        self.left.push(std::mem::replace(&mut self.dir, to));
    }

    /// The words with the values of the variables in them, once for each value of a loop.
    fn filled(&self, words: &[String]) -> Vec<Vec<String>> {
        let is_used = |name: &str| words.iter().any(|w| fill(w, name, "") != *w);
        let looped = self.vars.iter().find(|(name, values)| values.len() > 1 && is_used(name));
        if let Some((name, values)) = looped {
            let mut one = self.clone();
            return values
                .iter()
                .flat_map(|value| {
                    one.vars.insert(name.clone(), vec![value.clone()]);
                    one.filled(words)
                })
                .take(MOST_VALUES)
                .collect();
        }
        let runs_git = words.iter().any(|w| bare(&self.value(w)) == "git");
        let mut out = Vec::new();
        for (at, word) in words.iter().enumerate() {
            let value = self.value(word);
            // The shell makes several words of `$cmd` when it holds several.
            if value != *word && (at == 0 || runs_git) && is_variable(word) {
                out.extend(value.split_whitespace().map(str::to_owned));
            } else {
                out.push(value);
            }
        }
        vec![out]
    }

    fn value(&self, word: &str) -> String {
        if !word.contains('$') {
            return word.to_owned();
        }
        self.vars.iter().fold(word.to_owned(), |text, (name, values)| {
            values.first().map_or_else(|| text.clone(), |value| fill(&text, name, value))
        })
    }

    /// Notes `g=git`, `export g=git`, `$g = 'git'` and `for b in main next`.
    fn learn(&mut self, words: &[String]) {
        let mut words = words;
        while let [first, rest @ ..] = words {
            if !["export", "local", "declare", "typeset", "readonly", "do", "then", "else"].contains(&first.as_str())
                && !first.starts_with('-')
            {
                break;
            }
            words = rest;
        }
        match words {
            [first, name, r#in, values @ ..] if first == "for" && r#in == "in" => {
                // What a pattern or a command gives is not known here.
                if !values.is_empty() && !values.iter().any(|v| v.contains(['*', '?', '$', '`', '{'])) {
                    self.vars.insert(name.clone(), values.iter().take(MOST_VALUES).cloned().collect());
                }
            }
            [name, is, value @ ..] if name.starts_with('$') && is == "=" && !value.is_empty() => {
                self.vars.insert(name.trim_start_matches('$').to_owned(), vec![self.value(&value.join(" "))]);
            }
            _ if words.iter().all(|w| assigned(w).is_some()) => {
                for (name, value) in words.iter().filter_map(|w| assigned(w)) {
                    let value = self.value(value);
                    self.vars.insert(name.trim_start_matches('$').to_owned(), vec![value]);
                }
            }
            _ => {}
        }
    }
}

/// `text` with `$name` and `${name}` replaced.
fn fill(text: &str, name: &str, value: &str) -> String {
    let text = text.replace(&format!("${{{name}}}"), value);
    let short = format!("${name}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(&short) {
        let after = &rest[at + short.len()..];
        out += &rest[..at];
        let is_longer = after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out += if is_longer { &short } else { value };
        rest = after;
    }
    out + rest
}

/// Nothing but `$name` or `${name}`.
fn is_variable(word: &str) -> bool {
    let name = word.strip_prefix("${").and_then(|w| w.strip_suffix('}')).or_else(|| word.strip_prefix('$'));
    name.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

fn assigned(word: &str) -> Option<(&str, &str)> {
    word.split_once('=')
        .filter(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_$:".contains(c)))
}

fn read(command: &str, mut place: Place, found: &mut Vec<Step>, depth: u8, is_powershell: bool) {
    if depth < DEEPEST {
        command.clone_into(&mut place.whole);
        follow(segments(command, is_powershell), place, found, depth, is_powershell);
    }
}

fn follow(parts: Vec<Segment>, mut place: Place, found: &mut Vec<Step>, depth: u8, is_powershell: bool) {
    let mut before = Vec::new();
    for Segment { words, inner, is_piped } in parts {
        // What runs inside a text: `echo "done: $(git push)"`.
        for text in &inner {
            read(text, place.clone(), found, depth + 1, is_powershell);
        }
        let came = if is_piped { printed(&before) } else { None };
        for words in place.filled(&words) {
            one(&words, came.as_deref(), &mut place, found, depth, is_powershell);
        }
        // Bash forgets what is set in a pipe when that ends. Known too long is better than not at all.
        place.learn(&words);
        before = words;
    }
}

/// What a command prints, when that stands in the command itself.
fn printed(words: &[String]) -> Option<String> {
    let (name, rest) = program(words)?;
    match name.as_str() {
        "echo" | "printf" | "write-output" => {
            let words: Vec<&str> = rest.iter().map(String::as_str).filter(|w| !w.starts_with('-')).collect();
            Some(words.join(" ").replace("\\n", "\n"))
        }
        // PowerShell prints a text that stands alone.
        _ if words.len() == 1 && words[0].contains(' ') => Some(words[0].clone()),
        _ => None,
    }
}

/// One simple command. `came` is the text that a pipe brings it.
fn one(words: &[String], came: Option<&str>, place: &mut Place, found: &mut Vec<Step>, depth: u8, is_powershell: bool) {
    if depth >= DEEPEST {
        return;
    }
    if let Some(text) = split_by_env(words) {
        return read(&text, place.clone(), found, depth + 1, is_powershell);
    }
    let Some((mut program, mut rest)) = program(words) else {
        return;
    };
    let is_starter = STARTERS.contains(&program.as_str()) || program.starts_with('-');
    if is_starter {
        let known = |name: &str| {
            ["git", "gh", "assay", "eval"].contains(&name) || SHELLS.contains(&name) || name.starts_with('$')
        };
        if let Some(at) = rest.iter().position(|w| known(&bare(w))) {
            (program, rest) = (bare(&rest[at]), &rest[at + 1..]);
        }
    }
    let name = program.as_str();
    let more: Vec<String>;
    // `echo push | xargs git`. What another command prints is not known.
    if name == "git" && words.iter().take(words.len() - rest.len()).any(|w| base(w) == "xargs") {
        let added = came.unwrap_or("$xargs").split_whitespace().map(str::to_owned);
        more = rest.iter().cloned().chain(added).collect();
        rest = &more;
    }
    let mut text = |text: &str| read(text, place.clone(), found, depth + 1, is_powershell);
    match name {
        "popd" => place.dir = place.left.pop().flatten(),
        "cd" if rest.first().is_some_and(|w| w == "-") => {
            let to = place.left.pop().flatten();
            place.go(to);
        }
        "cd" if rest.is_empty() && !is_powershell => place.go(Some(crate::files::user_folder())),
        "cd" | "set-location" | "pushd" | "sl" | "chdir" => {
            if let Some(to) = rest.iter().find(|w| !w.starts_with('-') && *w != "/d") {
                place.go(Some(join(place.dir.as_deref(), to)));
            }
        }
        "git" | "hub" => git(rest, place, found, depth),
        "gh" => {
            let words: Vec<&str> = rest.iter().map(String::as_str).collect();
            let act = match words.as_slice() {
                ["release", "create", ..] => Act::Release(rest[2..].to_vec()),
                ["pr", "merge", ..] => Act::Merge,
                ["repo", "create", more @ ..] if more.contains(&"--push") => Act::Push(Vec::new()),
                _ => return,
            };
            found.push(Step { act, dir: place.dir.clone() });
        }
        _ if is_allow(name, rest, &place.whole) => found.push(Step { act: Act::Allow, dir: place.dir.clone() }),
        "eval" => text(&rest.join(" ")),
        "iex" | "invoke-expression" => {
            text(&if rest.is_empty() { came.unwrap_or_default().into() } else { rest.join(" ") })
        }
        "trap" => text(rest.first().map_or("", String::as_str)),
        "find" | "fd" => {
            let starts = |w: &String| {
                ["-exec", "-execdir", "-ok", "-okdir"].contains(&w.as_str())
                    || name == "fd" && ["-x", "-X", "--exec", "--exec-batch"].contains(&w.as_str())
            };
            let mut rest = rest;
            while let Some(at) = rest.iter().position(starts) {
                rest = &rest[at + 1..];
                let end = rest.iter().position(|w| w == ";" || w == "+").unwrap_or(rest.len());
                one(&rest[..end], None, &mut place.clone(), found, depth + 1, is_powershell);
            }
        }
        "start-process" | "saps" => {
            // Its own switches say nothing about what it starts.
            let words: Vec<String> = rest
                .iter()
                .filter(|w| !w.starts_with('-'))
                .flat_map(|w| w.split([',', ' ', '@']))
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect();
            one(&words, None, &mut place.clone(), found, depth + 1, is_powershell);
        }
        "watch" => text(rest.iter().find(|w| w.contains(' ')).map_or("", String::as_str)),
        "tmux" | "screen" | "parallel" => {
            const RUN: [&str; 10] = [
                "new",
                "new-session",
                "neww",
                "new-window",
                "splitw",
                "split-window",
                "send",
                "send-keys",
                "respawn-pane",
                "respawn-window",
            ];
            if name != "tmux" || rest.iter().any(|w| RUN.contains(&w.as_str())) {
                rest.iter().filter(|w| w.contains(' ')).for_each(|w| text(w));
            }
        }
        name if TAKE_TEXT.contains(&name) => {
            let flag = rest.iter().position(|w| {
                w == "--command" || (w.starts_with('-') && !w.starts_with("--") && w.len() <= 5 && w.ends_with('c'))
            });
            text(flag.and_then(|at| rest.get(at + 1)).map_or("", String::as_str));
        }
        shell if SHELLS.contains(&shell) => {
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
            let at = flag
                .map(|at| at + 1)
                .or_else(|| is_powershell.then(|| rest.iter().position(|w| w.contains(' '))).flatten());
            let given = rest.iter().position(|w| w.starts_with("<<<"));
            let text = if let Some(at) = at {
                rest[at..].join(" ")
            } else if let Some(at) = given {
                format!("{} {}", &rest[at][3..], rest.get(at + 1).map_or("", String::as_str))
            } else if rest.iter().all(|w| w.starts_with('-') || w.contains(['<', '>'])) {
                came.unwrap_or_default().to_owned()
            } else {
                return; // a file, which is not read
            };
            read(&text, place.clone(), found, depth + 1, is_powershell);
        }
        name if LANGUAGES.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')) => {
            let flag = rest.iter().position(|w| ["-c", "-e", "-r", "--eval", "eval"].contains(&w.as_str()));
            if let Some(words) = flag.and_then(|at| rest.get(at + 1)).and_then(|code| push_in_code(code)) {
                found.push(Step { act: Act::Push(words), dir: place.dir.clone() });
            }
        }
        _ => {}
    }
}

/// The command in `env -S 'git push'`.
fn split_by_env(words: &[String]) -> Option<String> {
    let at = words.iter().position(|w| assigned(w).is_none() && !LEADERS.contains(&w.as_str()) || base(w) == "env")?;
    if base(&words[at]) != "env" {
        return None;
    }
    let mut at = at + 1;
    while let Some(word) = words.get(at) {
        let glued = ["--split-string=", "-S", "-vS", "-iS"].iter().find_map(|flag| word.strip_prefix(flag));
        if let Some(text) = glued {
            return Some(format!("{text} {}", words[at + 1..].join(" ")));
        }
        if word == "--split-string" {
            return Some(words[at + 1..].join(" "));
        }
        if !word.starts_with('-') && assigned(word).is_none() {
            return None;
        }
        at += 1;
    }
    None
}

/// The words after `git push` in code of another language that starts it: `subprocess.run(["git", "push"])`,
/// `execSync('git push')`. A text that only mentions it is given to no such function.
fn push_in_code(code: &str) -> Option<Vec<String>> {
    let is_quote = |c: char| "\"'`".contains(c);
    let glue = |c: char| c.is_whitespace() || is_quote(c) || ",([{".contains(c);
    code.match_indices("git").find_map(|(at, _)| {
        let after = &code[at + 3..];
        let next = after.trim_start_matches(glue);
        let rest = next.strip_prefix("push").filter(|_| next.len() < after.len())?;
        if rest.starts_with(|c: char| c.is_alphanumeric() || c == '-') {
            return None;
        }
        let before = code[..at].trim_end_matches(glue);
        let call = before.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default().to_lowercase();
        let is_call =
            ["system", "run", "call", "check_call", "check_output", "popen", "getoutput", "passthru", "output"]
                .contains(&call.as_str())
                || ["exec", "spawn", "shell_exec"].iter().any(|c| call.starts_with(c));
        if before.len() == at || !is_call {
            return None;
        }
        // One text for the shell, or a list in which a word without quotes is a variable.
        let Some(list) = rest.strip_prefix(is_quote).filter(|_| after.starts_with(is_quote)) else {
            return Some(rest.split(is_quote).next()?.split_whitespace().map(str::to_owned).collect());
        };
        let words = list.split([']', ')']).next()?.split(',').map(str::trim).filter(|w| !w.is_empty());
        Some(
            words
                .map(|w| if w.starts_with(is_quote) { w.trim_matches(is_quote).to_owned() } else { format!("${w}") })
                .collect(),
        )
    })
}

/// `$(git branch --show-current)` and its like.
pub fn is_current_branch(name: &str) -> bool {
    let command = name.strip_prefix("$(").and_then(|n| n.strip_suffix(')')).unwrap_or_default();
    [
        "git branch --show-current",
        "git rev-parse --abbrev-ref HEAD",
        "git symbolic-ref --short HEAD",
        "git rev-parse HEAD",
    ]
    .contains(&command.trim())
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

/// Git's own commands that an agent uses and that send nothing. An alias cannot take their names.
const OWN: [&str; 53] = [
    "add",
    "apply",
    "archive",
    "bisect",
    "blame",
    "branch",
    "bundle",
    "cat-file",
    "check-ignore",
    "checkout",
    "clean",
    "clone",
    "config",
    "count-objects",
    "describe",
    "diff",
    "diff-tree",
    "fetch",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "hash-object",
    "help",
    "init",
    "lfs",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge-base",
    "merge-tree",
    "mv",
    "notes",
    "reflog",
    "remote",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "rm",
    "shortlog",
    "show",
    "show-ref",
    "sparse-checkout",
    "stash",
    "status",
    "submodule",
    "switch",
    "symbolic-ref",
    "tag",
    "worktree",
];

fn git(words: &[String], place: &Place, found: &mut Vec<Step>, depth: u8) {
    let mut dir = place.dir.clone();
    let mut at = 0;
    let mut aliases = Vec::new();
    while let Some(word) = words.get(at) {
        match word.as_str() {
            "-C" => {
                if let Some(to) = words.get(at + 1) {
                    dir = Some(join(dir.as_deref(), to));
                }
                at += 2;
            }
            "-c" => {
                aliases
                    .extend(words.get(at + 1).and_then(|w| w.strip_prefix("alias.")).and_then(|w| w.split_once('=')));
                at += 2;
            }
            "--git-dir" | "--work-tree" | "--namespace" | "--config-env" | "--attr-source" => at += 2,
            w if w.starts_with('-') => at += 1,
            _ => break,
        }
    }
    let Some(name) = words.get(at) else { return };
    let rest = &words[at + 1..];
    let act = match name.as_str() {
        "push" | "send-pack" | "http-push" => Act::Push(rest.to_vec()),
        // It sends a part of the current commit's history.
        "subtree" if rest.iter().any(|w| w == "push") => Act::Push(Vec::new()),
        "commit" | "merge" | "cherry-pick" | "revert" | "rebase" | "am" | "pull" => Act::Commit,
        own if OWN.contains(&own) => return,
        other => {
            if let Some((_, value)) = aliases.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(other)) {
                let place = Place { dir, ..place.clone() };
                return spelled_out(value, rest, &place, found, depth);
            }
            Act::Alias(name.clone(), rest.to_vec())
        }
    };
    found.push(Step { act, dir });
}

fn join(dir: Option<&Path>, to: &str) -> PathBuf {
    let to = here(to).or_else(|| at_home(to)).or_else(|| from_environment(to)).unwrap_or_else(|| windows_path(to));
    dir.map_or_else(|| to.clone(), |d| d.join(&to))
}

/// The ways to write "where I am", or the top of this working copy, which is the same to Assay.
fn here(to: &str) -> Option<PathBuf> {
    let rest =
        ["$(git rev-parse --show-toplevel)", "$(pwd)", "$PWD", "${PWD}"].iter().find_map(|w| to.strip_prefix(w))?;
    (rest.is_empty() || rest.starts_with('/')).then(|| PathBuf::from(format!(".{rest}")))
}

/// A variable that the command did not set itself has the value it has for Claude Code.
fn from_environment(to: &str) -> Option<PathBuf> {
    let name = to.strip_prefix('$')?;
    let (name, rest) = match name.strip_prefix('{') {
        Some(name) => name.split_once('}')?,
        None => name.split_at(name.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(name.len())),
    };
    let value = std::env::var(name).ok().filter(|v| !v.is_empty())?;
    (rest.is_empty() || rest.starts_with(['/', '\\'])).then(|| PathBuf::from(value + rest))
}

/// Whether only the shell can say which folder this is, as in `cd $(mktemp -d)`.
pub fn is_unknown(dir: &Path) -> bool {
    dir.to_string_lossy().contains(['$', '`', '{', '*']) && !dir.exists()
}

/// The person's own folder in the ways a shell writes it. Taken for a name, `~/other` lies inside the
/// project where the chat stands, and that one would be judged in place of the other.
fn at_home(to: &str) -> Option<PathBuf> {
    let names = ["~", "$HOME", "${HOME}", "$env:USERPROFILE", "$env:HOME"];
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

fn bare(word: &str) -> String {
    program(&[word.to_owned()]).map(|(name, _)| name).unwrap_or_default()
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
            // A quote in a comment opens nothing.
            None if c == '#' && at > 0 && (chars[at - 1].is_whitespace() || ";(".contains(chars[at - 1])) => {
                while chars.get(at + 1).is_some_and(|c| *c != '\n') {
                    at += 1;
                }
            }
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

/// The program that `$(which git)` finds.
fn looked_up(word: &str) -> Option<&str> {
    let inner = word.strip_prefix("$(")?.strip_suffix(')')?;
    match inner.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["which", name] | ["command", "-v", name] | ["type", "-p" | "-P", name] => Some(name),
        _ => None,
    }
}

/// The program's bare name in small letters, and the words after it.
fn program(words: &[String]) -> Option<(String, &[String])> {
    let at = words.iter().position(|w| assigned(w).is_none() && !LEADERS.contains(&w.to_ascii_lowercase().as_str()))?;
    let word = looked_up(&words[at]).unwrap_or(&words[at]);
    Some((base(word), &words[at + 1..]))
}

/// A word without its folder and its ending, in small letters.
fn base(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    [".exe", ".cmd", ".bat"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(&name).to_owned()
}

/// The programs a command runs, by bare name, with their words. Shells are looked into.
pub fn programs(command: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    // Which shell it was is not known here; only PowerShell writes a quote like this.
    for Segment { words, inner, .. } in segments(command, command.contains("`\"")) {
        if let Some((name, rest)) = program(&words) {
            out.push((name, rest.to_vec()));
        }
        // Always shorter than the text it stands in.
        out.extend(inner.iter().flat_map(|text| programs(text)));
    }
    out
}

/// A simple command: its words, quotes removed, and the commands that run inside its texts.
struct Segment {
    words: Vec<String>,
    inner: Vec<String>,
    /// It reads what the command before it prints.
    is_piped: bool,
}

/// The simple commands in a line.
fn segments(command: &str, is_powershell: bool) -> Vec<Segment> {
    let text = without_documents(command);
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut inner = Vec::new();
    let mut is_piped = false;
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
                out.push(Segment { words: std::mem::take(&mut words), inner: std::mem::take(&mut inner), is_piped });
                is_piped = false;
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
                // `$'a\tb'` has escapes of its own, and `$"a"` is a text like any other.
                '$' if !is_powershell && next == Some('\'') => {
                    i += 2;
                    in_word = true;
                    while i < chars.len() && chars[i] != '\'' {
                        if chars[i] == '\\' {
                            i += 1;
                            word.extend(chars.get(i).map(|c| match c {
                                'n' => '\n',
                                't' => '\t',
                                c => *c,
                            }));
                        } else {
                            word.push(chars[i]);
                        }
                        i += 1;
                    }
                }
                '$' if !is_powershell && next == Some('"') => {}
                '$' if next == Some('(') => {
                    let end = end_of_brackets(&chars, i + 2, is_powershell).min(chars.len());
                    inner.push(chars[(i + 2).min(end)..end].iter().collect());
                    word.extend(&chars[i..(end + 1).min(chars.len())]);
                    in_word = true;
                    i = end;
                }
                '$' if next == Some('{') => {
                    let end = chars[i..].iter().position(|c| *c == '}').map_or(chars.len() - 1, |n| i + n);
                    word.extend(&chars[i..=end]);
                    in_word = true;
                    i = end;
                }
                // Where `find` and `xargs` put a name.
                '{' if next == Some('}') => {
                    word += "{}";
                    in_word = true;
                    i += 1;
                }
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
                    let is_or = next == Some('|') || (i > 0 && chars[i - 1] == '|');
                    is_piped |= c == '|' && !is_or;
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
        out.push(Segment { words, inner, is_piped });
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
            if gives_to_a_shell(&line[..comment]) {
                out.push_str(&lines[at..at + end].join("\n"));
                out.push('\n');
            }
            at += end + 1;
        }
    }
    out
}

/// `bash <<EOF`, `cd x && sudo bash <<EOF` and `cat <<EOF | bash`.
fn gives_to_a_shell(line: &str) -> bool {
    let is_shell = |text: &str| {
        let words: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        program(&words).is_some_and(|(name, rest)| {
            SHELLS.contains(&name.as_str())
                || STARTERS.contains(&name.as_str()) && rest.iter().any(|w| SHELLS.contains(&bare(w).as_str()))
        })
    };
    let (before, after) = line.split_once("<<").unwrap_or((line, ""));
    is_shell(before.rsplit([';', '&', '|', '(']).next().unwrap_or_default())
        || after.split('|').skip(1).any(|part| is_shell(part.trim_end_matches([')', '"'])))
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
            // Started by another program
            "setsid -f git push",
            "nohup git push",
            "flock /tmp/x git push",
            "flock /tmp/x -c 'git push'",
            "su me -c 'git push'",
            "script -qc 'git push' /dev/null",
            "until git push; do sleep 5; done",
            "find . -maxdepth 0 -exec git push \\;",
            "find . -name x -exec sh -c 'git push' \\;",
            "env -S 'git push'",
            "env A=1 --split-string='git push'",
            "watch -n 5 'git push'",
            "tmux new-session -d 'git push'",
            "trap 'git push' EXIT",
            "Start-Process git -ArgumentList 'push' -Wait",
            // Text given to a shell
            "printf 'git push' | sh",
            "printf 'cd x\\ngit push\\n' | bash -e",
            "echo git push | bash",
            "{ echo git push; } | sh",
            "echo push | xargs git",
            "bash <<< 'git push'",
            "cat <<'EOF' | bash\ngit push\nEOF",
            "cd x && bash <<'EOF'\ngit push\nEOF",
            "'git push' | iex",
            "bash -c $'cd x\\ngit push'",
            // Names and variables
            "g=git; $g push",
            "true | { g=git; $g push; }",
            "true | for g in git; do $g push; done",
            "g=git && ${g} push",
            "export g=git; $g push",
            "$g = 'git'; & $g push",
            "cmd='git push'; $cmd",
            "cmd='git push'; bash -c \"$cmd\"",
            "a=git; b=$a; $b push",
            "$(which git) push",
            "\"$(command -v git)\" push",
            "x=$(date # it's late\n); git push",
            // Other languages
            "python3 -c 'import subprocess; subprocess.run([\"git\", \"push\"])'",
            "node -e 'require(\"child_process\").execSync(\"git push\")'",
            "perl -e 'system(\"git push\")'",
            // Git itself
            "git send-pack",
            "git -c alias.p=push p",
            "git -c alias.p='!git push' p",
            "gh repo create x --source . --push",
        ] {
            assert_eq!(acts(command), [push(&[])], "{command}");
        }
        assert_eq!(acts("git push origin main --tags"), [push(&["origin", "main", "--tags"])]);
        assert_eq!(acts("git push `\n  origin"), [push(&["origin"])]);
        assert_eq!(acts("git push 2>&1 | tail -3"), [push(&["2>&1"])]);
        assert_eq!(acts("b=dev; git push origin $b"), [push(&["origin", "dev"])]);
        assert_eq!(acts("all='origin dev'; git push $all"), [push(&["origin", "dev"])]);
        assert_eq!(acts("echo dev | xargs git push origin"), [push(&["origin", "dev"])]);
        assert_eq!(acts("git branch | xargs git push origin"), [push(&["origin", "$xargs"])]);
        for code in ["os.system(\"git push origin dev\")", "run([\"git\", \"push\", \"origin\", \"dev\"], check=True)"]
        {
            assert_eq!(acts(&format!("python3 -c '{code}'")), [push(&["origin", "dev"])], "{code}");
        }
        assert_eq!(acts("python3 -c 'run(\"git push\", shell=True, check=True)'"), [push(&[])]);
        assert_eq!(acts("python3 -c 'run([\"git\", \"push\", \"origin\", b])'"), [push(&["origin", "$b"])]);
        assert_eq!(acts("git -c alias.p='push origin' p dev"), [push(&["origin", "dev"])]);
        let both = [push(&["origin", "main"]), push(&["origin", "dev"])];
        assert_eq!(acts("for b in main dev; do git push origin $b; done"), both);
    }

    #[test]
    fn an_alias_is_read_like_what_it_stands_for() {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let acts = |value: &str, rest: &[&str]| -> Vec<Act> {
            alias(value, &words(rest), None).into_iter().map(|s| s.act).collect()
        };
        assert_eq!(super::steps("git p x", false)[0].act, Act::Alias("p".into(), words(&["x"])));
        assert_eq!(acts("push origin", &["dev"]), [push(&["origin", "dev"])]);
        assert_eq!(acts("!git fetch && git push", &["origin"]), [push(&["origin"])]);
        assert_eq!(acts("!f() { git push origin $1; }; f", &["dev"]), [push(&["origin", "$1"])]);
        assert_eq!(acts("log --oneline", &[]), []);
        assert_eq!(acts("commit -m", &["git push"]), [Act::Commit]);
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
            "echo git push | cat",
            "printf 'git push' | tee notes.txt",
            "echo git push || sh",
            "echo git push | sh notes.sh",
            "cat <<'EOF' | grep bash\ngit push\nEOF",
            "find . -name push -exec grep -l git {} \\;",
            "timeout 5 echo 'git push'",
            "watch echo hi",
            "g=git; echo $g push",
            "cmd='git push'; echo \"$cmd\"",
            "cmd='git push'",
            "python3 -c 'print(\"git push\")'",
            "python3 -c 'run(x); print(\"git push\")'",
            "node -e 'console.log(\"git push\")'",
            "tmux display-message 'git push'",
            "Start-Process notepad 'git push'",
            "git -c alias.p=push status",
            "gh repo create x --private",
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
        assert_eq!(dir("cd a; cd -; git push"), None);
        assert_eq!(dir("pushd a; pushd b; popd; git push"), Some("a".into()));
        assert_eq!(dir("d=../other; cd $d && git push"), Some("../other".into()));
        assert_eq!(dir("for d in a b; do git -C $d push; done"), Some("a".into()));
        assert_eq!(steps("for d in a b; do git -C $d push; done", false)[1].dir, Some("b".into()));
        assert_eq!(dir("cd \"$(git rev-parse --show-toplevel)\" && git push"), Some(".".into()));
        assert_eq!(dir("cd $(git rev-parse --show-toplevel)/web && git push"), Some("./web".into()));
        assert!(is_unknown(&dir("cd $(mktemp -d) && git push").unwrap()));
        assert!(is_unknown(&dir("cd $ASSAY_NOT_SET && git push").unwrap()));
        assert!(!is_unknown(&dir("cd not-there && git push").unwrap()));
        assert_eq!(dir("cd ~other/x; git push"), Some("~other/x".into()));
        #[cfg(windows)]
        assert_eq!(dir("cd /c/Projects/x && git push"), Some("c:/Projects/x".into()));
    }
}
