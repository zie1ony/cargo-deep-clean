//! Finds bloated cargo `target` directories and runs `cargo clean` on the
//! ones you pick.

mod clean;
mod fmt;
mod report;
mod scan;
mod ui;

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use clap::builder::Styles;
use clap::builder::styling::AnsiColor;

use crate::fmt::human_size;
use crate::report::{Paint, plural};
use crate::scan::Project;

const HELP_STYLES: Styles = Styles::styled()
    .header(AnsiColor::BrightGreen.on_default().bold())
    .usage(AnsiColor::BrightGreen.on_default().bold())
    .literal(AnsiColor::Green.on_default().bold())
    .placeholder(AnsiColor::Green.on_default());

/// Find cargo target directories and `cargo clean` the ones you pick.
///
/// Scans PATH recursively for directories holding both a Cargo.toml and a
/// cargo-generated target directory, lists them by size and lets you choose
/// which ones to clean.
#[derive(Parser)]
#[command(version, styles = HELP_STYLES)]
struct Args {
    /// Directory to scan recursively
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Clean every target found, without asking
    #[arg(short, long, conflicts_with = "dry_run")]
    yes: bool,

    /// Only list what would be cleaned
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Keep the interface, skip the digital rain
    #[arg(long)]
    no_rain: bool,
}

fn main() -> ExitCode {
    // `cargo target-cleaner …` passes the subcommand name as the first argument.
    let mut argv: Vec<_> = std::env::args_os().collect();
    if argv.get(1).is_some_and(|arg| arg == "target-cleaner") {
        argv.remove(1);
    }
    let args = Args::parse_from(argv);
    let paint = Paint::detect();

    let root = match args.path.canonicalize() {
        Ok(root) if root.is_dir() => root,
        Ok(_) => {
            return usage_error(
                paint,
                &format!("{} is not a directory", args.path.display()),
            );
        }
        Err(err) => {
            return usage_error(
                paint,
                &format!("cannot scan {}: {err}", args.path.display()),
            );
        }
    };

    let has_terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let chosen = if has_terminal && !args.yes && !args.dry_run {
        pick_interactively(paint, &root, !args.no_rain)
    } else {
        pick_without_asking(paint, &root, &args)
    };

    match chosen {
        Ok(projects) if projects.is_empty() => ExitCode::SUCCESS,
        Ok(projects) => clean(paint, &root, &projects),
        Err(err) => {
            eprintln!("{} {err}", paint.red("error:"));
            ExitCode::FAILURE
        }
    }
}

/// Full-screen flow: scan, then let the user choose. Returns what to clean.
fn pick_interactively(
    paint: Paint,
    root: &std::path::Path,
    rain: bool,
) -> io::Result<Vec<Project>> {
    let outcome = ui::run(root, rain)?;
    report::banner(paint, root);
    match outcome {
        ui::Outcome::Empty => nothing_found(paint),
        ui::Outcome::Aborted => {
            println!(
                "  {} Nothing was cleaned.\n",
                paint.blue("You took the blue pill.")
            );
        }
        ui::Outcome::Picked(projects) if projects.is_empty() => {
            println!(
                "  {} Nothing was cleaned.\n",
                paint.green("Nothing selected.")
            );
        }
        ui::Outcome::Picked(projects) => {
            report::table(paint, root, &projects);
            return Ok(projects);
        }
    }
    Ok(Vec::new())
}

/// `--yes`, `--dry-run` and piped runs: list everything, clean only on `--yes`.
fn pick_without_asking(
    paint: Paint,
    root: &std::path::Path,
    args: &Args,
) -> io::Result<Vec<Project>> {
    let projects = scan::scan(root, &report::scan_progress());
    report::clear_scan_progress();
    report::banner(paint, root);
    if projects.is_empty() {
        nothing_found(paint);
        return Ok(projects);
    }
    report::table(paint, root, &projects);
    if args.yes {
        return Ok(projects);
    }
    let reason = if args.dry_run {
        "Dry run."
    } else {
        "Not an interactive terminal: pass --yes to clean everything listed."
    };
    println!("  {} Nothing was cleaned.\n", paint.green(reason));
    Ok(Vec::new())
}

fn clean(paint: Paint, root: &std::path::Path, projects: &[Project]) -> ExitCode {
    let tally = report::clean_all(paint, root, projects);
    if tally.cleaned > 0 {
        println!(
            "  {} {} freed from {} target{}.",
            paint.bright("There is no spoon."),
            paint.white(&human_size(tally.freed)),
            tally.cleaned,
            plural(tally.cleaned),
        );
    }
    if tally.failed > 0 {
        println!(
            "  {} {} target{} could not be cleaned.",
            paint.red("A glitch in the Matrix:"),
            tally.failed,
            plural(tally.failed),
        );
    }
    println!();
    if tally.failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn nothing_found(paint: Paint) {
    println!(
        "  {} No cargo targets found.\n",
        paint.bright("The Matrix is clean.")
    );
}

fn usage_error(paint: Paint, message: &str) -> ExitCode {
    eprintln!("{} {message}", paint.red("error:"));
    ExitCode::from(2)
}
