use crate::git::value;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const START: &str = r#"#!/bin/sh
# TraceDiff pre-push v2
set -eu
umask 077
refs=$(mktemp "${TMPDIR:-/tmp}/tracediff-refs.XXXXXXXX")
trap 'rm -f "$refs"' EXIT
trap 'exit 2' HUP INT TERM
cat > "$refs"
"#;
const CHAIN: &str = r#"previous="$0.tracediff.bak"
if [ ! -f "$previous" ]; then
    echo "TraceDiff: missing previous hook" >&2
    exit 2
fi
if [ -x "$previous" ]; then
    "$previous" "$@" < "$refs" || exit $?
fi
"#;
const CHECK: &str = r#"while read -r local_ref local_oid remote_ref remote_oid; do
    case "$local_oid" in *[!0]*) ;; *) continue ;; esac
    case "$remote_oid" in
        *[!0]*) base=$remote_oid ;;
        *) base=$(git hash-object -t tree --stdin </dev/null) ;;
    esac
    tracediff verify --base "$base" --head "$local_oid" --format markdown </dev/null >&2 || exit $?
done < "$refs"
"#;
fn script(chain: bool) -> String {
    [START, if chain { CHAIN } else { "" }, CHECK].concat()
}

fn paths(cwd: &Path) -> Result<(PathBuf, PathBuf)> {
    let root = PathBuf::from(value(cwd, &["rev-parse", "--show-toplevel"])?);
    let hooks = root.join(value(&root, &["rev-parse", "--git-path", "hooks"])?);
    let common = root.join(value(&root, &["rev-parse", "--git-common-dir"])?);
    // Don't silently install a repository check in a shared global hooks path.
    let absolute = std::path::absolute(&hooks)?;
    let mut ancestor = absolute.as_path();
    while !ancestor.try_exists()? {
        ancestor = ancestor.parent().context("missing hook directory")?
    }
    let actual = ancestor.canonicalize()?;
    ensure!(
        !absolute
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
            && (actual.starts_with(root.canonicalize()?)
                || actual.starts_with(common.canonicalize()?)),
        "refusing to modify a hooks directory outside this repository"
    );
    fs::create_dir_all(&hooks)?;
    Ok((hooks.join("pre-push"), hooks.join("pre-push.tracediff.bak")))
}
fn existing(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            ensure!(m.is_file(), "refusing to replace a non-regular hook");
            Ok(Some(fs::read(path)?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn install(cwd: &Path, force: bool) -> Result<()> {
    let (path, backup) = paths(cwd)?;
    let old = existing(&path)?;
    if let Some(bytes) = old.as_ref() {
        if bytes == script(false).as_bytes() {
            return Ok(());
        }
        if bytes == script(true).as_bytes() {
            ensure!(existing(&backup)?.is_some(), "missing chained hook");
            return Ok(());
        }
        ensure!(
            !bytes.starts_with(START.as_bytes()),
            "modified TraceDiff hook, preserving local edits"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                force || path.metadata()?.permissions().mode() & 0o111 != 0,
                "inactive pre-push file exists, use --force to preserve it as a backup"
            );
        }
        #[cfg(not(unix))]
        ensure!(
            force || bytes.starts_with(b"#!"),
            "inactive pre-push file exists, use --force to preserve it as a backup"
        );
    }
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("hook directory")?)?;
    temp.write_all(script(old.is_some()).as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    temp.as_file().sync_all()?;
    if old.is_some() {
        fs::hard_link(&path, &backup).context("cannot safely preserve previous hook")?;
        ensure!(
            existing(&backup)? == old && existing(&path)? == old,
            "pre-push changed during install"
        );
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}
pub fn uninstall(cwd: &Path) -> Result<()> {
    let (path, backup) = paths(cwd)?;
    let Some(bytes) = existing(&path)? else {
        return Ok(());
    };
    if bytes == script(true).as_bytes() {
        ensure!(existing(&backup)?.is_some(), "missing original hook");
        fs::rename(backup, path)?;
    } else {
        ensure!(
            bytes == script(false).as_bytes(),
            "refusing to remove a modified or unrelated pre-push hook"
        );
        fs::remove_file(path)?;
    }
    Ok(())
}
