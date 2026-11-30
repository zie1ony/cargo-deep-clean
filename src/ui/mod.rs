//! Full-screen interface: digital rain, a scanning splash and the picker.

mod canvas;
mod picker;
mod rain;
mod view;

use std::io::{self, BufWriter, Stdout, Write};
use std::path::Path;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use self::canvas::Canvas;
use self::picker::{Picker, Verdict};
use self::rain::Rain;
use self::view::ScanState;
use crate::scan::{self, Progress, Project};

/// ANSI 256-colour indices shared by everything that draws.
pub mod palette {
    pub const WHITE: u8 = 231;
    pub const GLOW: u8 = 157;
    pub const FADED: u8 = 108;
    pub const BRIGHT: u8 = 46;
    pub const GREEN: u8 = 40;
    pub const MID: u8 = 34;
    pub const DIM: u8 = 28;
    pub const DARK: u8 = 22;
    pub const RED: u8 = 196;
    pub const BLUE: u8 = 39;
}

/// One animation frame.
const TICK: Duration = Duration::from_millis(50);

pub enum Outcome {
    /// The user confirmed; these are the projects to clean (possibly none).
    Picked(Vec<Project>),
    Aborted,
    /// Nothing to clean under the scan root.
    Empty,
}

enum Message {
    Progress(Progress),
    Done(Vec<Project>),
}

enum Stage {
    Scanning(ScanState),
    Picking(Picker),
}

/// Scans `root` behind an animated splash, then lets the user pick targets.
pub fn run(root: &Path, with_rain: bool) -> io::Result<Outcome> {
    let (sender, receiver) = mpsc::channel();
    let scan_root = root.to_path_buf();
    thread::spawn(move || {
        let progress = sender.clone();
        let projects = scan::scan(&scan_root, &move |update| {
            let _ = progress.send(Message::Progress(update));
        });
        let _ = sender.send(Message::Done(projects));
    });

    let mut screen = Screen::enter()?;
    let (width, height) = terminal::size()?;
    let mut canvas = Canvas::new(width as usize, height as usize);
    let mut rain = Rain::new(width as usize, height as usize);
    let mut stage = Stage::Scanning(ScanState::default());
    let started = Instant::now();
    let mut last_tick = Instant::now();

    loop {
        loop {
            match receiver.try_recv() {
                Ok(Message::Progress(update)) => {
                    if let Stage::Scanning(state) = &mut stage {
                        match update {
                            Progress::Located(count) => state.located = count,
                            Progress::Measured { done, total } => {
                                state.measured = Some((done, total))
                            }
                        }
                    }
                }
                Ok(Message::Done(projects)) if projects.is_empty() => return Ok(Outcome::Empty),
                Ok(Message::Done(projects)) => stage = Stage::Picking(Picker::new(projects)),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if matches!(stage, Stage::Scanning(_)) {
                        return Err(io::Error::other("the scan stopped unexpectedly"));
                    }
                    break;
                }
            }
        }

        canvas.clear();
        if with_rain {
            rain.draw(&mut canvas, matches!(stage, Stage::Picking(_)));
        }
        match &mut stage {
            Stage::Scanning(state) => view::draw_scan(&mut canvas, state, started.elapsed()),
            Stage::Picking(picker) => {
                view::draw_picker(&mut canvas, picker, root, SystemTime::now())
            }
        }
        canvas.flush(&mut screen.out)?;

        if event::poll(TICK.saturating_sub(last_tick.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => match &mut stage {
                    Stage::Picking(picker) => match picker.on_key(key) {
                        Verdict::Stay => {}
                        Verdict::Abort => return Ok(Outcome::Aborted),
                        Verdict::Confirm => {
                            let Stage::Picking(picker) = stage else {
                                unreachable!()
                            };
                            return Ok(Outcome::Picked(picker.into_picked()));
                        }
                    },
                    Stage::Scanning(_) => {
                        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => return Ok(Outcome::Aborted),
                            KeyCode::Char('c' | 'd') if ctrl => return Ok(Outcome::Aborted),
                            _ => {}
                        }
                    }
                },
                Event::Resize(width, height) => {
                    canvas.resize(width as usize, height as usize);
                    rain.resize(width as usize, height as usize);
                }
                _ => {}
            }
        }
        if last_tick.elapsed() >= TICK {
            rain.tick();
            last_tick = Instant::now();
        }
    }
}

/// Owns the terminal while the interface is up and always hands it back.
struct Screen {
    out: BufWriter<Stdout>,
}

impl Screen {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        // From here on `Drop` restores the terminal, even if setup fails.
        let mut screen = Self {
            out: BufWriter::with_capacity(1 << 16, io::stdout()),
        };
        // Alternate screen, hidden cursor, cleared.
        screen.out.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J")?;
        screen.out.flush()?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.out.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = self.out.flush();
        let _ = terminal::disable_raw_mode();
    }
}
