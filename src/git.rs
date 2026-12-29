use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

fn command(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null());
    cmd
}

pub fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = command(root)
        .args(args)
        .output()
        .context("Git is required")?;
    ensure!(
        out.status.success(),
        "git {} failed",
        args.first().copied().unwrap_or_default()
    );
    Ok(out.stdout)
}
fn value(root: &Path, args: &[&str]) -> Result<String> {
    let mut v = String::from_utf8(git(root, args)?)?;
    if v.ends_with('\n') {
        v.pop();
    }
    Ok(v)
}
fn resolve(root: &Path, name: &str) -> Result<String> {
    value(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{tree}}"),
        ],
    )
}
pub struct Repo {
    pub root: PathBuf,
    pub base: String,
    pub head: Option<String>,
    pub base_label: String,
    pub head_label: String,
}
impl Repo {
    pub fn open(cwd: &Path, base: Option<&str>, head: Option<&str>) -> Result<Self> {
        let root = PathBuf::from(
            value(cwd, &["rev-parse", "--show-toplevel"]).context("run inside a Git worktree")?,
        );
        let mut label = base.unwrap_or("HEAD").to_owned();
        let tree = match resolve(&root, &label) {
            Ok(tree) => tree,
            Err(_)
                if base.is_none()
                    && value(&root, &["symbolic-ref", "-q", "HEAD"]).is_ok()
                    && git(&root, &["rev-parse", "--verify", "HEAD"]).is_err() =>
            {
                label = "EMPTY".into();
                value(&root, &["hash-object", "-t", "tree", "--stdin"])?
            }
            Err(e) => return Err(e).context("invalid base revision"),
        };
        let target = head
            .map(|r| resolve(&root, r))
            .transpose()
            .context("invalid head revision")?;
        Ok(Self {
            root,
            base: tree,
            head: target,
            base_label: label,
            head_label: head.unwrap_or("WORKTREE").into(),
        })
    }
    pub fn paths(&self) -> Result<BTreeSet<String>> {
        // No rename collapsing. Both sides of every move must be authorized.
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            &self.base,
        ];
        if let Some(head) = &self.head {
            args.push(head)
        }
        args.push("--");
        let mut bytes = git(&self.root, &args)?;
        if self.head.is_none() {
            bytes.extend(git(
                &self.root,
                &["ls-files", "--others", "--exclude-standard", "-z"],
            )?);
        }
        Ok(String::from_utf8(bytes)
            .context("Git paths must be UTF-8")?
            .split_terminator('\0')
            .map(str::to_owned)
            .collect())
    }
    pub fn before(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.blob(&self.base, path)
    }
    fn blob(&self, tree: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let data = git(
            &self.root,
            &["--literal-pathspecs", "ls-tree", "-z", tree, "--", path],
        )?;
        if data.is_empty() {
            return Ok(None);
        }
        let meta = std::str::from_utf8(data.split(|b| *b == b'\t').next().unwrap_or_default())?;
        if !meta.contains(" blob ") {
            return Ok(None);
        }
        Ok(Some(git(
            &self.root,
            &[
                "cat-file",
                "blob",
                meta.split_whitespace().nth(2).context("invalid tree")?,
            ],
        )?))
    }
    pub fn after(&self, path: &str) -> Result<Option<Vec<u8>>> {
        if !safe_path(path) {
            return Ok(None);
        }
        if let Some(head) = &self.head {
            return self.blob(head, path);
        }
        let mut current = self.root.clone();
        for part in Path::new(path).components() {
            current.push(part);
            let info = match fs::symlink_metadata(&current) {
                Ok(info) => info,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            };
            if info.is_symlink() {
                return if current == self.root.join(path) {
                    Ok(Some(
                        fs::read_link(current)?
                            .to_string_lossy()
                            .into_owned()
                            .into_bytes(),
                    ))
                } else {
                    Ok(None)
                };
            }
            if !info.is_dir() && !info.is_file() {
                return Ok(None);
            }
            if info.is_dir() && current == self.root.join(path) {
                return Ok(None);
            }
        }
        Ok(Some(fs::read(current)?))
    }
}
pub fn safe_path(s: &str) -> bool {
    !s.is_empty()
        && Path::new(s)
            .components()
            .all(|p| matches!(p,Component::Normal(n) if !n.eq_ignore_ascii_case(".git")))
}

const HOOK: &str = r#"#!/bin/sh
# TraceDiff pre-push v1
set -eu
while read -r local_ref local_oid remote_ref remote_oid; do
    case "$local_oid" in *[!0]*) ;; *) continue ;; esac
    case "$remote_oid" in
        *[!0]*) base=$remote_oid ;;
        *) base=$(git hash-object -t tree --stdin </dev/null) ;;
    esac
    tracediff verify --base "$base" --head "$local_oid" --format markdown </dev/null >&2 || exit $?
done
"#;

pub fn install(cwd: &Path, force: bool) -> Result<()> {
    let hooks = cwd.join(value(cwd, &["rev-parse", "--git-path", "hooks"])?);
    fs::create_dir_all(&hooks)?;
    let path = hooks.join("pre-push");
    let mut temp = tempfile::NamedTempFile::new_in(&hooks)?;
    temp.write_all(HOOK.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    if path.symlink_metadata().is_ok() {
        if fs::read(&path).is_ok_and(|b| b == HOOK.as_bytes()) {
            return Ok(());
        }
        if !force {
            bail!("pre-push already exists. Use --force to back it up first")
        }
        ensure!(
            path.symlink_metadata()?.is_file(),
            "refusing to replace a non-regular hook"
        );
        fs::hard_link(&path, hooks.join("pre-push.tracediff.bak"))
            .context("cannot safely back up existing hook")?;
        temp.persist(&path)?;
    } else {
        temp.persist_noclobber(&path)?;
    }
    eprintln!("Installed TraceDiff pre-push check");
    Ok(())
}
