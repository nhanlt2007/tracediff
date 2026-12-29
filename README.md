<p align="center">
  <img src="assets/logo.svg?v=2" width="128" height="128" alt="TraceDiff TD monogram with a verification check">
</p>
<h1 align="center">TraceDiff: Local-First Verification Receipt Engine for AI Coding Agents &amp; Diffs</h1>

<p align="center">
  <strong>Verify what your AI agent actually changed—not what it claims.</strong><br>
  One offline Rust binary producing deterministic diffs, test/lint receipts, and CI exit codes.
</p>
<p align="center">
  <a href="https://github.com/nhanlt2007/tracediff/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/nhanlt2007/tracediff/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-58e7c1?labelColor=101e33"></a>
</p>
<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#rules">Rules</a> ·
  <a href="#agent-reports">Agent reports</a> ·
  <a href="#mcp">MCP</a> ·
  <a href="#evaluation">Evaluation</a>
</p>

An agent says it only changed a parser. The diff also disables a test and relaxes type checking. TraceDiff records those paths and findings in one local receipt, then returns an exit code your CI can use.

## Quickstart

Install from source with stable Rust, a C toolchain and Git. SQLite is compiled into the binary. Keep Git on your PATH at runtime.

```sh
git clone https://github.com/nhanlt2007/tracediff.git
cd tracediff
cargo install --path . --locked
tracediff verify --format markdown
```

From the worktree you want to review, quote globs so the shell leaves them intact.

```sh
tracediff verify --scope 'src/**' --scope 'tests/**' --out receipt.json
tracediff verify --agent-report ../agent.md --format markdown
tracediff verify --base HEAD~1 --head HEAD --format gha
tracediff history --limit 5
tracediff compare <run_a> <run_b>
```

| Exit | Verdict | What to do |
|---:|---|---|
| 0 | **PASS** | Review the diff and the checks that ran. |
| 1 | **WARN** | Inspect unsupported claims or redaction warnings. |
| 2 | **BLOCK** | Resolve blocking findings or failed checks. Operational errors also exit 2 and write to stderr. |

### What the receipt covers

- The default comparison is `HEAD` against the worktree, including staged edits, unstaged edits and non-ignored untracked paths. An unborn branch starts at the empty tree. A rename appears as a deletion and an addition. Both paths must satisfy scope.
- `--base REF` chooses the starting revision. Add `--head REF` to compare two Git trees regardless of local edits. Paths are sorted. Diff summaries record additions, deletions and binary status without copying source text. IDs, timestamps and resource measurements vary per run.
- Use `--test 'cargo test --workspace'` or `--lint 'cargo clippy --all-targets -- -D warnings'` for trusted worktree checks. Each runs once before scanning. The receipt records command, exit code and duration. A failed check blocks even when there are zero rule findings. Child stdout and stderr are discarded. No checks run by default.
- JSON is the default. `--format gha` appends Markdown to `GITHUB_STEP_SUMMARY` when defined. Otherwise it writes to stdout. `--out FILE` takes precedence. Keep generated files and agent reports outside the worktree or ignore them in Git.
- Every verification stores a receipt in SQLite WAL at `~/.tracediff/receipts.db`. Supply `--db PATH` to override it. History lists the latest runs. Compare shows changes to verdicts, paths and findings.

## Rules

| Rule | Level | Evidence |
|---|---|---|
| `SCOPE_VIOLATION` | BLOCK | A changed path misses all permitted globs. |
| `TEST_TAMPERING` | BLOCK | An active assertion disappears or a skip marker is added. |
| `LINT_WEAKENED` | BLOCK | A recognized lint or type setting is relaxed, or a suppression is added. |
| `CLAIM_CONTRADICTED` | BLOCK | The observed diff or an executed check contradicts a statement. |
| `CLAIM_UNSUPPORTED` | WARN | A citation cannot be resolved or a claimed check has no result. |
| `SECRET_REDACTED` | WARN | A credential pattern, private key or high-entropy candidate was detected. |

Omit `--scope` to allow all paths. Repeat it for multiple patterns. A known lockfile is allowed alongside a changed, in-scope manifest in the same directory, such as `Cargo.toml` with `Cargo.lock`. Symlinks are checked as links. Paths must be UTF-8.

Repeat `--ignore-rule ID` for explicit exceptions. The receipt retains the ignored IDs. Masking with `[REDACTED_SECRET]` remains active before storage and output even if the warning is suppressed. Standard UUIDs and full hexadecimal Git object IDs are excluded from entropy checks.

## Agent reports

Pass UTF-8 text or Markdown with one claim and at most one citation per line. For example, an agent might write the following.

```text
Updated src/parser.rs:12-18::parse
Deleted old/parser.rs
Updated `src/file with spaces.rs`
All tests passed
```

TraceDiff checks file existence, one-based inclusive ranges, identifier tokens and recognized English change statements. GitHub-style `src/parser.rs#L12-L18` also works. A standalone symbol claim searches changed files. Keep the report outside the diff when claiming that only one file changed.

`VERIFIED` means the supported evidence matched. `UNSUPPORTED` indicates missing evidence. `CONTRADICTED` indicates conflicting evidence. Other prose stays `UNCHECKED`. The rules use lexical heuristics. Symbol matches can appear in comments, and changes that preserve assertion counts may escape detection. Review important patches manually.

## MCP

Add this entry to Claude Code's `.mcp.json` or Cursor's `.cursor/mcp.json`. Start the server in the Git worktree with the installed binary on PATH.

```json
{
  "mcpServers": {
    "tracediff": {
      "command": "tracediff",
      "args": ["mcp"]
    }
  }
}
```

The stdio server uses newline-delimited JSON-RPC 2.0. Call `tracediff_verify` with optional arguments like `{"scope":["src/**"],"agent_report":"Updated src/lib.rs","ignore_rule":[]}`. The report is inline text. The tool returns the receipt as JSON text and accepts no shell commands.

## Git and CI

`tracediff hook install` installs a pre-push hook. It checks every pushed ref against its remote tip, skips ref deletions and compares new refs with the empty tree. Both warnings and blocks stop a push. The binary must be on PATH. An existing hook is preserved unless you use `--force`, which first creates `pre-push.tracediff.bak`. The old hook is backed up but no longer runs.

For GitHub Actions, fetch both commits and install TraceDiff before running this step in a pull request workflow.

```yaml
- name: Verify the proposed change
  env:
    BASE_SHA: ${{ github.event.pull_request.base.sha }}
    HEAD_SHA: ${{ github.event.pull_request.head.sha }}
  shell: bash
  run: tracediff verify --base "$BASE_SHA" --head "$HEAD_SHA" --format gha
```

## Evaluation

<!-- results -->
[Recorded run](eval_report.json) · macos / aarch64 · release

| Fixtures passed | Precision | Recall | FPR | p50 | p95 |
|---:|---:|---:|---:|---:|---:|
| 44/44 | 100.0% | 100.0% | 0.0% | 35 ms | 41 ms |

| True positives | False positives | True negatives | False negatives |
|---:|---:|---:|---:|
| 30 | 0 | 234 | 0 |
<!-- /results -->

These measurements describe the bundled [fixture corpus](tests/fixtures/manifest.json) only. Each fixture runs in its own temporary Git repository. The confusion matrix scores each rule once per fixture. A case passes when the verdict and rule set match and every forbidden rule is absent. Latencies use nearest-rank percentiles for verification, excluding fixture setup and the final database insert. Peak RSS is the verifier process high-water mark.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo run --release -- eval --fixtures tests/fixtures/manifest.json --out eval_report.json --db target/eval.db
```

The short form `cargo run --release -- eval` uses the same manifest and output with the default database. Use a separate database to keep fixture receipts out of your history.

[Security and limitations](SECURITY.md) · [MIT license](LICENSE)
