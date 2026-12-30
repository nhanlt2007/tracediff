<p align="center">
  <a href="assets/logo.svg"><img src="assets/banner.svg" width="100%" alt="TraceDiff: Local-First Verification Receipt Engine for AI Coding Agents &amp; Diffs"></a>
</p>

<p align="center">
  <strong>Verify what your AI agent actually changed—not what it claims.</strong><br>
  One offline Rust binary producing deterministic diffs, test/lint receipts, and CI exit codes.
</p>

<p align="center">
  <a href="https://github.com/nhanlt2007/tracediff/actions/workflows/ci.yml"><img alt="Build and test status" src="https://img.shields.io/github/actions/workflow/status/nhanlt2007/tracediff/ci.yml?branch=main&amp;style=flat-square&amp;label=CI&amp;labelColor=0B2044&amp;logo=githubactions&amp;logoColor=white"></a>
  <a href="https://crates.io/crates/tracediff"><img alt="Latest version on crates.io" src="https://img.shields.io/crates/v/tracediff.svg?style=flat-square&amp;label=crates.io&amp;labelColor=0B2044&amp;color=42BAFF"></a>
  <a href="Cargo.toml"><img alt="Rust edition 2024" src="https://img.shields.io/badge/Rust-2024-42BAFF?style=flat-square&amp;labelColor=0B2044&amp;logo=rust&amp;logoColor=white"></a>
  <a href="#evaluation"><img alt="56 of 56 fixtures passed" src="https://img.shields.io/badge/fixtures-56%2F56-24E1DC?style=flat-square&amp;labelColor=0B2044"></a>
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

**Cargo · Windows, Linux and macOS** · Requires stable Rust, Git and a C toolchain.

The first crates.io upload is pending. Until the registry lists TraceDiff,
use the Git install below or run `cargo install --locked --path .` from this
0.2.2 checkout. Once published, install from the registry with

```sh
cargo install tracediff
tracediff --version
```

**macOS with Homebrew** · Install from the [TraceDiff tap](https://github.com/nhanlt2007/homebrew-tap).

```sh
brew install nhanlt2007/tap/tracediff
```

**From Git** · Build the published v0.2.1 tag from source.

```sh
cargo install --locked --git https://github.com/nhanlt2007/tracediff.git --tag v0.2.1 tracediff
```

**Prebuilt CLI · v0.2.1** · [Release notes](https://github.com/nhanlt2007/tracediff/releases/tag/v0.2.1) · [SHA256SUMS](https://github.com/nhanlt2007/tracediff/releases/download/v0.2.1/SHA256SUMS)

| Platform | Download |
|:---|:---|
| Windows x64 | [ZIP](https://github.com/nhanlt2007/tracediff/releases/download/v0.2.1/tracediff-v0.2.1-x86_64-pc-windows-msvc.zip) |
| Linux x64 (glibc, built on Ubuntu 22.04) | [tar.gz](https://github.com/nhanlt2007/tracediff/releases/download/v0.2.1/tracediff-v0.2.1-x86_64-unknown-linux-gnu.tar.gz) |
| macOS Apple Silicon | [tar.gz](https://github.com/nhanlt2007/tracediff/releases/download/v0.2.1/tracediff-v0.2.1-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [tar.gz](https://github.com/nhanlt2007/tracediff/releases/download/v0.2.1/tracediff-v0.2.1-x86_64-apple-darwin.tar.gz) |

Check the archive against SHA256SUMS before extracting it. Put `tracediff` or
`tracediff.exe` in a directory on your `PATH`. Git is required at runtime.
Run `tracediff --version` to confirm the installed version.

> [!IMPORTANT]
> The macOS archives lack Apple Developer ID signing and notarization. Gatekeeper
> may reject browser downloads. Use the Cargo source build if macOS blocks the
> binary. Windows packages are unsigned.

<details>
<summary>Verify a download and install from the terminal</summary>

In a new directory containing one archive and SHA256SUMS, use the commands
for your platform. On macOS and Linux, set `archive` to your downloaded file.

```sh
archive=tracediff-v0.2.1-x86_64-unknown-linux-gnu.tar.gz
grep -F "  $archive" SHA256SUMS | shasum -a 256 -c - &&
  tar -xzf "$archive" tracediff &&
  mkdir -p "$HOME/.local/bin" &&
  install -m 755 tracediff "$HOME/.local/bin/tracediff"
export PATH="$HOME/.local/bin:$PATH"
tracediff --version
```

In Windows PowerShell, use a new install directory.

```powershell
$archive = "tracediff-v0.2.1-x86_64-pc-windows-msvc.zip"
$actual = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLowerInvariant()
if ((Get-Content SHA256SUMS) -notcontains "$actual  $archive") { throw "Checksum mismatch" }
$dest = Join-Path $env:LOCALAPPDATA "TraceDiff"
Expand-Archive -LiteralPath $archive -DestinationPath $dest
$env:Path = "$dest;$env:Path"
tracediff --version
```

The PATH adjustments apply to this terminal session. Add the install directory
to your user PATH for future sessions. To build from a local checkout instead,
run `cargo install --locked --path .` at the tagged source root.

</details>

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

Each command runs once in the repository root. The receipt records its command, exit status, duration and SHA-256 snapshot. Child stdout and stderr are discarded. TraceDiff compares the Git base, HEAD, changed paths and contents before and after each check and again before scanning. A failed command or a changed snapshot blocks verification.

For an exact command claim, write `` `cargo test --workspace` passed `` in the report. The command must match a check from this run. A different or missing command leaves the claim unsupported. A conflicting exit status contradicts the claim. Generic statements such as “Tests passed” refer to the supplied test command. You choose which commands are meaningful.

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
| `SCOPE_VIOLATION` | **BLOCK** | A path misses every allowed glob or a symlink escapes the repository, cycles or uses an absolute target. |
| `TEST_TAMPERING` | **BLOCK** | An assertion disappears, becomes constant or unreachable, or a test gains a skip marker. |
| `LINT_WEAKENED` | **BLOCK** | A recognized lint or type check becomes less strict, or a suppression appears. |
| `CLAIM_CONTRADICTED` | **BLOCK** | The diff or a recorded check conflicts with the agent's statement. |
| `CLAIM_UNSUPPORTED` | **WARN** | A citation cannot be resolved or a claimed check has no recorded result. |
| `SECRET_REDACTED` | **BLOCK / WARN** | Recognized tokens and private keys block. Generic credential assignments and entropy matches warn. |

Repeat `--ignore-rule ID` for explicit exceptions. Receipts retain the ignored IDs. TraceDiff still masks detected values with `[REDACTED_SECRET]` before storage and output. Entropy checks exclude standard UUIDs and full hexadecimal Git object IDs.

### Agent reports

Use `--agent-report FILE` with UTF-8 text or Markdown. Write one claim per line with at most one citation. These examples show supported English phrasing.

```text
Updated src/parser.rs:12-18::parse
Deleted old/parser.rs
Updated `src/file with spaces.rs`
All tests passed
```

Tree-sitter finds function, class, struct and related declarations in Rust, Python, JavaScript/JSX and TypeScript/TSX. TraceDiff checks one-based inclusive ranges against the declaration span. A missing definition is unsupported. A modification claim citing a different span is contradicted. GitHub-style `src/parser.rs#L12-L18` works too. A standalone symbol claim searches changed files.

| Status | Meaning |
|:---|:---|
| `VERIFIED` | The evidence matches the supported part of the claim. |
| `UNSUPPORTED` | A path, line range, symbol or check result is missing. |
| `CONTRADICTED` | The evidence conflicts with the claim. |
| `UNCHECKED` | The verifier could not interpret the statement. |

**Review limits.** Tree-sitter separates syntax from examples in comments and strings. TraceDiff checks assertion counts by scope, selected constant expressions, disabled tests and literal false branches. It can miss indirect control flow, equal-count replacement within a scope, generated code and macros. Renaming or moving a test may require review. Configuration rules and fallback checks for other languages use text patterns. Binary content and nested submodule contents do not receive full source checks. Receipts are unsigned and may contain sensitive paths or prose. [Read the security policy](SECURITY.md) before sharing them.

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

An executable pre-push hook is preserved as `pre-push.tracediff.bak` and runs first with the original arguments and ref updates. Its failure stops the push. An inactive file requires `--force` to back it up. Installation refuses to overwrite a backup or follow a hook symlink.

Run `tracediff hook uninstall` to restore the original hook or remove the unmodified wrapper. The installer refuses shared hook directories outside the repository.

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

[**0.2.2 CLI benchmark**](benchmarks/RESULTS.md) · End-to-end timings, raw samples,
exit codes and redaction checks. The table below uses the fixture engine's clock.

<!-- results -->
[0.2.2 fixture results](benchmarks/eval-v0.2.2.json) · macOS arm64 · [Historical v0.2.0 audit](benchmarks/README.md)

| Fixtures passed | Precision | Recall | FPR | p50 | p95 |
|---:|---:|---:|---:|---:|---:|
| **56/56** | 100.0% | 100.0% | 0.0% | 39 ms | 79 ms |

| TP | FP | TN | FN |
|---:|---:|---:|---:|
| 38 | 0 | 298 | 0 |
<!-- /results -->

[All fixtures](tests/fixtures/manifest.json) run in temporary Git repositories. A case must match its expected verdict and exact rule set. Each rule counts once per fixture. These figures describe this regression corpus only.

A [separate CLI replay](benchmarks/replay-v0.2.2.json) applied the patches to worktrees, compared stdout and JSON exports with SQLite, and checked a synthetic token for leaks. The [baseline report](benchmarks/baseline.json) records the same adversarial patches against v0.1.0.

<details>
<summary><strong>Reproduce the checks locally</strong></summary>

Run from the 0.2.2 source directory on macOS or Linux. The version check
guards against benchmarking a previous installation on your PATH.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --locked --release
test "$(target/release/tracediff --version)" = "tracediff 0.2.2"
python3 -B scripts/latency.py target/release/tracediff --out target/latency.json
cargo run --release --locked -- eval \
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
