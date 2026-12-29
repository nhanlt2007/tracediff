use crate::{Format, engine::Receipt, normalized};
use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Store {
    db: Connection,
    files: Vec<PathBuf>,
}
impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS receipts(
                run_id TEXT PRIMARY KEY, timestamp_utc TEXT NOT NULL,
                verdict TEXT NOT NULL, receipt_json TEXT NOT NULL
            );",
        )?;
        let files = ["", "-wal", "-shm", "-journal"]
            .into_iter()
            .map(|suffix| {
                let mut p = path.as_os_str().to_owned();
                p.push(suffix);
                normalized(Path::new(&p))
            })
            .collect();
        Ok(Self { db, files })
    }
    pub fn owns(&self, path: &Path) -> bool {
        self.files.contains(&normalized(path))
    }
    pub fn save(&self, r: &Receipt) -> Result<()> {
        self.db.execute(
            "INSERT INTO receipts VALUES(?1,?2,?3,?4)",
            params![
                r.run_id,
                r.timestamp_utc,
                r.verdict,
                serde_json::to_string(r)?
            ],
        )?;
        Ok(())
    }
    fn load(&self, id: &str) -> Result<Receipt> {
        let data: String = self
            .db
            .query_row(
                "SELECT receipt_json FROM receipts WHERE run_id=?1",
                [id],
                |r| r.get(0),
            )
            .context("unknown receipt ID")?;
        Ok(serde_json::from_str(&data)?)
    }
    pub fn history(&self, limit: u32) -> Result<Vec<Value>> {
        let mut query = self.db.prepare(
            "SELECT run_id,timestamp_utc,verdict FROM receipts ORDER BY rowid DESC LIMIT ?1",
        )?;
        Ok(query.query_map([limit],|row|Ok(json!({"run_id":row.get::<_,String>(0)?,"timestamp_utc":row.get::<_,String>(1)?,"verdict":row.get::<_,String>(2)?})))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn compare(&self, a: &str, b: &str) -> Result<Value> {
        let x = self.load(a)?;
        let y = self.load(b)?;
        let files_a = &x.scope.changed_files;
        let files_b = &y.scope.changed_files;
        Ok(
            json!({"run_a":a,"run_b":b,"verdict_a":x.verdict,"verdict_b":y.verdict,
        "added_files":files_b.iter().filter(|p|!files_a.contains(p)).collect::<Vec<_>>(),
        "removed_files":files_a.iter().filter(|p|!files_b.contains(p)).collect::<Vec<_>>(),
        "new_findings":y.findings.iter().filter(|f|!x.findings.contains(f)).collect::<Vec<_>>(),
        "resolved_findings":x.findings.iter().filter(|f|!y.findings.contains(f)).collect::<Vec<_>>()}),
        )
    }
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('`', "&#96;")
        .replace('|', "&#124;")
        .replace(['\r', '\n'], " ")
}
pub fn format(r: &Receipt, fmt: Format) -> Result<String> {
    if matches!(fmt, Format::Json) {
        return Ok(serde_json::to_string_pretty(r)? + "\n");
    }
    let mut s = String::new();
    let heading = if matches!(fmt, Format::Gha) {
        "##"
    } else {
        "#"
    };
    writeln!(
        s,
        "{heading} TraceDiff · {}\n\n`{}` · {}\n",
        r.verdict, r.run_id, r.timestamp_utc
    )?;
    writeln!(
        s,
        "**{} files** · {} blocking · {} warnings · {} redactions · {} ms\n",
        r.changes.len(),
        r.summary.block_count,
        r.summary.warn_count,
        r.redactions.count,
        r.summary.elapsed_ms
    )?;
    writeln!(s, "`{}` → `{}`\n", escape(&r.base_ref), escape(&r.head_ref))?;
    if !r.changes.is_empty() {
        writeln!(s, "| Path | Change | + | − |\n|---|---|---:|---:|")?;
        for c in &r.changes {
            writeln!(
                s,
                "| `{}` | {} | {} | {} |",
                escape(&c.path),
                c.kind,
                c.additions,
                c.deletions
            )?;
        }
    }
    if !r.findings.is_empty() {
        writeln!(
            s,
            "\n| Severity | Rule | Location | Evidence |\n|---|---|---|---|"
        )?;
        for f in &r.findings {
            let lines = match (f.line_start, f.line_end) {
                (Some(a), Some(b)) if a != b => format!(":{a}-{b}"),
                (Some(n), _) => format!(":{n}"),
                _ => String::new(),
            };
            writeln!(
                s,
                "| **{}** | `{}` | `{}{}` | {} · {} |",
                f.severity,
                f.rule_id,
                escape(f.file.as_deref().unwrap_or("report")),
                lines,
                escape(&f.message),
                escape(&f.evidence)
            )?;
        }
    }
    if !r.claims.is_empty() {
        writeln!(s, "\n| Status | Claim | Matched path |\n|---|---|---|")?;
        for c in &r.claims {
            writeln!(
                s,
                "| **{}** | `{}` | `{}` |",
                c.status,
                escape(&c.raw_claim),
                escape(c.matched_path.as_deref().unwrap_or("—"))
            )?;
        }
    }
    if !r.checks.is_empty() {
        writeln!(
            s,
            "\n| Check | Command | Exit | Snapshot | Time |\n|---|---|---:|---|---:|"
        )?;
        for c in &r.checks {
            writeln!(
                s,
                "| **{}** | `{}` | {} | {} | {} ms |",
                c.kind,
                escape(&c.command),
                c.exit_code
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "signal".into()),
                if c.snapshot_verified {
                    "unchanged"
                } else {
                    "changed"
                },
                c.elapsed_ms
            )?;
        }
    }
    if !r.ignored_rules.is_empty() {
        writeln!(s, "\nIgnored rules · `{}`", r.ignored_rules.join(", "))?;
    }
    Ok(s)
}
