//! Verdicts and findings as nodes in memb, and the outbox for those that cannot be saved now.

use crate::audit::describe;
use crate::auditor::Report;
use crate::depth::Depth;
use crate::files::{self, cut, now_ms};
use crate::identity::Known;
use crate::memb::{Memb, Node, Pocket};
use crate::project::{Project, Repo, short};
use crate::verdict::{Decision, Finding, Ruled, is_quoted};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize)]
pub struct Record {
    id: String,
    pocket: String,
    verdict: Value,
    findings: Vec<(Finding, Value)>,
    /// Earlier findings that were settled: the finding, its new state and why.
    settled: Vec<(Finding, String, String)>,
}

fn outbox() -> PathBuf {
    files::home().join("outbox")
}

impl Record {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &str,
        project: &Project,
        repo: &Repo,
        commit: &str,
        base: &str,
        round: u32,
        depth: Depth,
        decision: &Decision,
        known: &Known,
        report: &Report,
        seconds: u64,
        release: bool,
    ) -> Self {
        let result = if decision.pass { "pass" } else { "fail" };
        let tree = repo.git(&["rev-parse", &format!("{commit}^{{tree}}")]).unwrap_or_default();
        let subject = repo.subject(commit);
        let mut desc = decision.summary.trim().to_owned();
        for f in decision.still_open.iter().chain(&decision.fresh) {
            desc += &format!("\n- {} {:?} {}: {}", f.id, f.severity, f.category.name(), f.summary);
        }
        if !decision.changes.is_empty() {
            desc += &format!("\nAssay changed: {}", decision.changes.join("; "));
        }
        let judged: Vec<Value> =
            known.layers.iter().take(5).map(|l| json!({"to": l.node, "label": "judged by"})).collect();
        let verdict = json!({
            "form": "assay-verdict",
            "title": cut(&format!("{result} {}, round {round}: {subject}", short(commit)), 160),
            "desc": cut(&desc, 4000),
            "edges": judged,
            "properties": {
                "result": result, "commit": commit, "base": base, "tree": tree, "round": round, "depth": depth.name(),
                "version": env!("CARGO_PKG_VERSION"), "not_checked": cut(&decision.not_checked, 1900), "audit": id,
                "at": now_ms(), "cost_usd": (report.cost * 1e5).round() / 1e5, "seconds": seconds, "turns": report.turns,
                "largest_request": report.largest, "commands": report.ran.len(), "release": release,
            }
        });
        let findings = decision
            .fresh
            .iter()
            .map(|f| {
                let layer = known.layers.iter().find(|l| !f.quote.is_empty() && is_quoted(&f.quote, &l.markdown()));
                let edges: Vec<Value> = layer.map(|l| json!({"to": l.node, "label": "breaks"})).into_iter().collect();
                // A remark asks for nothing, but it is not settled either.
                let mut node = json!({
                    "form": "assay-finding",
                    "title": cut(&format!("{} {}: {}", f.id, short(commit), f.summary), 160),
                    "desc": cut(describe(f).trim(), 1950),
                    "edges": edges,
                    "properties": {
                        "severity": f.severity, "category": f.category, "file": cut(&f.file, 500), "line": f.line,
                        "seen": cut(&f.seen, 1450), "state": "open", "number": f.id, "audit": id, "blocks": f.blocks(),
                        "pre_existing": f.pre_existing, "round": round,
                    }
                });
                if !f.quote.is_empty() {
                    node["properties"]["quote"] = json!(cut(&f.quote, 480));
                }
                (f.clone(), node)
            })
            .collect();
        let settled = decision
            .rulings
            .iter()
            .filter_map(|r| {
                let state = match r.state {
                    Ruled::Fixed => "fixed",
                    Ruled::Withdrawn => "withdrawn",
                    Ruled::Open => return None,
                };
                Some((r.id.clone(), state, r.note.clone()))
            })
            .filter_map(|(id, state, note)| Some((find(decision, &id)?, state.to_owned(), cut(&note, 1000))))
            .collect();
        Self { id: id.into(), pocket: project.pocket(), verdict, findings, settled }
    }

    /// Saves it, or puts it into the outbox and gives the reason.
    pub fn save_or_wait(&self, read_only: Option<String>) -> Option<String> {
        let saved = match read_only {
            Some(why) => Err(why),
            None => Memb::start().and_then(|mut memb| self.save(&mut memb)),
        };
        let why = saved.err()?;
        if let Err(e) = files::write_json(&outbox().join(format!("{}.json", self.id)), self) {
            files::note_error("outbox", &e);
        }
        Some(why)
    }

    /// Writes what is not there yet, so that a second try after half a success adds nothing twice.
    fn save(&self, memb: &mut Memb) -> Result<(), String> {
        if let Pocket::ReadOnly(why) = memb.pocket(&self.pocket)? {
            return Err(why);
        }
        let there = memb.nodes(&self.pocket)?;
        let of = |form: &str, audit: &str, number: &str| {
            there
                .iter()
                .find(|n| n.form == form && n.text("audit") == audit && n.text("number") == number)
                .map(|n: &Node| n.id)
        };
        let verdict = match of("assay-verdict", &self.id, "") {
            Some(id) => id,
            None => memb.remember(&self.pocket, self.verdict.clone())?,
        };
        for (finding, node) in &self.findings {
            if of("assay-finding", &self.id, &finding.id).is_some() {
                continue;
            }
            let mut node = node.clone();
            if let Some(edges) = node["edges"].as_array_mut() {
                edges.push(json!({"to": verdict, "label": "found in"}));
            }
            memb.remember(&self.pocket, node)?;
        }
        for (finding, state, note) in &self.settled {
            if let Some(id) = of("assay-finding", &finding.audit, &finding.id) {
                memb.call("update", json!({"pocket": self.pocket, "id": id, "properties": {"state": state, "ruling": note, "settled_by": self.id}}))?;
            }
        }
        Ok(())
    }
}

/// An earlier finding by its number; `decide` keeps them with the rulings.
fn find(decision: &Decision, id: &str) -> Option<Finding> {
    decision.settled.iter().find(|f| f.id == id).cloned()
}

pub fn waiting() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(outbox())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    all.sort();
    all
}

/// Saves what waited, oldest first. What still cannot be saved stays.
pub fn empty_outbox(memb: &mut Memb) -> usize {
    let mut saved = 0;
    if waiting().is_empty() {
        return 0;
    }
    let Ok(_lock) = files::Lock::wait(&files::home().join("outbox.lock")) else { return 0 };
    for path in waiting() {
        let record = files::read_json::<Record>(&path).ok().flatten();
        if let Some(record) = record
            && record.save(memb).is_ok()
        {
            let _ = std::fs::remove_file(&path);
            saved += 1;
        }
    }
    saved
}
