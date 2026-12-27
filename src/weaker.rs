//! Tests that a change may have made weaker, found in its diff by a program. It proves nothing: a test may
//! go for a good reason. It only makes sure that the auditor looks at each of them.

use crate::depth::{is_test, is_text};
use std::fmt::Write as _;

/// So many places are named.
const MOST: usize = 25;

/// A line with one of these checks something.
const CHECKS: [&str; 12] = [
    "assert",
    "expect(",
    ".should",
    "t.Error",
    "t.Fatal",
    "Should -",
    "EXPECT_",
    "ASSERT_",
    "require.Equal",
    "require.NoError",
    "Assert.",
    "raises(",
];

/// They switch a test off, or let only one of them run.
const TESTS_OFF: [&str; 28] = [
    "#[ignore",
    "mark.skip",
    "mark.xfail",
    "pytest.skip(",
    "pytest.xfail(",
    "unittest.skip",
    "@skip",
    "expectedFailure",
    ".skipTest(",
    "it.skip(",
    "test.skip(",
    "describe.skip(",
    "context.skip(",
    "it.only(",
    "test.only(",
    "describe.only(",
    "context.only(",
    "xit(",
    "xtest(",
    "xdescribe(",
    "fit(",
    "fdescribe(",
    "test.todo(",
    "t.Skip(",
    "t.SkipNow(",
    "@Disabled",
    "@Ignore",
    "GTEST_SKIP",
];

/// They silence a tool that looks at the code.
const TOOLS_OFF: [&str; 14] = [
    "eslint-disable",
    "@ts-ignore",
    "@ts-nocheck",
    "@ts-expect-error",
    "# type: ignore",
    "# noqa",
    "pylint: disable",
    "//nolint",
    "biome-ignore",
    "#[allow(",
    "pragma: no cover",
    "istanbul ignore",
    "c8 ignore",
    "@SuppressWarnings",
];

/// In a script or a setting they let a failed test pass.
const FAILURE_HIDDEN: [&str; 6] =
    ["|| true", "|| exit 0", "continue-on-error: true", "--passWithNoTests", "allow_failure: true", "--no-verify"];
const SETTINGS: [&str; 7] = [".yml", ".yaml", ".toml", ".json", ".sh", ".ps1", "Makefile"];

#[derive(Default)]
struct File<'a> {
    before: &'a str,
    now: &'a str,
    gone: Vec<&'a str>,
    new: Vec<&'a str>,
}

/// What stands out in a diff of git, one line each.
pub fn found(diff: &str) -> Vec<String> {
    let files = files(diff);
    // What only moved is still there.
    let mut all_new: Vec<&str> = files.iter().flat_map(|f| f.new.iter().copied()).filter(|l| checks(l)).collect();
    let mut out = Vec::new();
    for file in files.iter().filter(|f| !is_text(if f.now.is_empty() { f.before } else { f.now })) {
        let mut lost = Vec::new();
        for line in file.gone.iter().filter(|l| checks(l)) {
            if let Some(at) = all_new.iter().position(|l| l == line) {
                all_new.swap_remove(at);
            } else {
                lost.push(*line);
            }
        }
        if file.now.is_empty() {
            if is_test(file.before) {
                out.push(format!("`{}`: the test file was removed", file.before));
            }
            continue;
        }
        let new = file.new.iter().filter(|l| checks(l) && !file.gone.contains(l)).count();
        if lost.len() > new {
            out.push(format!(
                "`{}`: {} went and {new} came, among them `{}`",
                file.now,
                count(lost.len()),
                short(lost[0])
            ));
        }
        let is_setting = SETTINGS.iter().any(|e| file.now.ends_with(e));
        for line in &file.new {
            let has = |list: &[&str]| list.iter().any(|mark| holds(line, mark));
            let what = if has(&TESTS_OFF) {
                "a test is switched off, or only some run"
            } else if has(&TOOLS_OFF) {
                "a tool is told not to look"
            } else if is_setting && has(&FAILURE_HIDDEN) {
                "a failure may no longer count"
            } else {
                continue;
            };
            // Moved, or written anew in the same words.
            if !files.iter().any(|f| f.gone.contains(line)) {
                out.push(format!("`{}`: {what}: `{}`", file.now, short(line)));
            }
        }
    }
    if out.len() > MOST {
        let more = out.len() - MOST;
        out.truncate(MOST);
        out.push(format!("and {more} more; look for them in the diff yourself"));
    }
    out
}

/// The part of the case, or nothing.
pub fn section(diff: &str) -> String {
    let found = found(diff);
    if found.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\nA program read this diff and saw places where a test may have become weaker. It cannot tell why, and it may be wrong. Look at each one. It is fine when the behaviour itself was taken out or changed on request, or when another test now covers it. It is a finding (test-fidelity) when a behaviour that is still promised is no longer checked, or when a test was changed so that a failure is no longer seen:\n\n",
    );
    for line in found {
        let _ = writeln!(out, "- {line}");
    }
    out
}

fn files(diff: &str) -> Vec<File<'_>> {
    let mut out: Vec<File> = Vec::new();
    // Inside a hunk a removed line may itself begin with `-- a/`.
    let (mut old_left, mut new_left) = (0, 0);
    for line in diff.lines() {
        if old_left > 0 || new_left > 0 {
            let Some(file) = out.last_mut() else { continue };
            match line.as_bytes().first() {
                Some(b'-') => {
                    old_left -= 1;
                    file.gone.push(line[1..].trim());
                }
                Some(b'+') => {
                    new_left -= 1;
                    file.new.push(line[1..].trim());
                }
                Some(b'\\') => {}
                _ => {
                    old_left -= 1;
                    new_left -= 1;
                }
            }
        } else if line.starts_with("diff --git ") {
            out.push(File::default());
        } else if let Some(sizes) = line.strip_prefix("@@ -") {
            let mut sizes = sizes.split_whitespace();
            old_left = size(sizes.next());
            new_left = size(sizes.next());
        } else if let Some(file) = out.last_mut() {
            if let Some(path) = line.strip_prefix("--- ") {
                file.before = name(path, "a/");
            } else if let Some(path) = line.strip_prefix("+++ ") {
                file.now = name(path, "b/");
            }
        }
    }
    // Without a name nothing was changed but a mode, or a file that is not text.
    out.retain(|f| !f.before.is_empty() || !f.now.is_empty());
    out
}

/// The number of lines in `12,5`; without a comma it is one.
fn size(part: Option<&str>) -> i64 {
    part.map_or(0, |p| p.split_once(',').map_or(1, |(_, n)| n.parse().unwrap_or(0)))
}

/// Nothing for `/dev/null`. Git puts a name with odd characters in quotes, and a tab behind one with spaces.
fn name<'a>(path: &'a str, side: &str) -> &'a str {
    path.trim_end_matches('\t').trim_matches('"').strip_prefix(side).unwrap_or_default()
}

fn checks(line: &str) -> bool {
    let is_note = ["//", "#", "*", "use ", "import ", "from "].iter().any(|s| line.starts_with(s));
    !is_note && CHECKS.iter().any(|c| line.contains(c))
}

/// `fit(` is not in `profit(`.
fn holds(line: &str, mark: &str) -> bool {
    let starts_a_word = mark.starts_with(|c: char| c.is_alphanumeric());
    line.match_indices(mark)
        .any(|(at, _)| !starts_a_word || !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.'))
        || mark.contains('.') && line.contains(&format!(".{mark}"))
}

fn count(n: usize) -> String {
    if n == 1 { "1 check".into() } else { format!("{n} checks") }
}

fn short(line: &str) -> String {
    crate::files::cut(&line.replace('`', "'"), 120)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(before: &str, now: &str, lines: &[&str]) -> String {
        let old = lines.iter().filter(|l| !l.starts_with('+')).count();
        let new = lines.iter().filter(|l| !l.starts_with('-')).count();
        let side = |s: &str, n: &str| if n.is_empty() { "/dev/null".to_owned() } else { format!("{s}/{n}") };
        format!(
            "diff --git a/x b/x\n--- {}\n+++ {}\n@@ -1,{old} +1,{new} @@ fn x()\n{}\n",
            side("a", before),
            side("b", now),
            lines.join("\n")
        )
    }
    fn one(file: &str, lines: &[&str]) -> Vec<String> {
        found(&diff(file, file, lines))
    }

    #[test]
    fn a_weaker_test_is_seen() {
        assert_eq!(
            found(&diff("tests/test_a.py", "", &["-assert a == 1"])),
            ["`tests/test_a.py`: the test file was removed"]
        );
        assert_eq!(
            one("tests/test_a.py", &[" x = 1", "-assert a == 1", "-assert b == 2", "+assert a"]),
            ["`tests/test_a.py`: 2 checks went and 1 came, among them `assert a == 1`"]
        );
        for (file, line) in [
            ("src/a.rs", "#[ignore]"),
            ("src/a.rs", "#[ignore = \"slow\"]"),
            ("tests/test_a.py", "@pytest.mark.skip(reason=\"flaky\")"),
            ("tests/test_a.py", "self.skipTest('later')"),
            ("a.test.ts", "it.only('adds', () => {"),
            ("a.test.ts", "test.describe.skip('adds', () => {"),
            ("a.test.ts", "fit('adds', () => {"),
            ("a_test.go", "t.Skip(\"later\")"),
            ("src/a.ts", "// eslint-disable-next-line no-undef"),
            ("app.py", "x = y  # noqa: F821"),
            (".github/workflows/test.yml", "- run: npm test || true"),
            ("package.json", "\"test\": \"jest --passWithNoTests\""),
        ] {
            assert_eq!(one(file, &[&format!("+{line}")]).len(), 1, "{line}");
        }
    }

    #[test]
    fn what_is_as_strong_as_before_is_not() {
        // Moved to another file, or only indented.
        let moved = diff("tests/test_a.py", "tests/test_a.py", &["-assert a == 1"])
            + &diff("tests/test_b.py", "tests/test_b.py", &["+    assert a == 1"]);
        assert_eq!(found(&moved), Vec::<String>::new());
        for (file, lines) in [
            ("tests/test_a.py", &["-assert a == 1", "+assert a == 2"][..]),
            ("tests/test_a.py", &["-@pytest.mark.skip", "+assert a"]),
            ("tests/test_a.py", &["-x = 1  # noqa", "+    x = 1  # noqa"]),
            ("README.md", &["-assert a == 1", "+Use `it.only(` for one test, or # noqa."]),
            ("src/a.ts", &["+const x = profit(1) + exit(2)"]),
            ("src/a.sh.py", &["+x = 'a || true'"]),
            ("tests/test_a.py", &["-from x import assert_same", "-# assert nothing"]),
        ] {
            assert_eq!(one(file, lines), Vec::<String>::new(), "{file} {lines:?}");
        }
        // Removed code is no removed test.
        assert_eq!(found(&diff("src/a.py", "", &["-x = 1"])), Vec::<String>::new());
    }

    #[test]
    fn a_diff_is_read_as_git_writes_it() {
        // Lines that look like the head of a file, and one without an end.
        let odd = "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -1 +1 @@\n--- a/tests/x.py\n+++ /dev/null\n\\ No newline at end of file\ndiff --git a/tests/a b.py b/tests/a b.py\ndeleted file mode 100644\n--- a/tests/a b.py\t\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        assert_eq!(found(odd), ["`tests/a b.py`: the test file was removed"]);
        assert_eq!(
            found("diff --git a/a.png b/a.png\nBinary files a/a.png and b/a.png differ\n"),
            Vec::<String>::new()
        );
        let many: Vec<String> = (0..40).map(|n| format!("+x{n} = 1  # noqa")).collect();
        let found = one("a.py", &many.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!((found.len(), found[MOST].as_str()), (MOST + 1, "and 15 more; look for them in the diff yourself"));
    }
}
