//! Whether a verdict counts, and what it says. The auditor proposes; these rules decide.

use crate::depth::{Depth, Effort, effort};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SCHEMA: &str = include_str!("../assets/verdict.schema.json");
const MOST_FINDINGS: usize = 50;
const LEAST_EVIDENCE: usize = 10;
/// A shorter quote could be found in any text.
const LEAST_QUOTE: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    P0,
    P1,
    P2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Correctness,
    Security,
    Outcome,
    TestFidelity,
    Regression,
    Standards,
    Identity,
    Experience,
}

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Self::Correctness => "correctness",
            Self::Security => "security",
            Self::Outcome => "outcome",
            Self::TestFidelity => "test-fidelity",
            Self::Regression => "regression",
            Self::Standards => "standards",
            Self::Identity => "identity",
            Self::Experience => "experience",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub category: Category,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub line: i64,
    /// The line itself, by which its number is found.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    pub summary: String,
    pub seen: String,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub pre_existing: bool,
    #[serde(default)]
    pub stops_person: bool,
    /// The audit that found it: with the number, its name in memb.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audit: String,
}

impl Finding {
    pub fn blocks(&self) -> bool {
        self.severity != Severity::P2 && !self.pre_existing
    }

    /// Corrects the number of the line from its text: a reader of case files and diffs easily gives
    /// the number it had there.
    pub fn locate(&mut self, source: Option<&str>) {
        let Some(source) = source else {
            self.line = 0;
            return;
        };
        let plain = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let wanted =
            plain(self.code.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim_start_matches(['+', '-']));
        let lines: Vec<String> = source.lines().map(plain).collect();
        let places = |test: &dyn Fn(&String) -> bool| {
            lines
                .iter()
                .enumerate()
                .filter(|(_, l)| test(l))
                .map(|(n, _)| n as i64 + 1)
                .min_by_key(|n| (n - self.line).abs())
        };
        let found = if wanted.is_empty() {
            None
        } else {
            places(&|l| *l == wanted).or_else(|| places(&|l| wanted.len() > 8 && l.contains(&wanted)))
        };
        self.line = found.unwrap_or(if self.line > lines.len() as i64 { 0 } else { self.line });
    }

    /// Whether this is the same mistake at the same line, whatever its number and its words. Without a
    /// line there is nothing to tell two findings apart.
    pub fn is_same(&self, other: &Self) -> bool {
        let line = |f: &Self| -> String {
            let first = f.code.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
            first.trim_start_matches(['+', '-']).split_whitespace().collect()
        };
        self.file == other.file
            && self.category == other.category
            && !line(self).is_empty()
            && line(self) == line(other)
    }

    pub fn place(&self) -> String {
        match (self.file.as_str(), self.line) {
            ("", _) => String::new(),
            (file, line) if line > 0 => format!("{file}:{line}"),
            (file, _) => file.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ruled {
    Fixed,
    Open,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ruling {
    pub id: String,
    pub state: Ruled,
    pub note: String,
}

/// What the auditor handed in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
    pub result: String,
    pub summary: String,
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub rulings: Vec<Ruling>,
    #[serde(default)]
    pub checked: Vec<String>,
    #[serde(default)]
    pub not_checked: String,
}

/// What a verdict is held against.
pub struct Facts<'a> {
    /// The findings of earlier rounds that are still open.
    pub open: &'a [Finding],
    /// Every number used so far in these rounds.
    pub used: &'a [String],
    pub identity: &'a str,
    /// Files changed since the round before; nothing when there was none.
    pub changed: Option<&'a [String]>,
}

/// A verdict that counts.
#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub pass: bool,
    pub summary: String,
    pub fresh: Vec<Finding>,
    /// Earlier findings that were not settled.
    pub still_open: Vec<Finding>,
    /// Earlier findings that were fixed or withdrawn.
    pub settled: Vec<Finding>,
    pub rulings: Vec<Ruling>,
    pub not_checked: String,
    /// Where Assay did not take the auditor's word.
    pub changes: Vec<String>,
}

/// Applies the rules. The error lists what the auditor must put right.
pub fn decide(verdict: Verdict, facts: &Facts) -> Result<Decision, Vec<String>> {
    let mut wrong = Vec::new();
    let mut changes = Vec::new();
    if !matches!(verdict.result.as_str(), "pass" | "fail") {
        wrong.push("result must be pass or fail".to_owned());
    }
    if verdict.findings.len() > MOST_FINDINGS {
        wrong.push(format!("at most {MOST_FINDINGS} findings: put the same mistake in several places into one"));
    }
    for open in facts.open {
        match verdict.rulings.iter().filter(|r| r.id == open.id).count() {
            1 => {}
            0 => wrong.push(format!("rulings: say for {} whether it is fixed, open or withdrawn", open.id)),
            _ => wrong.push(format!("rulings: {} is ruled on more than once", open.id)),
        }
    }
    let is_open = |id: &str| facts.open.iter().any(|f| f.id == id);
    for ruling in &verdict.rulings {
        if !is_open(&ruling.id) {
            // Harmless, and round 1 has no findings to rule on.
            changes.push(format!("a ruling on {}, which is not an open finding, was left out", ruling.id));
        } else if ruling.note.trim().len() < LEAST_EVIDENCE {
            wrong.push(format!("rulings: give the evidence for {}", ruling.id));
        }
    }
    let rulings: Vec<Ruling> = verdict.rulings.into_iter().filter(|r| is_open(&r.id)).collect();
    let (still_open, settled): (Vec<Finding>, Vec<Finding>) =
        facts.open.iter().cloned().partition(|f| rulings.iter().any(|r| r.id == f.id && r.state == Ruled::Open));

    let mut taken: BTreeSet<String> = facts.used.iter().cloned().collect();
    let mut fresh = Vec::new();
    for mut f in verdict.findings {
        if still_open.iter().any(|o| o.id == f.id) {
            continue; // told again, and already there
        }
        if f.summary.trim().is_empty() {
            wrong.push(format!("{}: the summary is empty", f.id));
        }
        if f.seen.trim().len() < LEAST_EVIDENCE {
            wrong.push(format!("{}: `seen` must say what you did and what happened", f.id));
        }
        f.file = f.file.trim().replace('\\', "/").trim_start_matches("./").to_owned();
        f.line = f.line.max(0);
        if !is_number(&f.id) || taken.contains(&f.id) {
            f.id = (1..).map(|n| format!("F{n}")).find(|id| !taken.contains(id)).unwrap_or_default();
        }
        taken.insert(f.id.clone());
        fresh.push(f);
    }
    // Checked before anything is made lighter: did the auditor mean what the findings say?
    let blocked = !still_open.iter().chain(&fresh).any(Finding::blocks);
    match (verdict.result.as_str(), blocked) {
        ("fail", true) => wrong.push(
            "a fail needs at least one P0 or P1 that is not pre_existing; if nothing blocks, the result is pass".into(),
        ),
        ("pass", false) => {
            wrong.push(
                "a pass cannot carry a P0 or P1: the result is fail, or the finding is a P2 or pre_existing".into(),
            );
        }
        _ => {}
    }
    if !wrong.is_empty() {
        return Err(wrong);
    }

    for f in &mut fresh {
        if f.category == Category::Identity && !is_quoted(&f.quote, facts.identity) {
            if f.blocks() {
                changes.push(format!("{} became a remark: its quote is not in the identity text", f.id));
            }
            f.severity = Severity::P2;
            f.quote.clear();
        }
        if f.category == Category::Experience && f.blocks() && !f.stops_person {
            changes.push(format!("{} became a remark: it is an impression and stops nobody", f.id));
            f.severity = Severity::P2;
        }
        // A P0 is worth stopping for whenever it is found.
        if let Some(changed) = facts.changed
            && f.severity == Severity::P1
            && f.blocks()
            && !f.file.is_empty()
            && !changed.contains(&f.file)
        {
            changes.push(format!("{} does not block: {} has not changed since the last round", f.id, f.file));
            f.pre_existing = true;
        }
    }
    Ok(Decision {
        pass: !still_open.iter().chain(&fresh).any(Finding::blocks),
        summary: verdict.summary,
        fresh,
        still_open,
        settled,
        rulings,
        not_checked: verdict.not_checked,
        changes,
    })
}

fn is_number(id: &str) -> bool {
    id.strip_prefix('F')
        .is_some_and(|n| !n.is_empty() && n.len() <= 4 && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Letters and single spaces only matter: a quote survives markdown marks and line breaks.
fn words(text: &str) -> String {
    let kept: String = text
        .chars()
        .map(|c| match c {
            '*' | '`' | '_' | '"' | '“' | '”' | '#' | '>' => ' ',
            '’' | '‘' => '\'',
            c => c,
        })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn is_quoted(quote: &str, identity: &str) -> bool {
    let quote = words(quote);
    let quote = quote.trim_start_matches(|c: char| !c.is_alphanumeric()).trim_end_matches(['.', ',', ';']);
    quote.len() >= LEAST_QUOTE && words(identity).contains(quote)
}

/// A command the auditor ran.
#[derive(Debug, Clone, Serialize)]
pub struct Ran {
    pub command: String,
    pub ok: bool,
}

/// Why a pass at this depth is not believed, if so.
pub fn missing_work(depth: Depth, ran: &[Ran], used_browser: bool) -> Option<String> {
    let best = ran.iter().filter(|r| r.ok).map(|r| effort(&r.command)).max().unwrap_or(Effort::Looked);
    match depth {
        Depth::Read => None,
        Depth::Test if best >= Effort::Tested || used_browser => None,
        Depth::Test => Some("the auditor passed it without running a single test or program".into()),
        Depth::Journey if best == Effort::Used || used_browser => None,
        Depth::Journey => Some("people see this change, and the auditor passed it without using the software".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: &str = "# Voice\n- **Every error** names\n  the fix.\n- No exclamation marks in messages.";

    fn finding(id: &str, severity: Severity, category: Category) -> Finding {
        Finding {
            id: id.into(),
            severity,
            category,
            file: "src/a.rs".into(),
            line: 3,
            code: String::new(),
            summary: "it breaks".into(),
            seen: "ran it with 0 and it crashed".into(),
            quote: String::new(),
            pre_existing: false,
            stops_person: false,
            audit: String::new(),
        }
    }
    fn verdict(result: &str, findings: Vec<Finding>) -> Verdict {
        Verdict {
            result: result.into(),
            summary: "s".into(),
            findings,
            rulings: vec![],
            checked: vec![],
            not_checked: String::new(),
        }
    }
    fn first() -> Facts<'static> {
        Facts { open: &[], used: &[], identity: IDENTITY, changed: None }
    }
    fn rule(id: &str, state: Ruled) -> Ruling {
        Ruling { id: id.into(), state, note: "ran the command again".into() }
    }

    #[test]
    fn a_result_must_agree_with_its_findings() {
        use Category::Correctness as C;
        assert!(decide(verdict("pass", vec![]), &first()).unwrap().pass);
        assert!(decide(verdict("pass", vec![finding("F1", Severity::P2, C)]), &first()).unwrap().pass);
        assert!(!decide(verdict("fail", vec![finding("F1", Severity::P1, C)]), &first()).unwrap().pass);
        for (result, findings) in [
            ("fail", vec![]),
            ("fail", vec![finding("F1", Severity::P2, C)]),
            ("fail", vec![Finding { pre_existing: true, ..finding("F1", Severity::P0, C) }]),
            ("pass", vec![finding("F1", Severity::P1, C)]),
            ("maybe", vec![]),
        ] {
            assert!(decide(verdict(result, findings), &first()).is_err(), "{result}");
        }
        let no_evidence = Finding { seen: "bad".into(), ..finding("F1", Severity::P1, C) };
        assert!(decide(verdict("fail", vec![no_evidence]), &first()).is_err());
    }

    #[test]
    fn a_line_is_found_by_its_text() {
        let source = "def a():\n    return 1\n\ndef b():\n    return 1\n    if q > BULK:\n";
        let at = |line: i64, code: &str| {
            let mut f = Finding { line, code: code.into(), ..finding("F1", Severity::P1, Category::Correctness) };
            f.locate(Some(source));
            f.line
        };
        assert_eq!(at(43, "+    if q > BULK:"), 6);
        assert_eq!(at(4, "return 1"), 5, "the nearest of two");
        assert_eq!(at(1, "return 1"), 2);
        assert_eq!(at(5, "gone from here"), 5, "a possible number stays");
        assert_eq!(at(99, ""), 0, "an impossible one does not");
        let mut f = finding("F1", Severity::P1, Category::Correctness);
        f.locate(None);
        assert_eq!(f.line, 0);
    }

    /// A4 in the plan.
    #[test]
    fn an_invented_quote_becomes_a_remark() {
        let with = |quote: &str| Finding { quote: quote.into(), ..finding("F1", Severity::P1, Category::Identity) };
        for real in
            ["Every error names the fix.", "- **Every error** names the fix", "no exclamation marks in messages"]
        {
            assert!(!decide(verdict("fail", vec![with(real)]), &first()).unwrap().pass, "{real}");
        }
        for invented in ["Errors must be friendly and warm", "", "the fix", "Every error names a fix."] {
            let decision = decide(verdict("fail", vec![with(invented)]), &first()).unwrap();
            assert!(decision.pass && decision.fresh[0].severity == Severity::P2, "{invented}");
            assert_eq!(decision.changes.len(), 1);
        }
    }

    #[test]
    fn an_impression_blocks_only_when_it_stops_someone() {
        let f = finding("F1", Severity::P1, Category::Experience);
        assert!(decide(verdict("fail", vec![f.clone()]), &first()).unwrap().pass);
        let stops = Finding { stops_person: true, ..f };
        assert!(!decide(verdict("fail", vec![stops]), &first()).unwrap().pass);
    }

    #[test]
    fn later_rounds_rule_on_every_open_finding() {
        let open = [finding("F1", Severity::P1, Category::Correctness), finding("F2", Severity::P1, Category::Outcome)];
        let used = ["F1".to_owned(), "F2".to_owned()];
        let changed = ["src/a.rs".to_owned()];
        let facts = Facts { open: &open, used: &used, identity: "", changed: Some(&changed) };
        let with = |result: &str, rulings: Vec<Ruling>, findings: Vec<Finding>| Verdict {
            rulings,
            ..verdict(result, findings)
        };
        // One is not answered.
        assert!(decide(with("pass", vec![rule("F1", Ruled::Fixed)], vec![]), &facts).is_err());
        let settled = vec![rule("F1", Ruled::Fixed), rule("F2", Ruled::Withdrawn)];
        assert!(decide(with("pass", settled.clone(), vec![]), &facts).unwrap().pass);
        // One is still open: a pass is a contradiction and a fail needs no new finding.
        let half = vec![rule("F1", Ruled::Open), rule("F2", Ruled::Fixed)];
        assert!(decide(with("pass", half.clone(), vec![]), &facts).is_err());
        let decision =
            decide(with("fail", half, vec![finding("F1", Severity::P1, Category::Correctness)]), &facts).unwrap();
        assert_eq!((decision.pass, decision.still_open.len(), decision.fresh.len()), (false, 1, 0));
        // A number that was used before is not used again.
        let decision =
            decide(with("fail", settled.clone(), vec![finding("F1", Severity::P1, Category::Correctness)]), &facts)
                .unwrap();
        assert_eq!(decision.fresh[0].id, "F3");
        // Code nobody touched since does not hold up the repair, unless it is a P0.
        let elsewhere =
            |severity| Finding { file: "src/b.rs".into(), ..finding("F9", severity, Category::Correctness) };
        assert!(decide(with("fail", settled.clone(), vec![elsewhere(Severity::P1)]), &facts).unwrap().pass);
        assert!(!decide(with("fail", settled, vec![elsewhere(Severity::P0)]), &facts).unwrap().pass);
    }

    /// A5 in the plan.
    #[test]
    fn a_pass_without_the_work_is_refused() {
        let ran = |command: &str, ok| Ran { command: command.into(), ok };
        let looked = [ran("git diff", true), ran("Get-Content a.py", true)];
        let tested = [ran("python -m pytest -q", true)];
        let used = [ran("python app.py add 3", true)];
        let failed = [ran("python app.py add 3", false)];
        assert!(missing_work(Depth::Read, &[], false).is_none());
        for depth in [Depth::Test, Depth::Journey] {
            assert!(missing_work(depth, &[], false).is_some());
            assert!(missing_work(depth, &looked, false).is_some());
            assert!(missing_work(depth, &failed, false).is_some());
            assert!(missing_work(depth, &used, false).is_none());
            assert!(missing_work(depth, &looked, true).is_none());
        }
        assert!(missing_work(Depth::Test, &tested, false).is_none());
        assert!(missing_work(Depth::Journey, &tested, false).is_some());
    }
}
