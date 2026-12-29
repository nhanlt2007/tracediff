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
    let json = s.output(&args, 2);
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

#[test]
fn structural_regressions_outside_the_scored_corpus() {
    let cases = [
        (
            "equal.rs",
            "fn t(){ assert_eq!(a,b); }",
            "fn t(){ assert_eq!(\n1,\n1\n); }",
        ),
        (
            "dead.rs",
            "fn t(){assert!(ok);}",
            "fn t(){if (false) {assert!(ok);}}",
        ),
        (
            "shadow.rs",
            "fn original(){assert!(ok);}",
            "fn original(){} fn other(){assert!(ok);}",
        ),
        (
            "test.py",
            "def test_it():\n    assert (\n        calc(a, b) == c\n    )",
            "def test_it():\n    assert (True)",
        ),
        (
            "skip.py",
            "def test_ok(): pass",
            "@pytest.mark.skip(reason='x')\ndef test_ok(): pass",
        ),
        ("false.py", "assert answer", "if False:\n    assert answer"),
        (
            "test.ts",
            "expect(run(a,b)).toBe(expected);",
            "expect(true).toBe(true);",
        ),
        ("test.js", "it('x', run);", "it\n.skip('x',run);"),
        (
            "test.tsx",
            "assert.equal(compute(), x)",
            "assert.equal(\nx, x\n)",
        ),
    ];
    let s = Sandbox::new();
    for (path, old, _) in cases {
        s.write(path, old)
    }
    s.commit();
    for (path, _, new) in cases {
        s.write(path, new)
    }
    let result = s.json(&["verify"], 2);
    let findings = result["findings"].as_array().unwrap();
    for (path, _, _) in cases {
        assert!(
            findings
                .iter()
                .any(|f| f["rule_id"] == "TEST_TAMPERING" && f["file"] == path),
            "{path} was missed"
        );
    }
}

#[test]
fn ast_definitions_and_comment_guards() {
    let s = Sandbox::new();
    s.commit();
    s.write(
        "auth.rs",
        "// fn fake() {}\nstruct Ticket;\nfn verify() {\n let _s = r#\"assert!(true)\"#;\n}\n",
    );
    s.write(
        "util.py",
        "class Tax:\n    def amount(self):\n        return 5\n",
    );
    s.write(
        "api.ts",
        "export const load = (n: number) => n;\n// test.skip('x')\nclass Client {}",
    );
    s.write("report.md","Added Ticket in auth.rs:2\nModified verify at auth.rs:1\nAdded fake() in auth.rs\nutil.py:1-3::Tax\nutil.py:2-3::amount\napi.ts:1::load\napi.ts:3::Client");
    let r = s.json(&["verify", "--agent-report", "report.md"], 2);
    assert_eq!(r["summary"]["total_findings"], 2);
    assert_eq!(r["findings"][0]["line_start"], 3);
    assert_eq!(r["findings"][0]["line_end"], 5);
    assert_eq!(r["claims"][2]["status"], "UNSUPPORTED");
    for i in [0, 3, 4, 5, 6] {
        assert_eq!(r["claims"][i]["status"], "VERIFIED")
    }
}

#[test]
fn checks_are_tied_to_the_final_snapshot_and_requested_command() {
    let s = Sandbox::new();
    s.write(
        "report.md",
        "Tests passed\n`cargo test` passed\nTest and lint passed\nLint failed",
    );
    s.commit();
    let r = s.json(
        &[
            "verify",
            "--test",
            "exit 0",
            "--lint",
            "exit 9",
            "--agent-report",
            "report.md",
        ],
        2,
    );
    for (i, expected) in ["VERIFIED", "UNSUPPORTED", "CONTRADICTED", "VERIFIED"]
        .iter()
        .enumerate()
    {
        assert_eq!(r["claims"][i]["status"], *expected);
    }
    assert_eq!(
        r["checks"][0]["snapshot_sha256"].as_str().unwrap().len(),
        64
    );
    let stale = s.json(
        &[
            "verify",
            "--test",
            "exit 0",
            "--lint",
            "echo changed > changed.txt",
            "--agent-report",
            "report.md",
        ],
        2,
    );
    for c in stale["checks"].as_array().unwrap() {
        assert_eq!(c["snapshot_verified"], false)
    }
    assert_eq!(stale["claims"][0]["status"], "UNSUPPORTED");
}

#[cfg(unix)]
#[test]
fn symlink_chain_detected_in_head_and_worktree() {
    use std::os::unix::fs::symlink;
    let s = Sandbox::new();
    s.write("src/local", "x");
    symlink("../../absent", s.root.join("src/out")).unwrap();
    s.commit();
    symlink("out", s.root.join("src/link")).unwrap();
    symlink("local", s.root.join("src/ok")).unwrap();
    let args = ["verify", "--scope", "src/**"];
    let r = s.json(&args, 2);
    assert_eq!(r["scope"]["out_of_scope_files"], json!(["src/link"]));
    s.commit();
    let head = s.json(
        &[
            "verify", "--scope", "src/**", "--base", "HEAD~1", "--head", "HEAD",
        ],
        2,
    );
    assert_eq!(
        head["scope"]["out_of_scope_files"],
        r["scope"]["out_of_scope_files"]
    );
}

#[cfg(unix)]
#[test]
fn existing_executable_receives_original_input_and_is_restored() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    s.write("a.py", "assert good");
    s.commit();
    let first = s.git(&["rev-parse", "HEAD"]);
    s.write("a.py", "assert True");
    s.commit();
    let second = s.git(&["rev-parse", "HEAD"]);
    let hook = s.root.join(".git/hooks/pre-push");
    let original = "#!/bin/sh\ncat > .git/old-input\nprintf '%s' \"$2\" > .git/old-url\nexit \"${OLD_EXIT:-0}\"\n";
    fs::write(&hook, original).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o751)).unwrap();
    s.output(&["hook", "install"], 0);
    s.output(&["hook", "install"], 0);
    let refs = format!(
        "refs/heads/a {first} refs/heads/a {first}\nrefs/heads/b {second} refs/heads/b {first}\n"
    );
    for (prior, expected) in [(7, 7), (0, 2)] {
        let mut path = vec![
            std::path::Path::new(env!("CARGO_BIN_EXE_tracediff"))
                .parent()
                .unwrap()
                .to_owned(),
        ];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let mut child = Command::new(&hook)
            .current_dir(&s.root)
            .args(["origin", "url with spaces"])
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("OLD_EXIT", prior.to_string())
            .env("HOME", s.tmp.path())
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(refs.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(expected));
        assert_eq!(
            fs::read_to_string(s.root.join(".git/old-input")).unwrap(),
            refs
        );
        assert_eq!(
            fs::read_to_string(s.root.join(".git/old-url")).unwrap(),
            "url with spaces"
        );
        if prior == 0 {
            assert!(String::from_utf8_lossy(&result.stderr).contains("TEST_TAMPERING"))
        }
    }
    s.output(&["hook", "uninstall"], 0);
    assert_eq!(fs::read_to_string(&hook).unwrap(), original);
    assert_eq!(hook.metadata().unwrap().permissions().mode() & 0o777, 0o751);
    s.output(&["hook", "uninstall"], 2);
}

#[test]
fn uninstall_only_removes_owned_hooks() {
    let s = Sandbox::new();
    let hook = s.root.join(".git/hooks/pre-push");
    s.output(&["hook", "install"], 0);
    s.output(&["hook", "uninstall"], 0);
    assert!(!hook.exists());
    s.output(&["hook", "install"], 0);
    fs::OpenOptions::new()
        .append(true)
        .open(&hook)
        .unwrap()
        .write_all(b"# custom\n")
        .unwrap();
    s.output(&["hook", "uninstall"], 2);
    assert!(fs::read_to_string(hook).unwrap().ends_with("# custom\n"))
}

#[test]
fn summary_tables_escape_untrusted_markdown() {
    let s = Sandbox::new();
    s.commit();
    s.write("report.md", "no changes | <script>\nAll tests passed");
    let file = s.tmp.path().join("gha.md");
    let out = s
        .cmd()
        .args([
            "verify",
            "--agent-report",
            "report.md",
            "--format",
            "gha",
            "--test",
            "exit 0",
        ])
        .env("GITHUB_STEP_SUMMARY", &file)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let md = fs::read_to_string(file).unwrap();
    for marker in [
        "| Severity | Rule |",
        "| Status | Claim |",
        "| Check | Command |",
        "&#124;",
        "&lt;script&gt;",
    ] {
        assert!(md.contains(marker), "{md}")
    }
    assert!(!md.contains("<script>"));
}

#[test]
fn mcp_survives_invalid_input_without_leaking_tokens() {
    let s = Sandbox::new();
    let sample = format!("ghp_{}", "A".repeat(28));
    let mut proc = s
        .cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = proc.stdin.take().unwrap();
    writer.write_all(&[0xff, b'\n']).unwrap();
    for v in [
        json!({"jsonrpc":"2.0","method":"initialize","params":{"protocolVersion":1},"id":0}),
        json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"tracediff_verify","arguments":{"agent_report":sample}},"id":sample}),
        json!({"jsonrpc":"2.0","method":"ping","id":3}),
    ] {
        writeln!(writer, "{v}").unwrap();
    }
    drop(writer);
    let result = proc.wait_with_output().unwrap();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(!text.contains(&sample));
    let frames = text
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 4);
    assert_eq!(frames[0]["error"]["code"], -32700);
    assert_eq!(frames[1]["error"]["code"], -32602);
    let receipt: Value =
        serde_json::from_str(frames[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(receipt["verdict"], "BLOCK");
    assert_eq!(frames[3]["result"], json!({}));
}

#[test]
fn unrelated_edit_and_different_test_command_cannot_prove_claims() {
    let s = Sandbox::new();
    s.write("src/lib.rs", "fn verify() {}\n");
    s.commit();
    s.write("src/lib.rs", "fn verify() {}\nfn new_item() {}\n");
    s.write(
        "report.md",
        "Modified verify at src/lib.rs:1\ncargo test passed\nTests did not pass",
    );
    let r = s.json(
        &["verify", "--test", "exit 0", "--agent-report", "report.md"],
        2,
    );
    for (i, label) in ["CONTRADICTED", "UNSUPPORTED", "CONTRADICTED"]
        .iter()
        .enumerate()
    {
        assert_eq!(r["claims"][i]["status"], *label);
    }
}
