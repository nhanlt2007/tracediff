# Verification record · v0.2.0

## Baseline

The starting point was [1374fe8](https://github.com/nhanlt2007/tracediff/commit/1374fe8).
A fresh release build of that source reproduced the original 44 passing cases.
[Independent replay](baseline.json) matched 7 of the 12 additional labels.
The same diff files and labels were used again for v0.2.0.

| Case | v0.1.0 | Expected | What changed |
|---|---|---|---|
| 17 | PASS | BLOCK | A constant and a dead branch inflated the count of assertions. |
| 21 | PASS | BLOCK | An allowed link name pointed outside the worktree. |
| 23 | PASS | BLOCK | The actual function occupies lines 140–165, outside the cited lines. |
| 24 | PASS | WARN | A comment contained the name of a nonexistent function. |
| 25 | WARN | BLOCK | A recognized token was masked but the severity was too low. |

The old implementation did catch the multiline deletion and the rename in this suite.
The new integration tests also exercise cross-scope assertion replacement, stale
command results, chained symlinks, hook restoration, malformed RPC and summary escaping.
Integration tests are excluded from the benchmark counts.

## Independent checks

1. [The combined manifest](../tests/fixtures/manifest.json) keeps the original 44
   cases and adds [12 labeled Git patches](../tests/fixtures_v2/manifest.json).
   Rust applies those patches to a temporary index and compares Git trees. This
   preserves mode 120000 even on systems without native symlink support.
2. [The Python runner](../scripts/replay.py) reconstructs real worktrees from
   the original input and applies patches through Git. It invokes the standalone
   CLI twice per case, through stdout and file export, in a fresh database.
   It checks the process status, exact rule IDs, stored receipt equality and
   special path, symbol and masking invariants. See [replay.json](replay.json).
3. [The audit script](../scripts/audit.py) runs the same binary's evaluator against
   another fresh SQLite database. It recalculates verdict agreement, rule counts,
   ratios and nearest-rank latency percentiles from stored receipts. It compares
   those numbers and every case with [eval_report.json](eval_report.json) and
   the worktree replay. Timing inputs come from the engine's own clock.
4. The synthetic value in case 25 is assembled only for temporary test input.
   The runner inspects stdout, stderr, exports, database and sidecars for its
   exact bytes and requires the mask in both persisted and exported receipts.
   The audit checks the release executable and evaluation artifacts too. This
   is a scoped canary test. Temporary input files and Git objects contain test
   data during execution. No machine-wide sanitization claim is made.

Run from the repository root on macOS or Linux with Python 3.9+ and Git.

```sh
cargo build --release --locked
python3 -B scripts/replay.py target/release/tracediff --out target/replay.json
python3 -B scripts/audit.py target/release/tracediff --replay target/replay.json --out target/crosscheck.json
```

The recorded macOS arm64 executable and JSON files are listed in
[SHA256SUMS](SHA256SUMS). Verify with `shasum -a 256 -c SHA256SUMS` from the
directory containing all three downloaded release assets and the checksum file.
The binary is ad hoc signed for Apple Silicon. It has no Developer ID signature
or Apple notarization.

Both paths use the same detector and labels. Agreement tests the evaluation
pipeline and the delivered binary. These fixtures are a known regression suite,
not a held-out estimate of field accuracy.
