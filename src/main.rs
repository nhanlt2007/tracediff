#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

macro_rules! pattern {
    ($s:literal) => {
        lazy_regex::regex!($s)
    };
}

mod engine;
mod evaluation;
mod git;
mod hook;
mod mcp;
mod redact;
mod rules;
mod store;

#[derive(Parser)]
#[command(
    version,
    about = "Verify an agent's changes against Git and issue a local receipt"
)]
struct Cli {
    /// Override ~/.tracediff/receipts.db
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Inspect staged, unstaged and untracked changes, or a revision range
    Verify(Verify),
    /// List recent receipts as JSON
    History {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Compare two stored receipts
    Compare { run_a: String, run_b: String },
    /// Run the regression corpus in isolated Git repositories
    Eval {
        #[arg(long, default_value = "tests/fixtures/manifest.json")]
        fixtures: PathBuf,
        #[arg(long, default_value = "eval_report.json")]
        out: PathBuf,
    },
    /// Manage the repository pre-push hook
    Hook {
        #[command(subcommand)]
        action: Hook,
    },
    /// Serve JSON-RPC requests on standard input
    Mcp,
}

#[derive(Subcommand)]
enum Hook {
    /// Restore the previous hook or remove an unmodified TraceDiff hook.
    Uninstall,
    /// Chain an existing executable pre-push hook. --force also backs up inactive files.
    Install {
        #[arg(long)]
        force: bool,
    },
}

#[derive(ValueEnum, Default, Clone, Copy)]
enum Format {
    #[default]
    Json,
    Markdown,
    Gha,
}

#[derive(Args, Default)]
struct Verify {
    /// Allowed repository-relative glob. Repeat for multiple patterns.
    #[arg(long, value_delimiter = ',')]
    scope: Vec<String>,
    /// UTF-8 text or Markdown, one claim per line
    #[arg(long)]
    agent_report: Option<PathBuf>,
    /// Suppress a finding by rule ID. Redaction is always active.
    #[arg(long,value_parser=rules::parse_id)]
    ignore_rule: Vec<String>,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
    #[arg(long)]
    out: Option<PathBuf>,
    /// Base commit (defaults to HEAD, empty tree on an unborn branch)
    #[arg(long)]
    base: Option<String>,
    /// Compare committed snapshots instead of the working tree
    #[arg(long)]
    head: Option<String>,
    /// Execute an explicitly trusted shell command and record its exit status
    #[arg(long)]
    test: Option<String>,
    /// Execute an explicitly trusted lint command
    #[arg(long)]
    lint: Option<String>,
}

fn run(cli: Cli) -> Result<u8> {
    let cwd = std::env::current_dir()?;
    if let Action::Hook { action } = cli.action {
        match action {
            Hook::Install { force } => hook::install(&cwd, force)?,
            Hook::Uninstall => hook::uninstall(&cwd)?,
        }
        return Ok(0);
    }
    let path = cli.db.map(Ok).unwrap_or_else(|| {
        std::env::home_dir()
            .context("home not found, specify --db")
            .map(|p| p.join(".tracediff/receipts.db"))
    })?;
    if let Action::Eval { fixtures, out } = cli.action {
        return evaluation::run(&fixtures, &out, &path);
    }
    let db = store::Store::open(&path)?;
    match cli.action {
        Action::Verify(opts) => {
            let report = opts
                .agent_report
                .as_ref()
                .map(fs::read_to_string)
                .transpose()
                .context("cannot read agent report")?;
            let receipt = engine::verify(&cwd, &opts, report.as_deref(), &db)?;
            let output = store::format(&receipt, opts.format)?;
            if let Some(out) = opts.out {
                if db.owns(&out) {
                    bail!("output would replace receipt database")
                }
                fs::write(out, output)?;
            } else if matches!(opts.format, Format::Gha)
                && let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY")
            {
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(summary)?
                    .write_all(output.as_bytes())?;
            } else {
                io::stdout().write_all(output.as_bytes())?
            }
            Ok(receipt.code())
        }
        Action::History { limit } => print_json(&db.history(limit)?),
        Action::Compare { run_a, run_b } => print_json(&db.compare(&run_a, &run_b)?),
        Action::Mcp => mcp::serve(&cwd, &db),
        _ => bail!("invalid command"),
    }
}

fn print_json(value: &impl serde::Serialize) -> Result<u8> {
    writeln!(io::stdout(), "{}", serde_json::to_string_pretty(value)?)?;
    Ok(0)
}

fn main() -> ExitCode {
    let args = match Cli::try_parse() {
        Ok(args) => args,
        Err(e) if e.use_stderr() => {
            eprintln!("{}", redact::Redactions::default().clean(&e.to_string()));
            return ExitCode::from(2);
        }
        Err(e) => {
            let _ = e.print();
            return ExitCode::SUCCESS;
        }
    };
    match run(args) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!(
                "tracediff: {}",
                redact::Redactions::default().clean(&format!("{e:#}"))
            );
            ExitCode::from(2)
        }
    }
}

fn normalized(p: &Path) -> PathBuf {
    p.canonicalize()
        .unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()))
}
