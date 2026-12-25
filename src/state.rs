//! What Assay knows about a project between runs: `state.json`. memb holds the record that lasts;
//! this file is what the hooks can read in a millisecond.

use crate::depth::Depth;
use crate::files::{self, Lock, now_ms};
use crate::identity::Known;
use crate::project::Repo;
use crate::verdict::Finding;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The last net: after so many failed rounds the user decides, whatever the findings were.
pub const MAX_ROUNDS: u32 = 5;
const KEEP: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The commit at the moment Assay was switched on.
    Start,
    Pass,
    /// Let through by the user.
    Allowed,
}

/// A commit that may be pushed, together with everything before it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cleared {
    pub commit: String,
    pub kind: Kind,
    pub at: u64,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub depth: Option<Depth>,
    #[serde(default)]
    pub reason: String,
}

/// Why going on alone leads nowhere, so that the user is asked. The number names the finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The agent disputed it twice, and the auditor did not agree twice.
    Disagreement(String),
    /// Two repairs did not hold.
    CameBack(String),
    /// Too many failed rounds.
    Rounds,
}

impl Why {
    pub fn text(&self) -> String {
        match self {
            Self::Disagreement(id) => format!("disagreement: {id} was disputed twice, and the auditor upheld it twice"),
            Self::CameBack(id) => format!("it came back: two repairs of {id} did not hold"),
            Self::Rounds => format!("{MAX_ROUNDS} rounds in a row found something that blocks"),
        }
    }
}

/// A finding with what became of the answers to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tracked {
    #[serde(flatten)]
    pub finding: Finding,
    /// Repairs that did not work.
    #[serde(default)]
    pub tries: u32,
    /// Disputes the auditor did not agree with.
    #[serde(default)]
    pub upheld: u32,
    /// The number it had before it was repaired and came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

impl Tracked {
    pub fn new(finding: Finding) -> Self {
        Self { finding, tries: 0, upheld: 0, was: None }
    }
}

/// Failed audits that belong together, until one passes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chain {
    pub base: String,
    pub branch: Option<String>,
    pub head: String,
    pub round: u32,
    /// What still blocks.
    pub findings: Vec<Tracked>,
    /// What was repaired on the way: it may come back.
    #[serde(default)]
    pub fixed: Vec<Tracked>,
    /// Nothing more happens by itself: the user is asked.
    #[serde(default)]
    pub stopped: Option<Why>,
    /// Every number used so far.
    #[serde(default)]
    pub used: Vec<String>,
    #[serde(default)]
    pub release: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Wanted {
    pub commit: String,
    pub branch: Option<String>,
    pub folder: String,
    pub at: u64,
    #[serde(default)]
    pub deep: bool,
    /// Everything since the last release.
    #[serde(default)]
    pub release: bool,
    /// Asked for by hand: no waiting for more commits.
    #[serde(default)]
    pub by_hand: bool,
    /// The chat that made the commit or asked for the audit.
    #[serde(default)]
    pub chat: String,
    /// Files that were not committed at that moment.
    #[serde(default)]
    pub uncommitted: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Pass,
    Fail,
    /// An auditor ran, but what it gave does not count. Push stays closed.
    NoResult,
    /// No audit could take place. Push is open: a broken safety net holds nobody up.
    Broken,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outcome {
    pub commit: String,
    /// Earlier commits that were waiting and are part of the same audit.
    #[serde(default)]
    pub with: Vec<String>,
    pub end: End,
    /// What the working agent reads.
    pub text: String,
    pub at: u64,
    #[serde(default)]
    pub release: bool,
    #[serde(default)]
    pub delivered: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub cleared: Vec<Cleared>,
    #[serde(default)]
    pub chains: Vec<Chain>,
    #[serde(default)]
    pub wanted: Vec<Wanted>,
    #[serde(default)]
    pub outcomes: Vec<Outcome>,
    /// Working copy -> the commit last seen there.
    #[serde(default)]
    pub seen: BTreeMap<String, String>,
    /// The commit that is being audited now, and since when.
    #[serde(default)]
    pub running: Option<(String, u64)>,
    /// Commits somebody tried to push since the last pass: the next pass wakes the agent.
    #[serde(default)]
    pub push_waits: Vec<String>,
    /// The house rules that applied to the last commit that passed.
    #[serde(default)]
    pub house_rules: Option<String>,
    /// The identity and the run card at that moment. No commit holds them, so without this nobody could
    /// tell that they were changed.
    #[serde(default)]
    pub known: Option<Known>,
}

fn path(dir: &Path) -> std::path::PathBuf {
    dir.join("state.json")
}

impl State {
    pub fn read(dir: &Path) -> Result<Self, String> {
        Ok(files::read_json(&path(dir))?.unwrap_or_default())
    }

    pub fn change<T>(dir: &Path, change: impl FnOnce(&mut Self) -> T) -> Result<T, String> {
        let _lock = Lock::wait(&dir.join("state.lock"))?;
        let mut state = Self::read(dir)?;
        let out = change(&mut state);
        fn trim<T>(list: &mut Vec<T>) {
            list.drain(..list.len().saturating_sub(KEEP));
        }
        trim(&mut state.cleared);
        trim(&mut state.chains);
        trim(&mut state.outcomes);
        trim(&mut state.push_waits);
        files::write_json(&path(dir), &state)?;
        Ok(out)
    }

    /// The commits up to `head` that nobody has cleared or published yet, newest first.
    pub fn unchecked(&self, repo: &Repo, head: &str) -> Result<Vec<String>, String> {
        let mut args = vec!["rev-list", "--topo-order", "--ignore-missing", head, "--not", "--remotes"];
        args.extend(self.cleared.iter().map(|c| c.commit.as_str()));
        Ok(repo.git(&args)?.lines().map(str::to_owned).collect())
    }

    /// Why nothing is left to check at `head`, when it was not cleared itself.
    pub fn how_open(&self, repo: &Repo, head: &str) -> &'static str {
        if self.cleared.iter().any(|c| repo.is_ancestor(head, &c.commit)) {
            "part of what was settled before"
        } else {
            "it is published already, without a pass"
        }
    }

    pub fn clear(&mut self, commit: &str, kind: Kind, base: &str, depth: Option<Depth>, reason: &str) {
        self.cleared.retain(|c| c.commit != commit);
        self.cleared.push(Cleared {
            commit: commit.into(),
            kind,
            at: now_ms(),
            base: base.into(),
            depth,
            reason: reason.into(),
        });
    }

    /// The failed audits that `head` continues: it was built on top of them, or it replaces them on
    /// the same branch (an amended commit).
    pub fn chain(&self, repo: &Repo, head: &str, base: &str, branch: Option<&str>) -> Option<usize> {
        self.chains
            .iter()
            .rposition(|c| repo.is_ancestor(&c.head, head))
            .or_else(|| self.chains.iter().rposition(|c| c.base == base && c.branch.as_deref() == branch))
    }

    pub fn outcome(&self, commit: &str) -> Option<&Outcome> {
        self.outcomes.iter().rev().find(|o| o.commit == commit)
    }
}

/// The commit just before the unchecked ones, along the main line; nothing at the very beginning.
pub fn base_of(repo: &Repo, unchecked: &[String]) -> Option<String> {
    let mut at = unchecked.first()?.clone();
    loop {
        let parent = repo.commit(&format!("{at}^1")).ok()?;
        if !unchecked.contains(&parent) {
            return Some(parent);
        }
        at = parent;
    }
}

/// Git's name for "nothing at all", to compare a first commit with.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
