//! Command-line interface.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};

use crate::config;
use crate::output;
use crate::probe::SystemProbe;
use crate::scan::{self, FatalError, ScanOptions};

#[derive(Parser, Debug)]
#[command(
    name = "forvi",
    version,
    about = "Verify isolation between Git worktrees: ports, databases and Docker Compose stacks"
)]
pub struct Cli {
    /// Configuration file (default: .forvi.toml in the primary worktree)
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// Directory inside the repository to check (default: current directory)
    #[arg(long, global = true, value_name = "PATH")]
    pub repo: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Write a documented starter configuration in the primary worktree
    Init,
    /// Run one diagnostic and print the report
    Doctor {
        /// Emit the versioned JSON report
        #[arg(long)]
        json: bool,
        /// Treat warnings as failures
        #[arg(long)]
        strict: bool,
    },
    /// Open the interactive dashboard
    Tui,
}

/// Run the CLI and return the process exit code.
pub fn run() -> i32 {
    let cli = Cli::parse();
    let opts = ScanOptions {
        repo: cli.repo.clone(),
        config: cli.config.clone(),
        ..ScanOptions::default()
    };
    match cli.command {
        Some(Command::Init) => init(&cli),
        Some(Command::Doctor { json, strict }) => doctor(ScanOptions { strict, ..opts }, json),
        Some(Command::Tui) => {
            if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
                eprintln!(
                    "forvi: `forvi tui` needs an interactive terminal; use `forvi doctor` instead"
                );
                return 2;
            }
            crate::tui::run(opts)
        }
        None => {
            if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                crate::tui::run(opts)
            } else {
                doctor(opts, false)
            }
        }
    }
}

fn doctor(opts: ScanOptions, json: bool) -> i32 {
    let result = scan::scan(&opts, Arc::new(SystemProbe));
    let mut stdout = std::io::stdout().lock();
    match result {
        Ok(report) => {
            let text = if json {
                output::json::report(&report)
            } else {
                let color =
                    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
                output::text::report(&report, color)
            };
            let _ = writeln!(stdout, "{}", text.trim_end());
            report.exit_code()
        }
        Err(e) => {
            if json {
                let _ = writeln!(stdout, "{}", output::json::error(&e));
            }
            eprintln!("{}", output::text::error(&e));
            2
        }
    }
}

fn init(cli: &Cli) -> i32 {
    let target = match &cli.config {
        Some(path) => path.clone(),
        None => {
            let start = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
            match scan::primary_worktree(&start) {
                Ok(Some(primary)) => {
                    let here = std::fs::canonicalize(&start).unwrap_or(start);
                    if here != primary {
                        eprintln!(
                            "forvi: run `forvi init` in the primary worktree: {}",
                            output::sanitize::line(&primary.to_string_lossy(), 400)
                        );
                        return 2;
                    }
                    primary.join(config::FILE_NAME)
                }
                Ok(None) => {
                    eprintln!("{}", output::text::error(&FatalError::BareNeedsConfig));
                    return 2;
                }
                Err(e) => {
                    eprintln!("{}", output::text::error(&e));
                    return 2;
                }
            }
        }
    };
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target);
    match file.and_then(|mut f| f.write_all(config::INIT_TEMPLATE.as_bytes())) {
        Ok(()) => {
            println!(
                "Wrote {}. Uncomment the resources your worktrees use, then run `forvi doctor`.",
                output::sanitize::line(&target.to_string_lossy(), 400)
            );
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            eprintln!(
                "forvi: {} already exists; refusing to overwrite it",
                output::sanitize::line(&target.to_string_lossy(), 400)
            );
            2
        }
        Err(e) => {
            eprintln!(
                "forvi: cannot write {}: {e}",
                output::sanitize::line(&target.to_string_lossy(), 400)
            );
            2
        }
    }
}
