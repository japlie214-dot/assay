//! What the project wants to be, and how to run it: read from memb, written only when the user asks.

use crate::files;
use crate::memb::Node;
use crate::project::Project;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const LAYERS: [&str; 5] = ["soul", "craft", "voice", "glossary", "ui"];
pub const MOST_BYTES: usize = 4096;
/// Every session pays for it.
pub const GOOD_CHARS: usize = 1500;
const MOST_CHECKS: usize = 12;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub layer: String,
    pub text: String,
    pub checks: Vec<String>,
    /// File patterns that load it; empty means always.
    pub applies_to: Vec<String>,
    pub node: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Card {
    pub about: String,
    pub start: String,
    pub tests: String,
    pub never: String,
    pub house_rules: String,
    pub browser: bool,
    pub approved: bool,
    pub node: u64,
}

/// Both, as last read from memb. Kept next to the state so that a hook need not wait for memb.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Known {
    pub layers: Vec<Layer>,
    pub card: Option<Card>,
}

impl Known {
    pub fn from_nodes(nodes: &[Node]) -> Self {
        let mut known = Self::default();
        for name in LAYERS {
            let newest = nodes
                .iter()
                .filter(|n| n.active && n.form == "assay-identity" && n.text("layer") == name)
                .max_by_key(|n| (n.updated, n.id));
            if let Some(n) = newest {
                known.layers.push(Layer {
                    layer: name.into(),
                    text: n.desc.clone(),
                    checks: n.list("checks"),
                    applies_to: n.list("applies_to"),
                    node: n.id,
                });
            }
        }
        known.card =
            nodes.iter().filter(|n| n.active && n.form == "assay-runcard").max_by_key(|n| (n.updated, n.id)).map(|n| {
                Card {
                    about: n.desc.clone(),
                    start: n.text("start").into(),
                    tests: n.text("tests").into(),
                    never: n.text("never").into(),
                    house_rules: n.text("house_rules").into(),
                    browser: n.properties["browser"] == true,
                    approved: n.properties["approved"] == true,
                    node: n.id,
                }
            });
        known
    }

    pub fn cached(project: &Project) -> Self {
        files::read_json(&project.dir().join("identity.json")).ok().flatten().unwrap_or_default()
    }

    pub fn cache(&self, project: &Project) {
        if let Err(e) = files::write_json(&project.dir().join("identity.json"), self) {
            files::note_error("identity", &e);
        }
    }

    pub fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.layer == name)
    }

    /// What was changed since `old`, line by line; empty when nothing was.
    pub fn changes_since(&self, old: &Self) -> String {
        let parts = |known: &Self| -> Vec<(String, String)> {
            let mut all: Vec<_> =
                known.layers.iter().map(|l| (format!("Identity, {}", l.title()), l.markdown())).collect();
            if let Some(card) = &known.card {
                // Approving a card changes none of its lines.
                all.push(("Run card".into(), card.markdown()));
            }
            all
        };
        let (before, now) = (parts(old), parts(self));
        let find = |all: &[(String, String)], name: &str| {
            all.iter().find(|(n, _)| n == name).map(|(_, text)| text.clone()).unwrap_or_default()
        };
        let mut names: Vec<&String> = before.iter().chain(&now).map(|(name, _)| name).collect();
        let mut seen = Vec::new();
        names.retain(|n| {
            !seen.contains(n) && {
                seen.push(*n);
                true
            }
        });
        let mut out = String::new();
        for name in names {
            let (was, is) = (find(&before, name), find(&now, name));
            let only = |a: &str, b: &str, sign: &str| -> String {
                let lines = a.lines().filter(|l| !l.trim().is_empty() && !b.lines().any(|o| o.trim() == l.trim()));
                lines.map(|l| format!("{sign} {}\n", l.trim_end())).collect()
            };
            let lines = only(&was, &is, "-") + &only(&is, &was, "+");
            if !lines.is_empty() {
                out += &format!("{name}:\n{lines}\n");
            }
        }
        out.trim_end().to_owned()
    }

    /// All of it as one text: what a quote is looked up in.
    pub fn text(&self) -> String {
        self.layers.iter().map(Layer::markdown).collect::<Vec<_>>().join("\n\n")
    }
}

impl Layer {
    pub fn title(&self) -> String {
        if self.layer == "ui" {
            return "UI".into();
        }
        let mut c = self.layer.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }

    pub fn markdown(&self) -> String {
        let mut out = format!("## {}\n\n{}", self.title(), self.text.trim());
        if !self.checks.is_empty() {
            out += "\n\nChecks, each either true or not:";
            for check in &self.checks {
                out += &format!("\n- {check}");
            }
        }
        out
    }

    /// A layer from a text file: the text, then `## Checks` with a list, and an optional line
    /// `Applies to: pattern, pattern`.
    pub fn parse(layer: &str, text: &str) -> Result<Self, String> {
        if !LAYERS.contains(&layer) {
            return Err(format!("there is no layer {layer}: use one of {}", LAYERS.join(", ")));
        }
        let mut out = Self { layer: layer.into(), ..Self::default() };
        let mut in_checks = false;
        let mut body = Vec::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            if let Some(list) = strip_label(line, "applies to:") {
                out.applies_to =
                    list.split(',').map(|p| p.trim().trim_matches('`').to_owned()).filter(|p| !p.is_empty()).collect();
            } else if line.trim_start_matches('#').trim().eq_ignore_ascii_case("checks") && line.starts_with('#') {
                in_checks = true;
            } else if in_checks && line.starts_with('#') {
                in_checks = false;
                body.push(line);
            } else if in_checks {
                let item = line.trim().trim_start_matches(['-', '*']).trim();
                if !item.is_empty() {
                    out.checks.push(item.to_owned());
                }
            } else {
                body.push(line);
            }
        }
        out.text = body.join("\n").trim().to_owned();
        if out.text.is_empty() {
            return Err("the text is empty".into());
        }
        if out.text.len() > MOST_BYTES {
            return Err(format!(
                "{} bytes of text, and memb holds {MOST_BYTES} in one layer: shorten it",
                out.text.len()
            ));
        }
        if out.checks.len() > MOST_CHECKS {
            return Err(format!(
                "{} checks, and at most {MOST_CHECKS} fit: keep the ones that matter most",
                out.checks.len()
            ));
        }
        Ok(out)
    }

    /// What could be better about it.
    pub fn advice(&self) -> Vec<String> {
        let mut out = Vec::new();
        let chars = self.text.chars().count();
        if chars > GOOD_CHARS {
            out.push(format!("{chars} characters; every session pays for it, so aim for {GOOD_CHARS}"));
        }
        if self.checks.is_empty() && self.layer != "glossary" {
            out.push("no checks: without them an audit has little to hold the software against".into());
        }
        for check in &self.checks {
            if check.split_whitespace().count() < 3 {
                out.push(format!("\"{check}\" is too short to be true or false"));
            }
        }
        if self.layer == "ui" && self.applies_to.is_empty() {
            out.push(
                "no `Applies to:` line, so it loads in every session instead of at the first interface file".into(),
            );
        }
        out
    }

    pub fn node(&self, project: &str, approved_at: &str) -> Value {
        json!({"form": "assay-identity", "title": format!("{} of {project}", self.title()), "desc": self.text,
               "properties": {"layer": self.layer, "checks": self.checks, "applies_to": self.applies_to, "approved_at": approved_at}})
    }

    pub fn applies(&self, path: &str) -> bool {
        self.applies_to.iter().any(|p| matches(p, path))
    }
}

fn strip_label<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let line = line.trim().trim_start_matches("**");
    line.get(..label.len())
        .filter(|l| l.eq_ignore_ascii_case(label))
        .map(|_| line[label.len()..].trim_start_matches("**").trim())
}

impl Card {
    /// A run card from a text file with the headings Start, Tests, Never and House rules, and an
    /// optional line `Browser: yes`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut card = Self::default();
        let mut part = String::new();
        let mut parts: Vec<(String, String)> = vec![(String::new(), String::new())];
        for line in text.trim_start_matches('\u{feff}').lines() {
            if let Some(answer) = strip_label(line, "browser:") {
                card.browser = matches!(answer.to_lowercase().as_str(), "yes" | "true");
                continue;
            }
            // Headings inside a code block are comments of a shell.
            let fenced = parts.last().is_some_and(|(_, t)| t.matches("```").count() % 2 == 1);
            if line.starts_with("## ") && !fenced {
                part = line[3..].trim().to_lowercase();
                parts.push((part.clone(), String::new()));
            } else if let Some(last) = parts.last_mut() {
                last.1 += line;
                last.1.push('\n');
            }
        }
        let _ = part;
        for (name, body) in parts {
            let body = body.trim().to_owned();
            match name.as_str() {
                "" => card.about = body.trim_start_matches(['#', ' ']).to_owned(),
                "start" => card.start = body,
                "tests" => card.tests = body,
                "never" => card.never = body,
                "house rules" => card.house_rules = body,
                other => {
                    return Err(format!(
                        "the run card has a heading \"{other}\": use Start, Tests, Never and House rules"
                    ));
                }
            }
        }
        for (name, body, need) in [
            ("Start", &card.start, true),
            ("Tests", &card.tests, false),
            ("Never", &card.never, true),
            ("House rules", &card.house_rules, false),
        ] {
            if need && body.is_empty() {
                return Err(format!("the run card needs the part \"## {name}\""));
            }
            if body.len() > 2000 {
                return Err(format!("the part {name} has {} bytes, and memb holds 2000", body.len()));
            }
        }
        if card.about.is_empty() {
            card.about = "How to run and test this project.".into();
        }
        Ok(card)
    }

    pub fn node(&self, project: &str) -> Value {
        json!({"form": "assay-runcard", "title": format!("Run card of {project}"), "desc": files::cut(&self.about, MOST_BYTES),
               "properties": {"start": self.start, "tests": self.tests, "never": self.never,
                              "house_rules": self.house_rules, "browser": self.browser, "approved": self.approved}})
    }

    pub fn markdown(&self) -> String {
        let mut out = self.about.clone();
        for (name, body) in
            [("Start", &self.start), ("Tests", &self.tests), ("Never", &self.never), ("House rules", &self.house_rules)]
        {
            if !body.is_empty() {
                out += &format!("\n\n### {name}\n\n{body}");
            }
        }
        out
    }
}

/// `*` within a folder, `**` over folders, `?` one character. A pattern without `/` matches the
/// file name anywhere.
pub fn matches(pattern: &str, path: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p {
            [] => t.is_empty(),
            ['*', '*', '/', rest @ ..] => {
                go(rest, t) || t.iter().enumerate().any(|(i, c)| *c == '/' && go(rest, &t[i + 1..]))
            }
            ['*', '*', rest @ ..] => (0..=t.len()).any(|i| go(rest, &t[i..])),
            ['*', rest @ ..] => (0..=t.len()).take_while(|&i| i == 0 || t[i - 1] != '/').any(|i| go(rest, &t[i..])),
            ['?', rest @ ..] => t.first().is_some_and(|c| *c != '/') && go(rest, &t[1..]),
            [c, rest @ ..] => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    let chars = |s: &str| s.replace('\\', "/").to_lowercase().chars().collect::<Vec<_>>();
    let path = if pattern.contains('/') { path } else { path.rsplit(['/', '\\']).next().unwrap_or(path) };
    go(&chars(pattern.trim_start_matches("./")), &chars(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, path) in [
            ("*.css", "web/a.css"),
            ("src/ui/**", "src/ui/list/a.rs"),
            ("**/*.tsx", "a.tsx"),
            ("**/*.tsx", "web/x/a.tsx"),
            ("web/*.html", "web\\Index.HTML"),
        ] {
            assert!(matches(pattern, path), "{pattern} {path}");
        }
        for (pattern, path) in [("web/*.html", "web/a/b.html"), ("*.css", "a.scss"), ("src/ui/**", "src/uix/a.rs")] {
            assert!(!matches(pattern, path), "{pattern} {path}");
        }
    }

    #[test]
    fn a_layer_is_read_from_a_file_a_person_can_write() {
        let layer = Layer::parse("ui", "# UI\n\nQuiet.\n\nApplies to: `*.css`, web/**\n\n## Checks\n- One accent colour is used.\n* Nothing blinks at all.\n\n## Colours\nGrey.").unwrap();
        assert_eq!(layer.checks, ["One accent colour is used.", "Nothing blinks at all."]);
        assert_eq!(layer.applies_to, ["*.css", "web/**"]);
        assert!(layer.text.ends_with("## Colours\nGrey.") && !layer.text.contains("Applies"));
        assert!(Layer::parse("mood", "x").is_err() && Layer::parse("soul", " ").is_err());
        assert!(Layer::parse("soul", &"x".repeat(5000)).is_err());
    }

    #[test]
    fn a_run_card_needs_start_and_never() {
        let text = "# Run card\nA calculator.\n\nBrowser: yes\n\n## Start\n```\n## not a heading\nrun\n```\n## Never\nNothing.\n";
        let card = Card::parse(text).unwrap();
        assert!(card.browser && !card.approved && card.start.contains("## not a heading"));
        assert!(Card::parse("## Start\nrun").unwrap_err().contains("Never"));
        assert!(Card::parse("## Start\nrun\n## Never\nx\n## Other\ny").is_err());
    }
}
