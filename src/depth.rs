//! How deep an audit goes, decided from the changed files alone.

use crate::shell;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    Read,
    Test,
    Journey,
}

impl Depth {
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Test => "test",
            Self::Journey => "journey",
        }
    }

    pub fn task(self) -> &'static str {
        match self {
            Self::Read => {
                "Read the diff and check what it says against the code and the Voice. If a test reads one of the changed files, run that test; otherwise running things is up to you."
            }
            Self::Test => {
                "Read, then run the tests that cover the change and the wider ones, and try at least one wrong input yourself."
            }
            Self::Journey => {
                "Read and test, then use the software yourself as a person would, from the very start to a finished task, and make mistakes on purpose. Running only its tests is not enough."
            }
        }
    }
}

const TEXT: [&str; 7] = ["md", "txt", "rst", "adoc", "mdx", "markdown", "license"];
const SEEN: [&str; 18] = [
    "html", "htm", "css", "scss", "sass", "less", "tsx", "jsx", "vue", "svelte", "astro", "xaml", "qml", "ps1", "bat",
    "cmd", "iss", "wxs",
];
/// Parts of a path that belong to something a person meets.
const SEEN_NAMES: [&str; 20] = [
    "cli",
    "main",
    "__main__",
    "ui",
    "gui",
    "tui",
    "views",
    "pages",
    "templates",
    "components",
    "hooks",
    "hook",
    "commands",
    "install",
    "installer",
    "setup",
    "app",
    "screens",
    "messages",
    "locales",
];
/// Code that talks to a person when a changed line has it.
const TALKS: [&str; 22] = [
    "println!",
    "eprintln!",
    "print(",
    "console.log",
    "console.error",
    "input(",
    "argparse",
    "add_argument",
    "@click",
    "clap::",
    "#[arg",
    "#[command",
    "Write-Host",
    "Read-Host",
    "fmt.Print",
    "System.out",
    "Console.Write",
    "typer.",
    "sys.argv",
    "process.argv",
    "std::env::args",
    "messagebox",
];

/// `files` are the changed paths; `diff` the change itself.
pub fn needed(files: &[String], diff: &str) -> Depth {
    let code: Vec<&String> = files.iter().filter(|f| !is_text(f)).collect();
    if code.is_empty() || only_comments(diff) {
        return Depth::Read;
    }
    let is_test = |f: &str| {
        let f = f.to_lowercase();
        f.split('/').any(|p| p == "tests" || p == "test" || p == "__tests__")
            || f.rsplit('/').next().is_some_and(|n| {
                n.starts_with("test_") || n.contains("_test.") || n.contains(".test.") || n.contains(".spec.")
            })
    };
    if code.iter().filter(|f| !is_test(f)).any(|f| is_seen(f)) {
        return Depth::Journey;
    }
    let mut skip = false;
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ b/") {
            skip = is_test(path) || is_text(path);
        } else if !skip
            && (line.starts_with('+') || line.starts_with('-'))
            && !line.starts_with("+++")
            && !line.starts_with("---")
            && TALKS.iter().any(|t| line.contains(t))
        {
            return Depth::Journey;
        }
    }
    Depth::Test
}

fn name_and_ending(path: &str) -> (String, String) {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem.to_owned(), ending.to_owned()),
        _ => (name.clone(), name),
    }
}

fn is_text(path: &str) -> bool {
    // An agent's skill or prompt is a program written in words.
    let lower = path.to_lowercase();
    if lower.ends_with("skill.md") || lower.split('/').any(|p| p == "commands" || p == "agents" || p == "prompts") {
        return false;
    }
    TEXT.contains(&name_and_ending(path).1.as_str())
}

fn is_seen(path: &str) -> bool {
    let (stem, ending) = name_and_ending(path);
    SEEN.contains(&ending.as_str())
        || stem == "skill"
        || SEEN_NAMES.contains(&stem.as_str())
        || path.to_lowercase().split('/').rev().skip(1).any(|p| SEEN_NAMES.contains(&p))
}

/// Every changed line is empty or a comment in the language of its file.
fn only_comments(diff: &str) -> bool {
    let mut marks: &[&str] = &[];
    let mut changed = false;
    for line in diff.lines() {
        if line.starts_with("Binary files") || line.starts_with("rename ") || line.starts_with("new mode") {
            return false;
        }
        if let Some(path) = line.strip_prefix("+++ ").or_else(|| line.strip_prefix("--- ")) {
            if path != "/dev/null" {
                let ending = name_and_ending(path).1;
                marks = match ending.as_str() {
                    "py" | "rb" | "sh" | "ps1" | "yml" | "yaml" | "toml" | "pl" | "r" => &["#"],
                    "rs" | "js" | "ts" | "tsx" | "jsx" | "go" | "java" | "cs" | "swift" | "kt" => &["//"],
                    "sql" | "lua" => &["--"],
                    _ if is_text(path.trim_start_matches("b/")) => &[""],
                    _ => &[],
                };
            }
            continue;
        }
        if let Some(text) = line.strip_prefix('+').or_else(|| line.strip_prefix('-')) {
            let text = text.trim();
            // A shebang or a compiler instruction is not a comment.
            if !text.is_empty() && (!marks.iter().any(|m| text.starts_with(m)) || text.starts_with("#!")) {
                return false;
            }
            changed = true;
        }
    }
    changed
}

/// Programs that only look.
const LOOKS: [&str; 50] = [
    "git",
    "ls",
    "dir",
    "cat",
    "type",
    "gc",
    "get-content",
    "gci",
    "get-childitem",
    "select-string",
    "sls",
    "rg",
    "grep",
    "find",
    "findstr",
    "echo",
    "printf",
    "write-output",
    "write-host",
    "cd",
    "set-location",
    "pushd",
    "popd",
    "pwd",
    "get-location",
    "head",
    "tail",
    "wc",
    "sort",
    "uniq",
    "test-path",
    "select-object",
    "sort-object",
    "measure-object",
    "format-table",
    "format-list",
    "where-object",
    "foreach-object",
    "out-string",
    "out-null",
    "which",
    "where",
    "get-command",
    "tree",
    "get-item",
    "sed",
    "awk",
    "true",
    "resolve-path",
    "convertto-json",
];

/// What a command counts for: nothing, running tests, or using the software.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effort {
    Looked,
    Tested,
    Used,
}

pub fn effort(command: &str) -> Effort {
    shell::programs(command)
        .into_iter()
        .map(|(name, words)| {
            // `$x = 5` and other bits of script are not programs.
            if LOOKS.contains(&name.as_str()) || name.starts_with(['$', '[', '@', '-', '"']) || name.is_empty() {
                return Effort::Looked;
            }
            if words.iter().any(|w| w == "--version" || w == "-V") && words.len() == 1 {
                return Effort::Looked;
            }
            let all = format!("{name} {}", words.join(" ")).to_lowercase();
            let builds = [
                "cargo build",
                "cargo check",
                "cargo clippy",
                "cargo fmt",
                "npm ci",
                "npm install",
                "pip install",
                "npm run build",
                "npm run lint",
                "py_compile",
                "compileall",
            ];
            let tests = [
                "pytest",
                "unittest",
                "cargo test",
                "cargo nextest",
                "npm test",
                "npm run test",
                "npx jest",
                "vitest",
                "jest",
                "go test",
                "dotnet test",
                "ctest",
                "node --test",
                "tox",
            ];
            // Runners that take the place of the tests as their argument.
            let runners = ["invoke-pester", "mocha", "bats", "phpunit", "rspec", "nose2", "ava"];
            let script = started(&name, &words);
            if builds.iter().any(|b| all.contains(b)) {
                Effort::Looked
            } else if runners.contains(&name.to_lowercase().as_str())
                || tests.iter().any(|t| all.contains(t))
                || TEST_PLACES.iter().any(|p| script.contains(p))
            {
                Effort::Tested
            } else {
                Effort::Used
            }
        })
        .max()
        .unwrap_or(Effort::Looked)
}

/// The file or module that is started, without what is given to it: `python app.py check
/// tests/a.json` uses the software, though a test file is part of it.
fn started(name: &str, words: &[String]) -> String {
    const RUN_A_FILE: [&str; 23] = [
        "python",
        "py",
        "node",
        "npx",
        "tsx",
        "bun",
        "deno",
        "ruby",
        "perl",
        "php",
        "bash",
        "sh",
        "pwsh",
        "powershell",
        "cmd",
        "uv",
        "poetry",
        "pdm",
        "pipenv",
        "hatch",
        "yarn",
        "pnpm",
        "bundle",
    ];
    const ENDINGS: [&str; 12] =
        [".py", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".rb", ".pl", ".php", ".sh", ".ps1", ".exe"];
    let plain = name.trim_end_matches(".exe").trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !RUN_A_FILE.contains(&plain) {
        return name.to_lowercase();
    }
    let mut before = "";
    for word in words {
        let last = std::mem::replace(&mut before, word);
        // Loaded first, and not what is started.
        if ["--require", "-r", "--import", "--loader"].contains(&last) {
            continue;
        }
        let lower = word.to_lowercase();
        if last == "-m" || ENDINGS.iter().any(|e| lower.ends_with(e)) || TEST_PLACES.iter().any(|p| lower.contains(p)) {
            return lower;
        }
    }
    String::new()
}

const TEST_PLACES: [&str; 3] = ["test_", "tests/", "tests\\"];

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(files: &[&str], diff: &str) -> Depth {
        needed(&files.iter().map(|f| f.to_string()).collect::<Vec<_>>(), diff)
    }

    #[test]
    fn depth_follows_what_a_person_would_notice() {
        assert_eq!(depth(&["README.md", "docs/a.txt", "LICENSE"], "+x"), Depth::Read);
        assert_eq!(depth(&["src/store.rs"], "+++ b/src/store.rs\n+let x = 1;"), Depth::Test);
        assert_eq!(depth(&["src/store.rs"], "+++ b/src/store.rs\n+println!(\"saved\");"), Depth::Journey);
        for seen in [
            "web/index.html",
            "src/main.rs",
            "app/ui/list.py",
            "scripts/install.sh",
            "src/hooks/gate.rs",
            "plugin/skills/x/SKILL.md",
            "a.ps1",
        ] {
            assert_eq!(depth(&[seen], "+x"), Depth::Journey, "{seen}");
        }
        // Tests that print are still only tests.
        assert_eq!(depth(&["tests/test_a.py"], "+++ b/tests/test_a.py\n+print(1)"), Depth::Test);
    }

    #[test]
    fn a_change_in_comments_only_is_read() {
        let diff = "--- a/x.py\n+++ b/x.py\n@@ -1 +1 @@\n-# old\n+# new\n+\n";
        assert_eq!(depth(&["x.py"], diff), Depth::Read);
        assert_eq!(depth(&["x.py"], &format!("{diff}+y = 1\n")), Depth::Test);
        // `#` is no comment in C, and an unknown language is never assumed to be harmless.
        assert_eq!(depth(&["x.c"], "--- a/x.c\n+++ b/x.c\n+#define A 1\n"), Depth::Test);
        assert_eq!(depth(&["x.py"], ""), Depth::Test);
    }

    #[test]
    fn looking_is_not_testing_and_testing_is_not_using() {
        for c in [
            "git diff HEAD~1",
            "Get-Content a.py | Select-String foo",
            "cat a; ls",
            "cargo build",
            "$x = 1",
            "python --version",
        ] {
            assert_eq!(effort(c), Effort::Looked, "{c}");
        }
        for c in [
            "python -m pytest -q",
            "cd x && cargo test",
            "npm test",
            "git status; python -m unittest",
            "python tests/test_a.py",
            "python -X utf8 -m pytest tests/test_a.py",
            "uv run --python 3.12 pytest",
            "bash -c \"pytest -q\"",
            "python -m coverage run -m pytest",
            "pwsh -NoProfile -ExecutionPolicy Bypass -File tests/run.ps1",
            "node --require ./setup.js tests/a.js",
            "poetry run python tests/test_a.py",
            "python3.12 tests/test_a.py",
            "Invoke-Pester .\\tests\\",
            "bats tests/cli.bats",
            "pnpm exec mocha tests/",
            "python -m tests.test_a",
        ] {
            assert_eq!(effort(c), Effort::Tested, "{c}");
        }
        for c in [
            "python app.py add 3",
            "./target/debug/assay.exe status",
            "python -c 'import cart; print(cart)'",
            "& .\\tool.exe --help",
            "python app.py check tests/fixture.json",
            "./tool.exe import test_data.csv",
            "python -m tally import tests/old.json",
            "cargo run -- tests/a.txt",
            "java -jar app.jar",
        ] {
            assert_eq!(effort(c), Effort::Used, "{c}");
        }
    }
}
