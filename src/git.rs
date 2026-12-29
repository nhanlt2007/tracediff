use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

pub(crate) fn command(root: &Path) -> Command {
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
pub(crate) fn value(root: &Path, args: &[&str]) -> Result<String> {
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
    fn link_target(&self, path: &str) -> Result<Option<String>> {
        if let Some(tree) = &self.head {
            let info = git(
                &self.root,
                &["--literal-pathspecs", "ls-tree", "-z", tree, "--", path],
            )?;
            if info.starts_with(b"120000 ") {
                return self
                    .blob(tree, path)?
                    .map(String::from_utf8)
                    .transpose()
                    .map_err(Into::into);
            }
        } else {
            let p = self.root.join(path);
            match fs::symlink_metadata(&p) {
                Ok(m) if m.is_symlink() => {
                    return Ok(Some(
                        fs::read_link(p)?
                            .into_os_string()
                            .into_string()
                            .map_err(|_| anyhow::anyhow!("non-UTF8 link target"))?,
                    ));
                }
                Err(e)
                    if !matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Err(e.into());
                }
                _ => {}
            }
        }
        Ok(None)
    }

    // Resolve one component at a time, including dangling targets. Never open a target.
    pub fn link_escapes(&self, path: &str) -> Result<bool> {
        let mut pending: std::collections::VecDeque<String> =
            path.split('/').map(String::from).collect();
        let mut resolved = Vec::new();
        let mut hops = 0;
        while let Some(part) = pending.pop_front() {
            match part.as_str() {
                "" | "." => continue,
                ".." => {
                    if resolved.pop().is_none() {
                        return Ok(true);
                    }
                    continue;
                }
                _ => {}
            }
            if part.eq_ignore_ascii_case(".git") {
                return Ok(true);
            }
            resolved.push(part);
            if let Some(target) = self.link_target(&resolved.join("/"))? {
                hops += 1;
                let target = target.replace('\\', "/");
                if hops > 40 || target.starts_with('/') || target.as_bytes().get(1) == Some(&b':') {
                    return Ok(true);
                }
                resolved.pop();
                for item in target.rsplit('/') {
                    pending.push_front(item.to_owned())
                }
            }
        }
        Ok(false)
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
