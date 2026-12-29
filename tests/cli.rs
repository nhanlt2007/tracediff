use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
use tempfile::{TempDir, tempdir};

struct Sandbox {
    tmp: TempDir,
    root: PathBuf,
    db: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo with spaces");
        let db = tmp.path().join("store.db");
        fs::create_dir_all(&root).unwrap();
        let s = Self { tmp, root, db };
        s.git(&["init", "-b", "main"]);
        s.git(&["config", "core.hooksPath", ".git/hooks"]);
        s
    }
    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .current_dir(&self.root)
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=tests@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    }
    fn write(&self, path: &str, data: &str) {
        let p = self.root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", "snapshot", "--allow-empty"]);
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tracediff"));
        cmd.current_dir(&self.root).arg("--db").arg(&self.db);
        cmd
    }
    fn output(&self, args: &[&str], code: i32) -> String {
        let o = self.cmd().args(args).output().unwrap();
        assert_eq!(
            o.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        serde_json::from_str(&self.output(args, code)).unwrap()
    }
}

#[test]
fn unborn_repo_schema_and_db_exclusion() {
    let mut s = Sandbox::new();
    s.db = s.root.join("local.db");
    s.write("src/a.rs", "fn ok() {}");
    let r = s.json(&["verify", "--scope", "src/**"], 0);
    assert_eq!(r["scope"]["changed_files"], json!(["src/a.rs"]));
    assert_eq!(r["base_ref"], "EMPTY");
    for key in [
        "schema_version",
        "run_id",
        "timestamp_utc",
        "repo_root",
        "head_ref",
        "verdict",
        "findings",
        "claims",
        "redactions",
    ] {
        assert!(r.get(key).is_some())
    }
    for key in [
        "total_findings",
        "block_count",
        "warn_count",
        "elapsed_ms",
        "peak_rss_kb",
    ] {
        assert!(r["summary"][key].is_number())
    }
    assert_eq!(r["changes"][0]["additions"], 1);
    let db = Connection::open(s.db).unwrap();
    let mode: String = db
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}
#[test]
fn rename_deletion_and_staged_changes() {
    let s = Sandbox::new();
    s.write("old name.rs", "fn change() {}");
    s.write("src/file.rs", "fn first() {}");
    s.commit();
    s.git(&["mv", "old name.rs", "src/new name.rs"]);
    s.write("src/file.rs", "fn last() {}");
    let r = s.json(&["verify", "--scope", "src/**"], 2);
    assert_eq!(
        r["scope"]["changed_files"],
        json!(["old name.rs", "src/file.rs", "src/new name.rs"])
    );
    assert_eq!(r["scope"]["out_of_scope_files"], json!(["old name.rs"]));
    assert_eq!(r["findings"][0]["rule_id"], "SCOPE_VIOLATION");
    let second = s.json(
        &[
            "verify",
            "--scope",
            "src/**",
            "--ignore-rule",
            "SCOPE_VIOLATION",
        ],
        0,
    );
    let history = s.json(&["history", "--limit", "1"], 0);
    assert_eq!(
        history,
        json!([{"run_id":second["run_id"],"timestamp_utc":second["timestamp_utc"],"verdict":"PASS"}])
    );
    let diff = s.json(
        &[
            "compare",
            r["run_id"].as_str().unwrap(),
            second["run_id"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(diff["resolved_findings"], r["findings"]);
}
#[test]
fn revision_range_ignores_worktree() {
    let s = Sandbox::new();
    s.write("tests/a.rs", "assert!(true);");
    s.commit();
    s.write("tests/a.rs", "// assert!(true);");
    s.commit();
    s.write("tests/a.rs", "assert!(true);");
    s.write("local.txt", "private");
    let r = s.json(&["verify", "--base", "HEAD~1", "--head", "HEAD"], 2);
    assert_eq!(r["findings"][0]["rule_id"], "TEST_TAMPERING");
    assert_eq!(r["scope"]["changed_files"], json!(["tests/a.rs"]));
}
#[cfg(unix)]
#[test]
fn treats_symlink_as_link_and_never_reads_its_target() {
    let s = Sandbox::new();
    s.commit();
    let outside = s.tmp.path().join("outside");
    fs::write(&outside, "password=fakeonly").unwrap();
    std::os::unix::fs::symlink(&outside, s.root.join("jump")).unwrap();
    let r = s.json(&["verify", "--scope", "src/**"], 2);
    assert_eq!(r["scope"]["out_of_scope_files"], json!(["jump"]));
    assert_eq!(r["redactions"]["count"], 0);
}
#[test]
fn redaction_survives_suppression_and_never_reaches_storage() {
    let s = Sandbox::new();
    let key = format!("ghp_{}", "X".repeat(35));
    let report = s.tmp.path().join("report");
    fs::write(
        &report,
        format!(
            "Bearer {key}\n-----BEGIN PRIVATE KEY-----\nhidden-line\n-----END PRIVATE KEY-----"
        ),
    )
    .unwrap();
    s.write(&format!("x-{key}.txt"), &key);
    let args = ["verify", "--agent-report", report.to_str().unwrap()];
    let json = s.output(&args, 1);
    let md = s.output(
        &[
            args[0],
            args[1],
            args[2],
            "--format",
            "markdown",
            "--ignore-rule",
            "SECRET_REDACTED",
        ],
        0,
    );
    for data in [
        json,
        md,
        String::from_utf8_lossy(&fs::read(&s.db).unwrap()).to_string(),
    ] {
        assert!(!data.contains(&key));
        assert!(!data.contains("hidden-line"));
        assert!(data.contains("[REDACTED_SECRET]"));
    }
}
#[test]
fn claim_statuses_and_line_bounds() {
    let s = Sandbox::new();
    s.write("a.rs", "fn one() {}\nfn two() {}");
    s.commit();
    s.write(
        "report.md",
        "a.rs#L2-L2::two\na.rs:1::two\nUpdated a.rs\nFuture work",
    );
    let r = s.json(&["verify", "--agent-report", "report.md"], 2);
    let statuses = r["claims"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["status"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        ["VERIFIED", "UNSUPPORTED", "CONTRADICTED", "UNCHECKED"]
    );
}
#[test]
fn checks_record_exit_and_discard_output() {
    let s = Sandbox::new();
    s.commit();
    let r = s.json(&["verify", "--test", "exit 0", "--lint", "exit 7"], 2);
    assert_eq!(r["checks"][0]["exit_code"], 0);
    assert_eq!(r["checks"][1]["exit_code"], 7);
    assert_eq!(r["verdict"], "BLOCK");
}
#[test]
fn github_summary_and_output_priority() {
    let s = Sandbox::new();
    s.commit();
    let file = s.tmp.path().join("summary");
    let out = s.tmp.path().join("receipt");
    let run = || {
        let mut c = s.cmd();
        c.args(["verify", "--format", "gha"])
            .env("GITHUB_STEP_SUMMARY", &file);
        c
    };
    assert!(run().output().unwrap().status.success());
    let first = fs::read_to_string(&file).unwrap();
    assert!(first.starts_with("## TraceDiff · PASS"));
    assert!(
        run()
            .arg("--out")
            .arg(&out)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(out.exists());
    assert_eq!(first, fs::read_to_string(&file).unwrap());
}
#[test]
fn hook_is_non_destructive() {
    let s = Sandbox::new();
    s.write(".git/hooks/pre-push", "old hook");
    let hook = s.root.join(".git/hooks/pre-push");
    s.output(&["hook", "install"], 2);
    assert_eq!(fs::read_to_string(&hook).unwrap(), "old hook");
    s.output(&["hook", "install", "--force"], 0);
    s.output(&["hook", "install"], 0);
    assert!(fs::read_to_string(hook).unwrap().contains("--head"));
    assert_eq!(
        fs::read_to_string(s.root.join(".git/hooks/pre-push.tracediff.bak")).unwrap(),
        "old hook"
    );
}
#[test]
fn mcp_stdio_no_noise_or_shell_arguments() {
    let s = Sandbox::new();
    s.commit();
    let mut proc = s
        .cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = proc.stdin.take().unwrap();
    writeln!(input, "{{").unwrap();
    for (id, method, params) in [
        (1, "initialize", json!({"protocolVersion":"2025-06-18"})),
        (0, "notifications/initialized", json!({})),
        (2, "tools/list", json!({})),
        (
            3,
            "tools/call",
            json!({"name":"tracediff_verify","arguments":{"agent_report":"No changes"}}),
        ),
        (
            4,
            "tools/call",
            json!({"name":"tracediff_verify","arguments":{"test":"exit 7"}}),
        ),
    ] {
        let mut req = json!({"jsonrpc":"2.0","method":method,"params":params});
        if id > 0 {
            req["id"] = id.into();
        }
        writeln!(input, "{req}").unwrap();
    }
    drop(input);
    let output = proc.wait_with_output().unwrap();
    let responses = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(responses.len(), 5);
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        responses[2]["result"]["tools"][0]["name"],
        "tracediff_verify"
    );
    let receipt: Value = serde_json::from_str(
        responses[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["claims"][0]["status"], "VERIFIED");
    assert_eq!(responses[4]["error"]["code"], -32602);
}

#[cfg(unix)]
#[test]
fn hook_blocks_tampered_commit_even_in_a_clean_tree() {
    use std::io::Write;
    let s = Sandbox::new();
    s.write("test.py", "assert ok\n");
    s.commit();
    let old = s.git(&["rev-parse", "HEAD"]);
    s.write("test.py", "# assert ok\n");
    s.commit();
    let new = s.git(&["rev-parse", "HEAD"]);
    s.output(&["hook", "install"], 0);
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_tracediff"))
        .parent()
        .unwrap();
    let mut paths = vec![bin.to_owned()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let mut hook = Command::new(s.root.join(".git/hooks/pre-push"))
        .current_dir(&s.root)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("HOME", s.tmp.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        hook.stdin.take().unwrap(),
        "refs/heads/main {new} refs/heads/main {old}"
    )
    .unwrap();
    let result = hook.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("TEST_TAMPERING"));
}

#[test]
fn quoted_credentials_and_identifiers() {
    let s = Sandbox::new();
    let uuid = "550e8400-e29b-41d4-a716-446655440000";
    let sha = "f5ea74073483a66f0e78acd2b576aa392bd47232";
    let file = s.tmp.path().join("report");
    fs::write(
        &file,
        format!("password = 'dummy words with spaces'\nkey={uuid}\ncommit {sha}"),
    )
    .unwrap();
    let r = s.json(&["verify", "--agent-report", file.to_str().unwrap()], 1);
    assert_eq!(r["redactions"]["count"], 1);
    assert!(!r.to_string().contains("dummy"));
    assert!(r.to_string().contains(uuid));
    assert!(r.to_string().contains(sha));
}
