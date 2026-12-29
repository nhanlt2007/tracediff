"""Build a native archive, then install it into an empty prefix and run the CLI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
HOSTS = {
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
    ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
    ("Windows", "amd64"): "x86_64-pc-windows-msvc",
}
EXE = "tracediff.exe" if os.name == "nt" else "tracediff"
REPO = "https://github.com/nhanlt2007/tracediff"
VERSION = next(line.split('"')[1] for line in (ROOT / "Cargo.toml").read_text().splitlines()
               if line.startswith("version = "))
TAG = f"v{VERSION}"


def require(test, message):
    if not test:
        raise RuntimeError(message)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def smoke(binary):
    with tempfile.TemporaryDirectory(prefix="trace install ") as temp:
        root = Path(temp)
        repo = root / "sample repo"
        repo.mkdir()
        env = dict(os.environ, HOME=temp, USERPROFILE=temp, GIT_CONFIG_NOSYSTEM="1")
        prefix = binary.resolve().parent
        env["PATH"] = os.pathsep.join([str(prefix), env["PATH"]])
        resolved = shutil.which("tracediff", path=env["PATH"])
        require(resolved and Path(resolved).samefile(binary), "PATH resolved a different executable")
        print(f"Testing {resolved} on {platform.system()} {platform.machine()}", flush=True)

        def cli(*args, expected=0, stdin=None):
            result = subprocess.run([resolved, *args], cwd=repo, env=env, input=stdin,
                                    capture_output=True, text=True, timeout=60)
            require(result.returncode == expected, f"{args} returned {result.returncode}: {result.stderr}")
            return result.stdout

        require(cli("--version").strip() == f"tracediff {VERSION}", "wrong installed version")
        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo, env=env, check=True)
        db = root / "smoke.db"
        require(json.loads(cli("verify", "--db", db))["verdict"] == "PASS", "expected PASS")
        claim = root / "report.md"
        claim.write_text("Tests passed\n")
        warn = json.loads(cli("verify", "--agent-report", claim, "--db", db, expected=1))
        require(warn["verdict"] == "WARN", "expected WARN")
        (repo / "test_price.py").write_text("def test_price():\n    assert True\n")
        block = json.loads(cli("verify", "--db", db, expected=2))
        require(block["verdict"] == "BLOCK" and
                "TEST_TAMPERING" in {f["rule_id"] for f in block["findings"]}, "expected BLOCK")
        rows = json.loads(cli("history", "--db", db, "--limit", "3"))
        require([row["verdict"] for row in rows] == ["BLOCK", "WARN", "PASS"], "bad history")
        requests = [("initialize", {"protocolVersion": "2025-06-18"}), ("tools/list", {}),
                    ("tools/call", {"name": "tracediff_verify", "arguments": {}})]
        wire = "".join(json.dumps(dict(jsonrpc="2.0", id=i, method=m, params=p)) + "\n"
                       for i, (m, p) in enumerate(requests))
        replies = list(map(json.loads, cli("mcp", "--db", db, stdin=wire).splitlines()))
        require(len(replies) == 3 and replies[1]["result"]["tools"][0]["name"] == "tracediff_verify"
                and json.loads(replies[2]["result"]["content"][0]["text"])["verdict"] == "BLOCK",
                "invalid MCP result")
        print(f"tracediff {VERSION}: PASS 0, WARN 1, BLOCK 2, SQLite history, MCP OK")


def package(archive, source):
    contents = {EXE: source, "LICENSE": ROOT / "LICENSE", "README.md": ROOT / "README.md"}
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            for name, path in contents.items():
                bundle.write(path, name)
    else:
        with tarfile.open(archive, "w:gz") as bundle:
            for name, path in contents.items():
                bundle.add(path, arcname=name)
    print(sha256(archive), archive.name)


def install(archive):
    with tempfile.TemporaryDirectory() as folder:
        binary = Path(folder) / "bin" / EXE
        binary.parent.mkdir()
        if archive.suffix == ".zip":
            with zipfile.ZipFile(archive) as bundle:
                binary.write_bytes(bundle.read(EXE))
        else:
            with tarfile.open(archive) as bundle:
                member = bundle.getmember(EXE)
                require(member.isfile() and member.mode & 0o111, "missing executable permission")
                with bundle.extractfile(member) as stream:
                    binary.write_bytes(stream.read())
                binary.chmod(0o755)
        smoke(binary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["build", "download", "test"])
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--target")
    args = parser.parse_args()
    if args.action == "test":
        require(args.binary is not None, "provide --binary")
        smoke(args.binary)
    else:
        host = HOSTS[(platform.system(), platform.machine().lower())]
        require(not args.target or args.target == host, "unexpected runner architecture")
        ext = "zip" if os.name == "nt" else "tar.gz"
        out = ROOT / "target" / "dist"
        out.mkdir(exist_ok=True, parents=True)
        asset = out / f"tracediff-{TAG}-{host}.{ext}"
        if args.action == "build":
            package(asset, ROOT / "target" / "release" / EXE)
        else:
            url = f"{REPO}/releases/download/{TAG}"
            with urllib.request.urlopen(f"{url}/SHA256SUMS", timeout=60) as response:
                manifest = response.read()
                (out / "SHA256SUMS").write_bytes(manifest)
                checks = {name: digest for digest, name in
                          (line.split() for line in manifest.decode().splitlines())}
            with urllib.request.urlopen(f"{url}/{asset.name}", timeout=90) as response:
                asset.write_bytes(response.read())
            require(sha256(asset) == checks[asset.name], "download checksum mismatch")
            print("Verified release download", asset.name, sha256(asset))
        install(asset)
