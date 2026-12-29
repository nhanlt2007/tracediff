"""Recompute eval metrics from a fresh database and compare them to CLI replay."""
import argparse
import hashlib
import json
import math
import sqlite3
import subprocess
import tempfile
from pathlib import Path

from replay import MASK, ROOT, SAMPLE, require, scan

RULES = {"SCOPE_VIOLATION", "TEST_TAMPERING", "LINT_WEAKENED",
         "CLAIM_UNSUPPORTED", "CLAIM_CONTRADICTED", "SECRET_REDACTED"}


def audit(binary, replay, out):
    sha = hashlib.sha256(binary.read_bytes()).hexdigest()
    require(sha == replay["sha256"], "replayed executable differs")
    require(SAMPLE not in binary.read_bytes(), "plaintext canary in binary")
    manifest = ROOT / "tests/fixtures/manifest.json"
    fixtures = json.loads(manifest.read_bytes())
    extra = json.loads((ROOT / "tests/fixtures_v2/manifest.json").read_bytes())
    require(extra == [f for f in fixtures if "patch" in f], "inconsistent fixture labels")
    require(len(set(x["name"] for x in fixtures)) == len(fixtures), "duplicate fixture name")
    with tempfile.TemporaryDirectory() as tmp:
        dest = Path(tmp)
        db = dest / "receipts.db"
        report = dest / "eval_report.json"
        conn = sqlite3.connect(db)
        try:
            require(conn.execute("PRAGMA journal_mode=WAL").fetchone()[0] == "wal", "WAL disabled")
            conn.execute("SELECT COUNT(*) FROM sqlite_master").fetchone()
            p = subprocess.run([binary, "eval", "--db", db, "--out", report, "--fixtures", manifest],
                               cwd=ROOT, capture_output=True, check=True)
            require(SAMPLE not in p.stdout + p.stderr, "unmasked canary on console")
            scan(dest)
            require(conn.execute("PRAGMA integrity_check").fetchone() == ("ok",), "database corrupt")
            rows = conn.execute("SELECT run_id, verdict, receipt_json FROM receipts ORDER BY rowid").fetchall()
            data = json.loads(report.read_bytes())
            require(len(rows) == len(fixtures) == len(data["results"]) == len(replay["results"]),
                    "missing or additional cases")
            counts = dict(TP=0, FP=0, TN=0, FN=0)
            elapsed = []
            for fixture, row, result, other in zip(fixtures, rows, data["results"], replay["results"]):
                name = fixture["name"]
                doc = json.loads(row[2])
                require(row[0] == doc["run_id"] and row[1] == doc["verdict"], "invalid row")
                require(doc["ignored_rules"] == [], "rule ignored during scoring")
                expected = set(fixture["expected_rules"])
                actual = set(f["rule_id"] for f in doc["findings"])
                require(RULES - expected == set(fixture["forbidden_rules"]), name)
                for key in RULES:
                    label = ("T" if (key in actual) == (key in expected) else "F")
                    counts[label + ("P" if key in actual else "N")] += 1
                require(actual == expected and row[1] == fixture["expected_verdict"], name)
                for view in [result, other]:
                    require(view["name"] == name and view["verdict"] == row[1] and
                            view["passed"] and set(view["rules"]) == actual, name)
                elapsed.append(doc["summary"]["elapsed_ms"])
                require(result["elapsed_ms"] == elapsed[-1], name)
                if name.startswith("25_"):
                    require(MASK in row[2].encode() and doc["redactions"]["count"] > 0, name)
                if name.startswith("26_"):
                    require(doc["redactions"]["count"] == 0, name)
                if name.startswith("23_"):
                    f = doc["findings"][0]
                    require((f["line_start"], f["line_end"]) == (140, 165), name)
            elapsed.sort()
            n = len(rows)
            tp, fp, tn, fn = [counts[k] for k in ["TP", "FP", "TN", "FN"]]
            expected_metrics = dict(**counts, Precision=tp/(tp+fp), Recall=tp/(tp+fn),
                                    FPR=fp/(fp+tn), p50_ms=elapsed[math.ceil(n*.50)-1],
                                    p95_ms=elapsed[math.ceil(n*.95)-1], fixtures=n, passed=n, failed=0)
            require(all(data[k] == v for k, v in expected_metrics.items()), "eval metrics differ")
            require("tracediff " + data["version"] == replay["version"] and data["profile"] == "release", "wrong release")
        finally:
            conn.close()
        scan(dest)
        require(sha == hashlib.sha256(binary.read_bytes()).hexdigest(), "binary changed")
        out.write_bytes(report.read_bytes())
        print(sha, expected_metrics)


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("binary", type=Path)
    cli.add_argument("--replay", type=Path, required=True)
    cli.add_argument("--out", type=Path, required=True)
    args = cli.parse_args()
    audit(args.binary.resolve(), json.loads(args.replay.read_bytes()), args.out)
