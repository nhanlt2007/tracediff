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
    patch: Option<String>,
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
    let mut names = BTreeSet::new();
    let mut times = Vec::new();
    let mut results = Vec::new();
    let mut failed = 0;
    for f in &cases {
        ensure!(names.insert(&f.name), "duplicate fixture name");
        ensure!(
            IDS.iter().all(|id| f.expected_rules.iter().any(|x| x == id)
                != f.forbidden_rules.iter().any(|x| x == id)),
            "each rule must have exactly one label"
        );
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
        git(root, &["config", "core.autocrlf", "false"])?;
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
        let head = if let Some(patch) = &f.patch {
            use std::io::Write;
            use std::process::Stdio;
            ensure!(
                safe_path(patch)
                    && patch.ends_with(".patch")
                    && !patch.contains(['/', '\\', ':'])
                    && f.edits.is_empty(),
                "invalid patch fixture"
            );
            let parent = fixtures.parent().context("manifest directory")?;
            let folder = if parent.ends_with("fixtures") {
                parent.with_file_name("fixtures_v2")
            } else {
                parent.to_owned()
            };
            let template = fs::read_to_string(folder.join(patch))?;
            let materialized = template.replace(
                "{{SYNTHETIC_KEY}}",
                &["sk-proj-", "99a8b7c6d5e4f3a2", "b1c0d9e8f7a6b5c4"].concat(),
            );
            let mut apply = crate::git::command(root)
                .args(["apply", "--cached", "--whitespace=nowarn", "-"])
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            apply
                .stdin
                .take()
                .context("git stdin")?
                .write_all(materialized.as_bytes())?;
            ensure!(apply.wait()?.success(), "could not apply fixture patch");
            Some(
                String::from_utf8(git(root, &["write-tree"])?)?
                    .trim()
                    .to_string(),
            )
        } else {
            None
        };
        let opts = Verify {
            head,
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
    let pct = |p: usize| {
        times
            .get((times.len() * p).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or_default()
    };
    let report = json!({"version":env!("CARGO_PKG_VERSION"),"fixtures":results.len(),"passed":results.len()-failed,"failed":failed,
        "platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"profile":if cfg!(debug_assertions){"debug"}else{"release"},
        "TP":tp,"FP":fp,"TN":tn,"FN":fn_count,"Precision":score(tp,tp+fp),"Recall":score(tp,tp+fn_count),
        "FPR":score(fp,fp+tn),"p50_ms":pct(50),"p95_ms":pct(95),"results":results});
    fs::write(out, serde_json::to_string_pretty(&report)? + "\n")?;
    use std::io::Write as _;
    writeln!(
        std::io::stdout(),
        "{} of {} passed, p50 {} ms, p95 {} ms",
        results.len() - failed,
        results.len(),
        pct(50),
        pct(95)
    )?;
    Ok(if failed == 0 { 0 } else { 2 })
}
