"""Independent CLI oracle. Applies patches to worktrees, never imports the Rust evaluator."""
import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SAMPLE = b"".join([b"sk-proj-", b"99a8b7c6d5e4f3a2", b"b1c0d9e8f7a6b5c4"])
MASK = b"[REDACTED_SECRET]"


def require(condition, label):
    if not condition:
        raise ValueError(label)


def scan(root):
    for path in root.rglob("*"):
        if path.is_file() and not path.is_symlink():
            require(SAMPLE not in path.read_bytes(), "unmasked canary in output")


def replay(binary, case, folder):
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        repo = tmp / "worktree"
        repo.mkdir()
        def git(*args, data=None):
            return subprocess.run(
                ["git", "-c", "core.hooksPath=.git/disabled", "-c", "user.name=Audit",
                 "-c", "user.email=audit@example.invalid", "-c", "commit.gpgsign=false", *args],
                cwd=repo, input=data, capture_output=True, check=True).stdout
        git("init", "-q")
        for name, text in case.get("before", {}).items():
            p = repo / name
            require(p.resolve().is_relative_to(repo.resolve()), "invalid input")
            p.parent.mkdir(exist_ok=True, parents=True)
            p.write_bytes(text.encode())
        git("add", "-f", ".")
        git("commit", "--allow-empty", "-qm", "baseline")
        if "patch" in case:
            require(Path(case["patch"]).name == case["patch"], "invalid patch path")
            patch = (folder / case["patch"]).read_bytes()
            git("apply", "-", data=patch.replace(b"{{SYNTHETIC_KEY}}", SAMPLE))
        for name, text in case.get("edits", {}).items():
            p = repo / name
            require(p.resolve().is_relative_to(repo.resolve()), "invalid input")
            if text is None:
                p.unlink()
            else:
                p.parent.mkdir(exist_ok=True, parents=True)
                p.write_bytes(text.encode())
        out = tmp / "artifacts"
        out.mkdir()
        db = out / "fresh.db"
        args = [binary, "verify", "--db", db]
        if "report" in case:
            report = tmp / "agent.md"
            report.write_bytes(case["report"].encode())
            args.extend(["--agent-report", report])
        for glob in case.get("scope", []):
            args.extend(["--scope", glob])
        with sqlite3.connect(db) as conn:
            conn.execute("PRAGMA journal_mode=WAL")
            conn.execute("SELECT COUNT(*) FROM sqlite_master").fetchone()
            for export in [False, True]:
                target = out / "receipt.json"
                result = subprocess.run(args + (["--out", target] if export else []),
                                        capture_output=True, cwd=repo)
                require(SAMPLE not in result.stdout + result.stderr, "canary leaked to console")
                require(not export or not result.stdout, "unexpected stdout with --out")
                raw = target.read_bytes() if export else result.stdout
                doc = json.loads(raw)
                require(result.returncode == {"PASS": 0, "WARN": 1, "BLOCK": 2}[doc["verdict"]], "exit mismatch")
                stored = conn.execute("SELECT receipt_json FROM receipts WHERE run_id=?", (doc["run_id"],)).fetchone()
                require(stored and json.loads(stored[0]) == doc, "SQLite mismatch")
                scan(out)
                if case["name"].startswith("23_") and doc["findings"]:
                    f = doc["findings"][0]
                    require((f["line_start"], f["line_end"]) == (140, 165), "definition bounds")
                if case["name"].startswith("22_"):
                    import unicodedata
                    require([unicodedata.normalize("NFC", x) for x in doc["scope"]["changed_files"]] ==
                            ["src/my folder/tệp kiểm thử.rs"], "Unicode path not represented")
                if case["name"].startswith("20_"):
                    require(doc["scope"]["changed_files"] == ["infra/prod.tf", "src/allowed.rs"], "rename lost")
                if case["name"].startswith("25_"):
                    require(MASK in raw and MASK in stored[0].encode(), "missing mask")
                detected = sorted({f["rule_id"] for f in doc["findings"]})
                ok = doc["verdict"] == case["expected_verdict"] and detected == sorted(case["expected_rules"])
                ok &= set(detected).isdisjoint(case["forbidden_rules"])
                if not export:
                    observed = (ok, doc["verdict"], detected)
                else:
                    require(observed == (ok, doc["verdict"], detected), "non-repeatable result")
            require(conn.execute("PRAGMA integrity_check").fetchone() == ("ok",), "SQLite integrity")
        conn.close()
        scan(out)
        return dict(name=case["name"], passed=bool(ok), verdict=doc["verdict"], rules=detected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--out", type=Path, required=True)
    opts = parser.parse_args()
    binary = opts.binary.resolve()
    results = []
    base = ROOT / "tests"
    suites = ["fixtures_v2"] if opts.baseline else ["fixtures", "fixtures_v2"]
    for suite in suites:
        folder = base / suite
        for fixture in json.loads((folder / "manifest.json").read_bytes()):
            if "patch" in fixture and suite == "fixtures":
                continue
            row = replay(binary, fixture, folder)
            results.append(row)
            if not row["passed"]:
                print(row)
    passed = sum(row["passed"] for row in results)
    summary = dict(version=subprocess.check_output([binary, "--version"], text=True).strip(),
                   sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                   passed=passed, total=len(results), results=results)
    opts.out.write_text(json.dumps(summary, indent=2) + "\n")
    print(f"{passed}/{len(results)} independent worktree replays matched")
    if not opts.baseline:
        require(passed == len(results), "unexpected results")
