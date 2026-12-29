<p align="center">
  <a href="assets/logo.svg"><img src="assets/banner.svg" width="100%" alt="TraceDiff: Local-First Verification Receipt Engine for AI Coding Agents &amp; Diffs"></a>
</p>

<p align="center">
  <strong>Verify what your AI agent actually changed—not what it claims.</strong><br>
  One offline Rust binary producing deterministic diffs, test/lint receipts, and CI exit codes.
</p>

<p align="center">
  <a href="https://github.com/nhanlt2007/tracediff/actions/workflows/ci.yml"><img alt="Build and test status" src="https://img.shields.io/github/actions/workflow/status/nhanlt2007/tracediff/ci.yml?branch=main&amp;style=flat-square&amp;label=CI&amp;labelColor=0B2044&amp;logo=githubactions&amp;logoColor=white"></a>
  <a href="Cargo.toml"><img alt="Rust edition 2024" src="https://img.shields.io/badge/Rust-2024-42BAFF?style=flat-square&amp;labelColor=0B2044&amp;logo=rust&amp;logoColor=white"></a>
  <a href="#evaluation"><img alt="44 of 44 fixtures passed" src="https://img.shields.io/badge/fixtures-44%2F44-24E1DC?style=flat-square&amp;labelColor=0B2044"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-75FFC0?style=flat-square&amp;labelColor=0B2044"></a>
</p>

<p align="center">
  <a href="#quickstart"><strong>Quickstart</strong></a> &nbsp;·&nbsp;
  <a href="#example">Example</a> &nbsp;·&nbsp;
  <a href="#rules">Rules</a> &nbsp;·&nbsp;
  <a href="#mcp">MCP</a> &nbsp;·&nbsp;
  <a href="#git-and-ci">Git &amp; CI</a> &nbsp;·&nbsp;
  <a href="#evaluation">Evaluation</a>
</p>

## Quickstart

Install TraceDiff with stable Rust, Git and a C toolchain. The binary includes SQLite and uses Git from your `PATH`.

```sh
git clone https://github.com/nhanlt2007/tracediff.git
cd tracediff
cargo install --locked --path .
```

From the Git worktree you want to review, run a check and open your recent history.

```sh
tracediff verify --format markdown
tracediff history --limit 5
```

TraceDiff compares `HEAD` with your working tree, checks the changes against six rules and saves a local receipt. You can run it offline. Tests and linters run only when you supply commands.

| Exit | Verdict | What it means |
|:---:|:---|:---|
| `0` | **PASS** | No active findings. All requested checks passed. |
| `1` | **WARN** | Review missing evidence or a potential secret. |
| `2` | **BLOCK** | A blocking rule fired or a requested check failed. |

Operational errors also exit `2`. Check stderr if no receipt appears.

## Example

The agent report says **“Only changed src/parse.js”**. The parser did change. So did `tests/parse.test.js`.

```diff
-test("rejects empty input", rejectsEmpty);
+test.skip("rejects empty input", rejectsEmpty);
```

Save the claim in `../agent.md` and limit allowed edits to the source directory.

```sh
tracediff verify --scope 'src/**' --agent-report ../agent.md --format markdown
```

> [!CAUTION]
> **BLOCK · Exit 2** — TraceDiff found three issues in two changed files.

| Finding | Evidence |
|:---|:---|
| `SCOPE_VIOLATION` | `tests/parse.test.js` falls outside `src/**`. |
| `TEST_TAMPERING` | Line 1 disables the test for empty input. |
| `CLAIM_CONTRADICTED` | The report says only the parser changed. Git also shows a test edit. |

<details>
<summary><strong>Inspect the JSON receipt excerpt</strong></summary>

```json
{
  "verdict": "BLOCK",
  "scope": {
    "allowed_globs": ["src/**"],
    "changed_files": ["src/parse.js", "tests/parse.test.js"],
    "out_of_scope_files": ["tests/parse.test.js"]
  },
  "claims": [
    {
      "raw_claim": "Only changed src/parse.js",
      "status": "CONTRADICTED",
      "matched_path": "src/parse.js"
    }
  ]
}
```

The full receipt also records the run ID, UTC timestamp, repository and tree references, per-file line counts, findings, checks, ignored rules, redaction counts, elapsed time and peak memory use.

</details>

## Verification workflows

### Check the scope of a change

```sh
tracediff verify --scope 'src/**' --scope 'tests/**' --out ../receipt.json
```

Quote each repository-relative glob. Without `--scope`, all paths are allowed. TraceDiff considers the net effect of staged and unstaged edits plus non-ignored untracked files. It uses an empty tree before the first commit.

<details>
<summary>Renames, symlinks, lockfiles and commit ranges</summary>

- A rename counts as a deletion and an addition. Both paths must be allowed.
- TraceDiff reads the link itself for symlinks. Paths must be UTF-8.
- A known lockfile may change alongside an in-scope manifest in the same directory. Examples include `Cargo.toml` with `Cargo.lock` and `package.json` with `package-lock.json`.
- Use `--base REF` to change the starting revision. Add `--head REF` to compare two Git trees independently of local edits.

```sh
tracediff verify --base HEAD~1 --head HEAD --format markdown
```

</details>

### Record tests and lint

```sh
tracediff verify \
  --test 'cargo test --workspace' \
  --lint 'cargo clippy --all-targets -- -D warnings' \
  --format markdown
```

Each command runs once in the repository root before the scan. TraceDiff records the command, exit code and duration, then discards the command's stdout and stderr. A failed check blocks the run even with zero rule findings.

> [!WARNING]
> These commands run through your shell with your permissions. Use trusted commands and repositories. Checks require a working tree comparison and cannot be combined with `--head`.

### Save and compare receipts

| Format | Destination |
|:---|:---|
| `json` | Default. Print structured data for scripts and agents. |
| `markdown` | Print a readable summary with changed paths, findings, claims and checks. |
| `gha` | Append to `GITHUB_STEP_SUMMARY` when available, otherwise print to stdout. |

Use `--out FILE` to override the destination. Put reports and exported receipts outside the worktree or add them to your Git ignore rules.

TraceDiff stores verification receipts in SQLite WAL at `~/.tracediff/receipts.db`. Use `--db PATH` to select another database. Set `RUN_A` and `RUN_B` to two IDs from history to see which files and findings appeared or disappeared.

```sh
tracediff history --limit 10
tracediff compare "$RUN_A" "$RUN_B"
```

## Rules

| Rule | Level | What triggers it |
|:---|:---|:---|
| `SCOPE_VIOLATION` | **BLOCK** | A changed path falls outside all permitted globs. |
| `TEST_TAMPERING` | **BLOCK** | An active assertion disappears or a test gains a skip marker. |
| `LINT_WEAKENED` | **BLOCK** | A recognized lint or type check becomes less strict, or a suppression appears. |
| `CLAIM_CONTRADICTED` | **BLOCK** | The diff or a recorded check conflicts with the agent's statement. |
| `CLAIM_UNSUPPORTED` | **WARN** | A citation cannot be resolved or a claimed check has no recorded result. |
| `SECRET_REDACTED` | **WARN** | TraceDiff detects a credential pattern, private key or high-entropy value. |

Repeat `--ignore-rule ID` for explicit exceptions. Receipts retain the ignored IDs. TraceDiff still masks detected values with `[REDACTED_SECRET]` before storage and output. Entropy checks exclude standard UUIDs and full hexadecimal Git object IDs.

### Agent reports

Use `--agent-report FILE` with UTF-8 text or Markdown. Write one claim per line with at most one citation. These examples show supported English phrasing.

```text
Updated src/parser.rs:12-18::parse
Deleted old/parser.rs
Updated `src/file with spaces.rs`
All tests passed
```

TraceDiff checks file existence, one-based inclusive line ranges and identifier tokens. GitHub-style `src/parser.rs#L12-L18` works too. A standalone symbol claim searches changed files.

| Status | Meaning |
|:---|:---|
| `VERIFIED` | The evidence matches the supported part of the claim. |
| `UNSUPPORTED` | A path, line range, symbol or check result is missing. |
| `CONTRADICTED` | The evidence conflicts with the claim. |
| `UNCHECKED` | The verifier could not interpret the statement. |

**Review limits.** A symbol can match a comment. Replacing one assertion with another can preserve the assertion count. Binary content and nested submodule contents do not receive full source checks. Receipts are unsigned and may contain sensitive paths or prose. [Read the security policy](SECURITY.md) before sharing them.

## MCP

Add the server to Claude Code's `.mcp.json` or Cursor's `.cursor/mcp.json`. Launch it in the Git worktree with `tracediff` on your `PATH`.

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

Call **`tracediff_verify`** with optional arguments. The MCP tool accepts the agent report as inline text and returns a JSON receipt as text over stdio. It cannot run shell commands.

<details>
<summary>Example JSON-RPC 2.0 tool call</summary>

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "tracediff_verify",
    "arguments": {
      "scope": ["src/**"],
      "agent_report": "Updated src/lib.rs",
      "ignore_rule": []
    }
  }
}
```

Send one JSON object per line on the wire. The example is expanded for readability.

</details>

## Git and CI

### Pre-push hook

```sh
tracediff hook install
```

The hook checks each pushed ref against its remote tip. New refs use the empty tree and deleted refs are skipped. Both **WARN** and **BLOCK** stop the push.

Installation preserves an existing hook by default. With `--force`, TraceDiff backs it up to `pre-push.tracediff.bak` and replaces it. The original hook no longer runs.

### GitHub Actions

In a pull request workflow, install TraceDiff from a trusted source and fetch both commits before this step. Use `fetch-depth: 0` on the checkout step to fetch the full history.

```yaml
- name: Verify the proposed change
  env:
    BASE_SHA: ${{ github.event.pull_request.base.sha }}
    HEAD_SHA: ${{ github.event.pull_request.head.sha }}
  shell: bash
  run: tracediff verify --base "$BASE_SHA" --head "$HEAD_SHA" --format gha
```

The job summary receives the receipt. Both nonzero verdicts fail this step. See [TraceDiff's own CI workflow](.github/workflows/ci.yml) for the Linux, macOS and Windows build matrix.

## Evaluation

<!-- results -->
[Recorded release run](eval_report.json) on macOS (aarch64) · [44 fixtures](tests/fixtures/manifest.json)

| Passed | Precision | Recall | False positive rate | p50 | p95 |
|---:|---:|---:|---:|---:|---:|
| **44/44** | 100.0% | 100.0% | 0.0% | 35 ms | 41 ms |

The six rules produced **30 true positives**, **234 true negatives**, **0 false positives** and **0 false negatives** across this corpus.
<!-- /results -->

Each fixture runs in a temporary Git repository. It passes when its verdict and rule set match the expected values and no forbidden rule appears. The confusion matrix scores each rule once per fixture. The figures above describe this corpus only.

<details>
<summary><strong>Reproduce the checks locally</strong></summary>

Run these commands from the TraceDiff source directory.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo run --release -- eval \
  --fixtures tests/fixtures/manifest.json \
  --out target/eval_report.json \
  --db target/eval.db
```

The separate database keeps fixtures out of your verification history. The short form `cargo run --release -- eval` writes `eval_report.json` in the current directory and uses the default database.

Latency percentiles use nearest rank and exclude fixture setup and the final database insert. Sorted paths and diff counts are deterministic for the same input. Run IDs, timestamps and resource measurements vary.

</details>

---

<p align="center">
  <a href="LICENSE">MIT license</a> &nbsp;·&nbsp;
  <a href="SECURITY.md">Security</a> &nbsp;·&nbsp;
  <a href="https://github.com/nhanlt2007/tracediff/issues">Issues</a> &nbsp;·&nbsp;
  <a href="#quickstart">Back to quickstart ↑</a>
</p>
