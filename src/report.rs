//! Plain (scrollback-friendly) output: the target table and cleaning log.

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

use unicode_width::UnicodeWidthStr;

use crate::clean::{Cleaned, cargo_clean};
use crate::fmt::{display_path, human_age, human_size, pad_left, pad_right};
use crate::scan::{Progress, Project};
use crate::ui::palette::*;

/// Colours text when stdout is a terminal that wants colour.
#[derive(Clone, Copy)]
pub struct Paint {
    enabled: bool,
}

impl Paint {
    pub fn detect() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Self {
            enabled: io::stdout().is_terminal() && !no_color,
        }
    }

    fn paint(&self, color: u8, bold: bool, text: &str) -> String {
        if !self.enabled {
            return text.to_string();
        }
        format!(
            "\x1b[{}38;5;{color}m{text}\x1b[0m",
            if bold { "1;" } else { "" }
        )
    }

    pub fn white(&self, text: &str) -> String {
        self.paint(WHITE, true, text)
    }

    pub fn bright(&self, text: &str) -> String {
        self.paint(BRIGHT, true, text)
    }

    pub fn green(&self, text: &str) -> String {
        self.paint(GREEN, false, text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint(DIM, false, text)
    }

    pub fn red(&self, text: &str) -> String {
        self.paint(RED, true, text)
    }

    pub fn blue(&self, text: &str) -> String {
        self.paint(BLUE, true, text)
    }
}

pub fn banner(paint: Paint, root: &Path) {
    println!();
    println!(
        "  {} {} {}  {}",
        paint.dim("▓▒░"),
        paint.bright("CARGO TARGET CLEANER"),
        paint.dim("░▒▓"),
        paint.green(&root.display().to_string()),
    );
    println!();
}

/// Prints the projects `cargo clean` would run in, largest first.
pub fn table(paint: Paint, root: &Path, projects: &[Project]) {
    let now = SystemTime::now();
    let index_width = projects.len().to_string().len().max(1);
    let paths: Vec<String> = projects
        .iter()
        .map(|project| display_path(root, &project.dir))
        .collect();
    let path_width = paths
        .iter()
        .map(|path| path.width())
        .max()
        .unwrap_or(0)
        .max("PROJECT".len());

    let header = format!(
        "  {}  {}  {}  {}",
        pad_left("#", index_width),
        pad_left("SIZE", 10),
        pad_right("PROJECT", path_width),
        "LAST BUILT"
    );
    println!("{}", paint.dim(&header));
    for (index, (project, path)) in projects.iter().zip(&paths).enumerate() {
        let age = project
            .modified
            .map(|modified| human_age(now.duration_since(modified).unwrap_or_default().as_secs()))
            .unwrap_or_else(|| "empty".to_string());
        println!(
            "  {}  {}  {}  {}",
            paint.dim(&pad_left(&(index + 1).to_string(), index_width)),
            paint.white(&pad_left(&human_size(project.size), 10)),
            paint.bright(&pad_right(path, path_width)),
            paint.green(&age),
        );
    }
    let total: u64 = projects.iter().map(|project| project.size).sum();
    println!("  {}", paint.dim(&"─".repeat(header.width() - 2)));
    println!(
        "  {}  {}  {}",
        " ".repeat(index_width),
        paint.white(&pad_left(&human_size(total), 10)),
        paint.green(&format!(
            "in {} target{}",
            projects.len(),
            plural(projects.len())
        )),
    );
    println!();
}

/// A one-line scan progress indicator on stderr, for runs without the
/// full-screen interface. Silent unless stderr is a terminal.
pub fn scan_progress() -> impl Fn(Progress) + Sync {
    let live = io::stderr().is_terminal();
    move |update| {
        if !live {
            return;
        }
        let text = match update {
            Progress::Located(count) => format!("tracing targets… {count} located"),
            Progress::Measured { done, total } => format!("weighing targets… {done}/{total}"),
        };
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "\r\x1b[2K  {text}");
        let _ = stderr.flush();
    }
}

pub fn clear_scan_progress() {
    if io::stderr().is_terminal() {
        let _ = write!(io::stderr(), "\r\x1b[2K");
    }
}

pub struct Tally {
    pub freed: u64,
    pub cleaned: usize,
    pub failed: usize,
}

/// Runs `cargo clean` in every project, logging one line per project.
pub fn clean_all(paint: Paint, root: &Path, projects: &[Project]) -> Tally {
    let animate = io::stdout().is_terminal();
    let path_width = projects
        .iter()
        .map(|p| display_path(root, &p.dir).width())
        .max()
        .unwrap_or(0);
    let mut tally = Tally {
        freed: 0,
        cleaned: 0,
        failed: 0,
    };

    for project in projects {
        let path = pad_right(&display_path(root, &project.dir), path_width);
        let outcome = if animate {
            clean_with_spinner(paint, project, &path)
        } else {
            cargo_clean(project)
        };
        match outcome {
            Cleaned::Freed(bytes) => {
                tally.freed += bytes;
                tally.cleaned += 1;
                println!(
                    "  {}  {}  {}",
                    paint.bright("[ OK ]"),
                    paint.green(&path),
                    paint.white(&format!("{} freed", human_size(bytes))),
                );
            }
            Cleaned::Failed(reason) => {
                tally.failed += 1;
                println!(
                    "  {}  {}  {}",
                    paint.red("[FAIL]"),
                    paint.green(&path),
                    paint.red(&reason)
                );
            }
        }
    }
    println!();
    tally
}

/// Cleans on a worker thread while a glyph flickers on the current line.
fn clean_with_spinner(paint: Paint, project: &Project, path: &str) -> Cleaned {
    const FRAMES: [&str; 8] = ["ｱ", "ｶ", "ｻ", "ﾀ", "ﾅ", "ﾊ", "ﾏ", "ﾗ"];
    let (sender, receiver) = mpsc::channel();

    thread::scope(|scope| {
        scope.spawn(move || {
            let _ = sender.send(cargo_clean(project));
        });
        let mut stdout = io::stdout();
        for frame in FRAMES.iter().cycle() {
            let _ = write!(
                stdout,
                "\r\x1b[2K  {}  {}  {}",
                paint.bright(&format!("[ {frame}  ]")),
                paint.green(path),
                paint.dim(&format!("cargo clean… {}", human_size(project.size))),
            );
            let _ = stdout.flush();
            match receiver.recv_timeout(Duration::from_millis(80)) {
                Err(RecvTimeoutError::Timeout) => {}
                Ok(outcome) => {
                    let _ = write!(stdout, "\r\x1b[2K");
                    return outcome;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = write!(stdout, "\r\x1b[2K");
        Cleaned::Failed("the cleaning thread died".to_string())
    })
}

pub fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
