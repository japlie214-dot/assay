//! What the audits found and what they cost, counted from memb.

use crate::memb::{Memb, Node};
use crate::project::Project;
use crate::state::{Kind, State};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn show(project: &Project, as_json: bool) -> Result<(), String> {
    let nodes = Memb::start()?.nodes(&project.pocket())?;
    let allowed = State::read(&project.dir())?.cleared.iter().filter(|c| c.kind == Kind::Allowed).count();
    let s = count(&nodes, allowed);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if s["audits"] == 0 {
        println!("No audit of {} has been saved yet.", project.name);
        return Ok(());
    }
    let share = |v: &Value| v.as_f64().map_or("none yet".into(), |n| format!("{:.0}%", n * 100.0));
    println!("{}: {} audits", project.name, s["audits"]);
    println!("  passed in the first round   {}", share(&s["first_round_pass"]));
    println!(
        "  rounds until a pass         {}",
        s["rounds_to_pass"].as_f64().map_or("none yet".into(), |n| format!("{n:.1} on average"))
    );
    println!("  let through without a pass  {}", s["allowed"]);
    println!("  problems that blocked       {}", s["blocking"]);
    println!("  of those, taken back        {} ({})", s["withdrawn"], share(&s["withdrawn_share"]));
    println!("  remarks                     {}", s["remarks"]);
    println!(
        "  cost of one audit           ${:.3}, {} in the middle, the slowest {}",
        s["cost_per_audit"].as_f64().unwrap_or(0.0),
        minutes(&s["seconds_median"]),
        minutes(&s["seconds_max"])
    );
    println!("  cost of all                 ${:.2}", s["cost_total"].as_f64().unwrap_or(0.0));
    for (title, key) in [("By category", "by_category"), ("Identity lines broken, by layer", "by_layer")] {
        let Some(map) = s[key].as_object().filter(|m| !m.is_empty()) else { continue };
        println!("{title}");
        let mut rows: Vec<(&String, u64)> = map.iter().map(|(k, v)| (k, v.as_u64().unwrap_or(0))).collect();
        rows.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), k.to_owned()));
        for (name, n) in rows {
            println!("  {name:<27} {n}");
        }
    }
    if let Some(again) = s["comes_back"].as_array().filter(|a| !a.is_empty()) {
        println!("Found three times or more; worth a lesson in memb, if you agree");
        for item in again {
            println!(
                "  {} in {}: {} times",
                item["category"].as_str().unwrap_or(""),
                item["file"].as_str().unwrap_or(""),
                item["times"]
            );
        }
    }
    Ok(())
}

fn minutes(v: &Value) -> String {
    let s = v.as_u64().unwrap_or(0);
    if s < 120 { format!("{s} s") } else { format!("{} min", (s + 30) / 60) }
}

fn count(nodes: &[Node], allowed: usize) -> Value {
    let verdicts: Vec<&Node> = nodes.iter().filter(|n| n.active && n.form == "assay-verdict").collect();
    let findings: Vec<&Node> = nodes.iter().filter(|n| n.active && n.form == "assay-finding").collect();
    let round = |n: &Node| n.properties["round"].as_u64().unwrap_or(1);
    let passed = |n: &&&Node| n.text("result") == "pass";
    let firsts = verdicts.iter().filter(|n| round(n) == 1).count();
    let ratio = |a: usize, b: usize| (b > 0).then(|| (a as f64 / b as f64 * 1000.0).round() / 1000.0);
    let passes: Vec<u64> = verdicts.iter().filter(passed).map(|n| round(n)).collect();
    let mut seconds: Vec<u64> = verdicts.iter().filter_map(|n| n.properties["seconds"].as_u64()).collect();
    seconds.sort_unstable();
    let cost: f64 = verdicts.iter().filter_map(|n| n.properties["cost_usd"].as_f64()).sum();
    let blocking: Vec<&&Node> = findings.iter().filter(|n| n.properties["blocks"] == true).collect();
    let withdrawn = blocking.iter().filter(|n| n.text("state") == "withdrawn").count();
    let (mut categories, mut layers) = (BTreeMap::new(), BTreeMap::new());
    let mut places: BTreeMap<(String, String), usize> = BTreeMap::new();
    for f in &blocking {
        *categories.entry(f.text("category").to_owned()).or_insert(0) += 1;
        if f.text("state") != "withdrawn" {
            *places.entry((f.text("category").into(), f.text("file").into())).or_insert(0) += 1;
        }
    }
    for f in &findings {
        for layer in nodes.iter().filter(|n| n.form == "assay-identity" && f.to.contains(&n.uid)) {
            *layers.entry(layer.text("layer").to_owned()).or_insert(0) += 1;
        }
    }
    let again: Vec<Value> = places
        .into_iter()
        .filter(|((_, file), n)| *n >= 3 && !file.is_empty())
        .map(|((category, file), n)| json!({"category": category, "file": file, "times": n}))
        .collect();
    json!({
        "audits": verdicts.len(),
        "first_round_pass": ratio(verdicts.iter().filter(passed).filter(|n| round(n) == 1).count(), firsts),
        "rounds_to_pass": ratio(passes.iter().sum::<u64>() as usize, passes.len()),
        "allowed": allowed,
        "blocking": blocking.len(),
        "withdrawn": withdrawn,
        "withdrawn_share": ratio(withdrawn, blocking.len()),
        "remarks": findings.len() - blocking.len(),
        "cost_total": (cost * 1e4).round() / 1e4,
        "cost_per_audit": if verdicts.is_empty() { 0.0 } else { (cost / verdicts.len() as f64 * 1e5).round() / 1e5 },
        "seconds_median": seconds.get(seconds.len() / 2),
        "seconds_max": seconds.last(),
        "by_category": categories,
        "by_layer": layers,
        "comes_back": again,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(uid: &str, form: &str, to: &[&str], properties: Value) -> Node {
        let edges: Vec<Value> = to.iter().map(|t| json!({"to": t})).collect();
        Node::from(
            &json!({"uid": uid, "number": 1, "form": form, "status": "active", "edges": edges, "properties": properties}),
        )
    }

    #[test]
    fn numbers_are_counted_from_nodes() {
        let verdict = |result: &str, round: u64, seconds: u64| {
            node(
                "v",
                "assay-verdict",
                &[],
                json!({"result": result, "round": round, "seconds": seconds, "cost_usd": 0.02}),
            )
        };
        let finding = |state: &str, blocks: bool, to: &[&str]| {
            node(
                "f",
                "assay-finding",
                to,
                json!({"state": state, "blocks": blocks, "category": "identity", "file": "a.rs"}),
            )
        };
        let nodes = [
            node("i", "assay-identity", &[], json!({"layer": "voice"})),
            verdict("pass", 1, 60),
            verdict("fail", 1, 90),
            verdict("pass", 2, 30),
            finding("fixed", true, &["i"]),
            finding("withdrawn", true, &["i"]),
            finding("open", false, &[]),
        ];
        let s = count(&nodes, 1);
        assert_eq!(
            (s["audits"].clone(), s["first_round_pass"].clone(), s["rounds_to_pass"].clone()),
            (json!(3), json!(0.5), json!(1.5))
        );
        assert_eq!(
            (s["blocking"].clone(), s["withdrawn_share"].clone(), s["remarks"].clone()),
            (json!(2), json!(0.5), json!(1))
        );
        assert_eq!(
            (s["by_layer"]["voice"].clone(), s["seconds_median"].clone(), s["cost_total"].clone()),
            (json!(2), json!(60), json!(0.06))
        );
        assert_eq!(count(&[], 0)["first_round_pass"], Value::Null);
    }
}
