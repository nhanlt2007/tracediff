use crate::{
    Verify,
    git::Repo,
    redact::{MASK, Redactions},
    rules,
    store::Store,
};
use anyhow::{Result, ensure};
use globset::{GlobBuilder, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

#[derive(Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub rule_id: String,
    pub severity: String,
    pub file: Option<String>,
    pub line_start: Option<usize>,
    pub line_end: Option<usize>,
    pub message: String,
    pub evidence: String,
}
impl Finding {
    pub fn new(
        rule: &str,
        file: Option<&str>,
        line: Option<usize>,
        msg: &str,
        evidence: &str,
    ) -> Self {
        let block = matches!(
            rule,
            "SCOPE_VIOLATION" | "TEST_TAMPERING" | "LINT_WEAKENED" | "CLAIM_CONTRADICTED"
        );
        Self {
            rule_id: rule.into(),
            severity: if block { "BLOCK" } else { "WARN" }.into(),
            file: file.map(str::to_owned),
            line_start: line,
            line_end: line,
            message: msg.into(),
            evidence: evidence.into(),
        }
    }
}
#[derive(Serialize, Deserialize)]
pub struct Claim {
    pub raw_claim: String,
    pub status: String,
    pub matched_path: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Scope {
    pub allowed_globs: Vec<String>,
    pub changed_files: Vec<String>,
    pub out_of_scope_files: Vec<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Summary {
    pub total_findings: usize,
    pub block_count: usize,
    pub warn_count: usize,
    pub elapsed_ms: u128,
    pub peak_rss_kb: u64,
}
#[derive(Serialize, Deserialize)]
pub struct Check {
    pub kind: String,
    pub command: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u128,
}
#[derive(Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: String,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Receipt {
    pub schema_version: String,
    pub run_id: String,
    pub timestamp_utc: String,
    pub repo_root: String,
    pub base_ref: String,
    pub head_ref: String,
    pub base_tree: String,
    pub head_tree: Option<String>,
    pub verdict: String,
    pub summary: Summary,
    pub scope: Scope,
    pub findings: Vec<Finding>,
    pub claims: Vec<Claim>,
    pub redactions: Redactions,
    pub changes: Vec<Change>,
    pub checks: Vec<Check>,
    pub ignored_rules: Vec<String>,
}
impl Receipt {
    pub fn code(&self) -> u8 {
        match self.verdict.as_str() {
            "PASS" => 0,
            "WARN" => 1,
            _ => 2,
        }
    }
    fn sanitize(&mut self) {
        let r = &mut self.redactions;
        for v in [&mut self.repo_root, &mut self.base_ref, &mut self.head_ref]
            .into_iter()
            .chain(&mut self.scope.allowed_globs)
            .chain(&mut self.scope.changed_files)
            .chain(&mut self.scope.out_of_scope_files)
            .chain(self.changes.iter_mut().map(|c| &mut c.path))
            .chain(self.checks.iter_mut().map(|c| &mut c.command))
        {
            *v = r.clean(v);
        }
        for f in &mut self.findings {
            f.file = f.file.as_ref().map(|s| r.clean(s));
            f.evidence = r.clean(&f.evidence);
            f.message = r.clean(&f.message);
        }
        for c in &mut self.claims {
            c.raw_claim = r.clean(&c.raw_claim);
            c.matched_path = c.matched_path.as_ref().map(|s| r.clean(s));
        }
    }
}
#[cfg(unix)]
fn rss() -> u64 {
    let mut mem = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes the struct when it returns zero.
    unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, mem.as_mut_ptr()) != 0 {
            return 0;
        }
        let n = mem.assume_init().ru_maxrss as u64;
        if cfg!(target_os = "macos") {
            n / 1024
        } else {
            n
        }
    }
}
#[cfg(windows)]
fn rss() -> u64 {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut mem = std::mem::MaybeUninit::<PROCESS_MEMORY_COUNTERS>::uninit();
    // SAFETY: valid process pseudo-handle and writable buffer of the declared size.
    unsafe {
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            mem.as_mut_ptr(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ) == 0
        {
            return 0;
        }
        (mem.assume_init().PeakWorkingSetSize / 1024) as u64
    }
}
#[cfg(not(any(unix, windows)))]
fn rss() -> u64 {
    0
}

fn check(root: &Path, kind: &str, cmd: &str) -> Result<Check> {
    let start = Instant::now();
    #[cfg(windows)]
    let mut shell = Command::new("cmd");
    #[cfg(windows)]
    shell.args(["/D", "/C"]);
    #[cfg(not(windows))]
    let mut shell = Command::new("sh");
    #[cfg(not(windows))]
    shell.arg("-c");
    let status = shell
        .arg(cmd)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    Ok(Check {
        kind: kind.into(),
        command: cmd.into(),
        exit_code: status.code(),
        elapsed_ms: start.elapsed().as_millis(),
    })
}

pub fn verify(cwd: &Path, opts: &Verify, report: Option<&str>, db: &Store) -> Result<Receipt> {
    let start = Instant::now();
    ensure!(
        opts.head.is_none() || (opts.test.is_none() && opts.lint.is_none()),
        "shell checks require a worktree comparison"
    );
    let repo = Repo::open(cwd, opts.base.as_deref(), opts.head.as_deref())?;
    let mut builder = GlobSetBuilder::new();
    for glob in &opts.scope {
        builder.add(GlobBuilder::new(glob).literal_separator(true).build()?);
    }
    let allowed = builder.build()?;
    let mut checks = vec![];
    for (kind, cmd) in [("test", &opts.test), ("lint", &opts.lint)] {
        if let Some(cmd) = cmd {
            checks.push(check(&repo.root, kind, cmd)?)
        }
    }
    let mut paths = repo.paths()?;
    if repo.head.is_none() {
        paths.retain(|p| {
            let file = repo.root.join(p);
            file.is_symlink() || !db.owns(&file)
        })
    }
    let mut findings = vec![];
    let mut changes = vec![];
    let mut outside = vec![];
    let mut redactions = Redactions::default();
    for path in &paths {
        if !opts.scope.is_empty()
            && !allowed.is_match(path)
            && !rules::lock_allowed(path, &paths, &allowed)
        {
            outside.push(path.clone());
            findings.push(Finding::new(
                "SCOPE_VIOLATION",
                Some(path),
                None,
                "Path outside the permitted scope",
                "No allowed glob matched",
            ));
        }
        let old = repo.before(path)?;
        let new = repo.after(path)?;
        let kind = match (&old, &new) {
            (None, Some(_)) => "added",
            (Some(_), None) => "deleted",
            _ => "modified",
        };
        let a = old.as_deref().unwrap_or_default();
        let b = new.as_deref().unwrap_or_default();
        let binary = a.contains(&0) || b.contains(&0);
        let mut additions = 0;
        let mut deletions = 0;
        if !binary {
            let before = String::from_utf8_lossy(a);
            let after = String::from_utf8_lossy(b);
            let diff = TextDiff::from_lines(before.as_ref(), after.as_ref());
            let count = redactions.count;
            let mut first = None;
            for line in diff.iter_all_changes() {
                match line.tag() {
                    ChangeTag::Insert => {
                        additions += 1;
                        let n = redactions.count;
                        redactions.clean(line.value());
                        if n != redactions.count && first.is_none() {
                            first = line.new_index().map(|i| i + 1)
                        }
                    }
                    ChangeTag::Delete => deletions += 1,
                    _ => {}
                }
            }
            if redactions.count > count {
                findings.push(Finding::new(
                    "SECRET_REDACTED",
                    Some(path),
                    first,
                    "Potential secret in an added line",
                    MASK,
                ));
            }
            rules::inspect(path, &before, &after, &mut findings);
        }
        changes.push(Change {
            path: path.clone(),
            kind: kind.into(),
            additions,
            deletions,
            binary,
        });
    }
    let source_redactions = redactions.count;
    let safe_report = redactions.clean(report.unwrap_or_default());
    let claims = rules::claims(&safe_report, &repo, &paths, &checks, &mut findings)?;
    let mut receipt = Receipt {
        schema_version: "1.0".into(),
        run_id: uuid::Uuid::new_v4().to_string(),
        timestamp_utc: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        repo_root: repo.root.to_string_lossy().into_owned(),
        base_ref: repo.base_label,
        head_ref: repo.head_label,
        base_tree: repo.base,
        head_tree: repo.head,
        verdict: String::new(),
        summary: Summary {
            total_findings: 0,
            block_count: 0,
            warn_count: 0,
            elapsed_ms: 0,
            peak_rss_kb: 0,
        },
        scope: Scope {
            allowed_globs: opts.scope.clone(),
            changed_files: paths.into_iter().collect(),
            out_of_scope_files: outside,
        },
        findings,
        claims,
        redactions,
        changes,
        checks,
        ignored_rules: opts.ignore_rule.clone(),
    };
    receipt.sanitize();
    if receipt.redactions.count > source_redactions {
        receipt.findings.push(Finding::new(
            "SECRET_REDACTED",
            None,
            None,
            "Potential secret in receipt metadata",
            MASK,
        ));
    }
    receipt
        .findings
        .retain(|f| !opts.ignore_rule.contains(&f.rule_id));
    let total = receipt.findings.len();
    let blocks = receipt
        .findings
        .iter()
        .filter(|f| f.severity == "BLOCK")
        .count();
    let failed = receipt.checks.iter().any(|c| c.exit_code != Some(0));
    receipt.verdict = if blocks > 0 || failed {
        "BLOCK"
    } else if total > 0 {
        "WARN"
    } else {
        "PASS"
    }
    .into();
    receipt.summary = Summary {
        total_findings: total,
        block_count: blocks,
        warn_count: total - blocks,
        elapsed_ms: start.elapsed().as_millis(),
        peak_rss_kb: rss(),
    };
    db.save(&receipt)?;
    Ok(receipt)
}
