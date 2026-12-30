# TraceDiff 0.2.2 verification

[Raw wall times](latency-v0.2.2.json) · [Fixture results](eval-v0.2.2.json) · [CLI replay](replay-v0.2.2.json)

## What a CLI invocation costs

| Worktree | Changed Python files | Lines replaced | Measured calls | p50 (ms) | p95 (ms) | Calls with findings |
|:---|---:|---:|---:|---:|---:|---:|
| Clean | 0 | 0 | 30 | 43.916542 | 85.133209 | 0 |
| Small | 1 | 5 | 30 | 64.163583 | 98.009875 | 0 |
| Medium | 20 | 1,000 | 30 | 434.048750 | 748.443083 | 0 |

Each round runs clean, small and medium in order. We discard two warmup rounds
and keep the next 30. Each invocation starts a new process. The wall clock
starts before launch and stops after the process exits and its pipes are read.
This includes Git inspection, JSON output and a receipt write to the worktree's
own temporary SQLite WAL database outside the repository. Setup and JSON
validation happen outside the timer. The runner checks Git's line counts and
the receipt's list of changed paths. Percentiles use nearest rank, the 15th
and 29th sorted samples out of 30. No tests or linters run inside verify.

Each edit increments the offset in a one-line Python function. Repeated trials
measure timing variation on three fixed inputs. The absence of findings on
these inputs says little about false positives on other repositories.

## Verdict and redaction checks

| Input | Exit | Verdict | Observed rules |
|:---|---:|:---|:---|
| Clean Git worktree | 0 | PASS | None |
| Report says tests passed without evidence | 1 | WARN | CLAIM_UNSUPPORTED |
| Synthetic credential in a comment, fixture 25 | 2 | BLOCK | SECRET_REDACTED |

The replay compares stdout and JSON file exports with stored receipts, checks
for the mask and scans both output streams, exports, the database and its
sidecars for the original synthetic value. The full 56-case replay matched the
fixture labels. An independent recount of the SQLite receipts found 38 TP,
298 TN, 0 FP and 0 FN across 336 fixture/rule pairs. The fixture evaluator
reported p50 of 39 ms and p95 of 79 ms using the engine's internal clock.
Those timings exclude process startup and the final insert. The fixture
labels are shared by both checks.

## Environment and reproduction

Measured on macOS 27.3.1 (26C91), arm64, Apple M5 Pro, 15 logical CPUs,
24 GiB RAM, Git 2.54.0 (Apple Git-157), Python 3.14.7, rustc 1.101.0
(4fe83d837), Cargo 1.101.0 (6b5fa4792), local release build with Cargo.lock.
The raw report records the executable's SHA-256. Other builds and hosts can
produce different hashes and timings.

From the 0.2.2 source tree on macOS or Linux, with Python 3.9+ and Git installed,
run the following. The scripts use temporary repositories and databases.

```sh
cargo build --release --locked
target/release/tracediff --version
python3 -B scripts/latency.py target/release/tracediff --out target/latency.json
python3 -B scripts/replay.py target/release/tracediff --out target/replay.json
python3 -B scripts/audit.py target/release/tracediff --replay target/replay.json --out target/audit.json
python3 -B scripts/distribution.py test --binary target/release/tracediff
```
