use crate::{
    Verify, engine,
    git::{git, safe_path},
    rules::IDS,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    name: String,
    #[serde(default)]
    before: BTreeMap<String, String>,
    #[serde(default)]
    edits: BTreeMap<String, Option<String>>,
    #[serde(default)]
    scope: Vec<String>,
    #[serde(default)]
    report: Option<String>,
    expected_verdict: String,
    expected_rules: Vec<String>,
    forbidden_rules: Vec<String>,
}

fn write(root: &Path, path: &str, data: Option<&str>) -> Result<()> {
    ensure!(
        safe_path(path) && !path.contains(['\\', ':']),
        "invalid fixture path"
    );
    let p = root.join(path);
    if let Some(text) = data {
        fs::create_dir_all(p.parent().context("invalid path")?)?;
        fs::write(p, text)?;
    } else {
        fs::remove_file(p)?;
    }
    Ok(())
}
fn score(a: usize, b: usize) -> f64 {
    if b == 0 { 0.0 } else { a as f64 / b as f64 }
}

pub fn run(fixtures: &Path, out: &Path, path: &Path) -> Result<u8> {
    let cases: Vec<Fixture> = serde_json::from_slice(&fs::read(fixtures)?)?;
    ensure!(!cases.is_empty(), "empty corpus");
    let db = Store::open(path)?;
    ensure!(!db.owns(out), "output would overwrite database");
    let (mut tp, mut fp, mut tn, mut fn_count) = (0, 0, 0, 0);
    let mut times = Vec::new();
    let mut results = Vec::new();
    let mut failed = 0;
    for f in &cases {
        ensure!(
            f.expected_rules
                .iter()
                .chain(&f.forbidden_rules)
                .all(|id| IDS.contains(&id.as_str())),
            "unknown rule in fixture"
        );
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        git(root, &["init", "-q", "-b", "main"])?;
        for (name, text) in &f.before {
            write(root, name, Some(text))?
        }
        git(root, &["add", "-f", "--all"])?;
        git(
            root,
            &[
                "-c",
                "user.name=TraceDiff",
                "-c",
                "user.email=fixtures@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=.git/disabled",
                "commit",
                "--allow-empty",
                "-qm",
                "base",
            ],
        )?;
        for (name, text) in &f.edits {
            write(root, name, text.as_deref())?
        }
        let opts = Verify {
            scope: f.scope.clone(),
            ..Verify::default()
        };
        let r = engine::verify(root, &opts, f.report.as_deref(), &db)?;
        let rules = r
            .findings
            .iter()
            .map(|x| x.rule_id.as_str())
            .collect::<BTreeSet<_>>();
        for rule in IDS {
            match (
                f.expected_rules.iter().any(|id| id == rule),
                rules.contains(rule),
            ) {
                (true, true) => tp += 1,
                (false, true) => fp += 1,
                (true, false) => fn_count += 1,
                (false, false) => tn += 1,
            }
        }
        let ok = r.verdict == f.expected_verdict
            && f.expected_rules
                .iter()
                .all(|id| rules.contains(id.as_str()))
            && f.forbidden_rules
                .iter()
                .all(|id| !rules.contains(id.as_str()))
            && rules
                .iter()
                .all(|rule| f.expected_rules.iter().any(|s| s == rule));
        if !ok {
            failed += 1;
        }
        times.push(r.summary.elapsed_ms);
        results.push(json!({"name":crate::redact::Redactions::default().clean(&f.name),"passed":ok,"verdict":r.verdict,"rules":rules,"elapsed_ms":r.summary.elapsed_ms}));
    }
    times.sort_unstable();
    let pct = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
    let report = json!({"fixtures":results.len(),"passed":results.len()-failed,"failed":failed,
        "platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"profile":if cfg!(debug_assertions){"debug"}else{"release"},
        "TP":tp,"FP":fp,"TN":tn,"FN":fn_count,"Precision":score(tp,tp+fp),"Recall":score(tp,tp+fn_count),
        "FPR":score(fp,fp+tn),"p50_ms":pct(50),"p95_ms":pct(95),"results":results});
    fs::write(out, serde_json::to_string_pretty(&report)? + "\n")?;
    println!(
        "{} of {} passed, p50 {} ms, p95 {} ms",
        results.len() - failed,
        results.len(),
        pct(50),
        pct(95)
    );
    Ok(if failed == 0 { 0 } else { 2 })
}
