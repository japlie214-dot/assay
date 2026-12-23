//! Credentials are found by Kingfisher with its own rules, as memb does it. Loading the rules takes
//! seconds, so only the runner does this, never a hook. Nothing is sent anywhere.

use kingfisher_scanner::{RulesDatabase, Scanner, get_builtin_rules};
use std::sync::Arc;

const MASK: &str = "[REDACTED]";

pub struct Masker(Scanner);

impl Masker {
    pub fn load() -> Result<Self, String> {
        let rules = get_builtin_rules(None)
            .and_then(RulesDatabase::from_rule_collection)
            .map_err(|_| "the rules that find credentials could not be loaded")?;
        Ok(Self(Scanner::new(Arc::new(rules))))
    }

    pub fn mask(&self, text: &str) -> Result<String, String> {
        let found = self.0.scan_bytes(text.as_bytes()).map_err(|_| "a text could not be searched for credentials")?;
        Ok(cover(text, found.iter().map(|f| (f.location.start_offset, f.location.end_offset)).collect()))
    }
}

/// Replaces the byte ranges, which may overlap and come in any order.
fn cover(text: &str, mut spans: Vec<(usize, usize)>) -> String {
    spans.sort_unstable();
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (start, end) in spans {
        let start = text.floor_char_boundary(start);
        let end = text.ceil_char_boundary(end);
        if end <= at {
            continue;
        }
        if start >= at {
            out.push_str(&text[at..start]);
            out.push_str(MASK);
        }
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_covered_whole_whatever_their_order() {
        assert_eq!(cover("abcdefgh", vec![(5, 6), (1, 3)]), "a[REDACTED]de[REDACTED]gh");
        assert_eq!(cover("abcdefgh", vec![(1, 4), (2, 3), (3, 6)]), "a[REDACTED]gh");
        assert_eq!(cover("aéb", vec![(2, 3)]), "a[REDACTED]b");
    }

    #[test]
    fn invented_keys_are_masked_and_words_are_not() {
        let masker = Masker::load().unwrap();
        // In two halves, so that this file itself holds nothing that looks like a key.
        let key = format!("{}{}", "AKIA", "Q3EGRT7NPLX5VZ2M");
        let token = format!("{}{}", "ghp_", "R8vK2mZq7LwT4xNc9YbJ3sHd6FgPa1Ue5Xo0");
        assert_eq!(masker.mask(&format!("naïve {key} and {token}.")).unwrap(), "naïve [REDACTED] and [REDACTED].");
        let plain = "The commit 3f786850e387550fdab836ed7e6dc881de23001b is fine";
        assert_eq!(masker.mask(plain).unwrap(), plain);
    }
}
