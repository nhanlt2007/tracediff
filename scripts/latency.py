"""Time standalone verify calls on tracked, deterministic Python edits."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import sqlite3
import subprocess
import tempfile
from time import perf_counter_ns

from replay import ROOT, replay, require

ROUNDS = 30
WARMUPS = 2
CASES = {"clean": (0, 0), "small": (1, 5), "medium": (20, 50)}


def setup(root, name, files, edits, env):
    repo = root / name
    repo.mkdir()

    def git(*args):
        return subprocess.check_output(
            ["git", "-c", "user.name=Benchmark", "-c", "user.email=bench@example.invalid",
             "-c", "core.hooksPath=.git/disabled", *args], cwd=repo, env=env, text=True)

    def source(count, delta):
        return "".join(f"def price_{i}(x): return x + {i + delta}\n" for i in range(count))

    git("init", "-q", "-b", "main")
    paths = [f"prices_{i:02}.py" for i in range(files)]
    (repo / "README.md").write_text("Price examples\n")
    for path in paths:
        (repo / path).write_text(source(edits, 0))
    git("add", ".")
    git("commit", "-qm", "baseline")
    for path in paths:
        (repo / path).write_text(source(edits, 1))
    stats = git("diff", "--numstat").splitlines()
    require(stats == [f"{edits}\t{edits}\t{path}" for path in paths], "unexpected diff")
    return repo, paths, root / f"{name}.db"


def measure(binary, root):
    env = dict(os.environ, HOME=str(root), USERPROFILE=str(root), GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL=os.devnull)
    cases = {k: setup(root, k, *v, env) for k, v in CASES.items()}
    samples = {k: [] for k in cases}
    false_positives = dict.fromkeys(cases, 0)
    for round_no in range(WARMUPS + ROUNDS):
        for name, (repo, paths, db) in cases.items():
            cmd = [binary, "verify", "--format", "json", "--db", db]
            start = perf_counter_ns()
            run = subprocess.run(cmd, cwd=repo, capture_output=True, env=env)
            elapsed = perf_counter_ns() - start
            require(run.returncode == 0, f"{name} unexpected exit {run.returncode}")
            doc = json.loads(run.stdout)
            require(doc["verdict"] == "PASS" and not doc["findings"], f"{name} false positive")
            require(doc["scope"]["changed_files"] == paths, "missed or extra paths")
            if round_no >= WARMUPS:
                samples[name].append(elapsed)
                false_positives[name] += bool(doc["findings"])

    results = {}
    for name, (_, paths, db) in cases.items():
        with sqlite3.connect(db) as conn:
            require(conn.execute("PRAGMA journal_mode").fetchone() == ("wal",), "WAL disabled")
            rows = conn.execute("SELECT COUNT(*) FROM receipts WHERE verdict='PASS'").fetchone()[0]
            require(rows == ROUNDS + WARMUPS, "missing receipts")
        times = sorted(samples[name])
        metrics = {f"p{p}_ms": times[math.ceil(ROUNDS * p / 100) - 1] / 1e6 for p in (50, 95)}
        results[name] = dict(files=len(paths), lines_replaced=len(paths) * CASES[name][1],
                             **metrics, samples_ns=samples[name], false_positives=false_positives[name])
    return results


def contracts(binary):
    folder = ROOT / "tests" / "fixtures_v2"
    secret = next(case for case in json.loads((folder / "manifest.json").read_bytes())
                  if case["name"].startswith("25_"))
    cases = [
        dict(name="clean", expected_verdict="PASS", expected_rules=[], forbidden_rules=["SECRET_REDACTED"]),
        dict(name="unproven test claim", report="Tests passed\n", expected_verdict="WARN",
             expected_rules=["CLAIM_UNSUPPORTED"], forbidden_rules=["CLAIM_CONTRADICTED"]),
        secret,
    ]
    results = [replay(binary, case, folder) for case in cases]
    require(all(r["passed"] for r in results), "unexpected rule set")
    require([r["verdict"] for r in results] == ["PASS", "WARN", "BLOCK"], "wrong verdict")
    require(results[-1]["rules"] == ["SECRET_REDACTED"], "missing redaction")
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve()
    version = subprocess.check_output([binary, "--version"], text=True).strip()
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    with tempfile.TemporaryDirectory() as tmp:
        results = measure(binary, Path(tmp))
    report = dict(version=version, sha256=digest, platform=platform.platform(),
                  python=platform.python_version(), git=subprocess.check_output(
                      ["git", "--version"], text=True).strip(),
                  warmups=WARMUPS, rounds=ROUNDS, cases=results, contracts=contracts(binary))
    require(hashlib.sha256(binary.read_bytes()).hexdigest() == digest, "binary changed")
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    for name, row in results.items():
        print(name, row["p50_ms"], row["p95_ms"], "ms")
