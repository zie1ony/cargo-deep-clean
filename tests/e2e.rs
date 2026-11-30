//! End-to-end tests: the real binary, the real `cargo clean`, and mock crates
//! laid out in a temporary directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_cargo-target-cleaner");
const KIB: usize = 1024;
/// Cargo only cleans an explicitly named target directory that carries this.
const CACHE_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

/// A throwaway directory tree to scan.
struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("create temp dir"),
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root().join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    /// A minimal crate that cargo accepts, without any build output.
    fn krate(&self, rel: &str) {
        let name = match rel.rsplit('/').next().unwrap() {
            "." => "root-crate",
            name => name,
        };
        // The empty `[workspace]` keeps cargo from adopting a parent crate.
        self.write(
            &format!("{rel}/Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"),
        );
        self.write(
            &format!("{rel}/src/lib.rs"),
            "pub fn answer() -> u32 { 42 }\n",
        );
    }

    /// What cargo leaves behind after a build, `bytes` large in total.
    fn target(&self, rel: &str, bytes: usize) {
        let payload = bytes
            .checked_sub(CACHE_TAG.len())
            .expect("target too small for its cache tag");
        self.write(&format!("{rel}/CACHEDIR.TAG"), CACHE_TAG);
        self.write(&format!("{rel}/.rustc_info.json"), "");
        self.write(&format!("{rel}/debug/.cargo-lock"), "");
        self.write(
            &format!("{rel}/debug/incremental/unit/dep-graph.bin"),
            vec![0u8; payload / 2],
        );
        self.write(
            &format!("{rel}/debug/deps/libmock.rlib"),
            vec![0u8; payload - payload / 2],
        );
    }

    /// A crate that has been built.
    fn built_crate(&self, rel: &str, bytes: usize) {
        self.krate(rel);
        self.target(&format!("{rel}/target"), bytes);
    }

    fn run(&self, args: &[&str]) -> Run {
        let output = Command::new(BIN)
            .arg(self.root())
            .args(args)
            .env("NO_COLOR", "1")
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .expect("run cargo-target-cleaner");
        Run::from(output)
    }

    fn has_target(&self, rel: &str) -> bool {
        self.path(rel).join("target").exists()
    }
}

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        Self {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code(),
        }
    }
}

impl Run {
    #[track_caller]
    fn assert_success(&self) -> &Self {
        assert_eq!(
            self.code,
            Some(0),
            "stdout:\n{}\nstderr:\n{}",
            self.stdout,
            self.stderr
        );
        self
    }

    /// The table rows: `(project, size)` in the order they were printed.
    fn listed(&self) -> Vec<(String, String)> {
        self.stdout
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>())
            .filter(|cols| cols.len() >= 4 && cols[0].parse::<usize>().is_ok())
            .map(|cols| (cols[3].to_string(), format!("{} {}", cols[1], cols[2])))
            .collect()
    }

    fn listed_projects(&self) -> Vec<String> {
        self.listed()
            .into_iter()
            .map(|(project, _)| project)
            .collect()
    }
}

#[test]
fn dry_run_lists_targets_largest_first_and_touches_nothing() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("small", 10 * KIB);
    sandbox.built_crate("big", 2048 * KIB);
    sandbox.built_crate("nested/deeper/medium", 300 * KIB);
    sandbox.krate("never-built");

    let run = sandbox.run(&["--dry-run"]);
    run.assert_success();

    assert_eq!(
        run.listed(),
        [
            ("big".to_string(), "2.0 MiB".to_string()),
            ("nested/deeper/medium".to_string(), "300.0 KiB".to_string()),
            ("small".to_string(), "10.0 KiB".to_string()),
        ],
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("in 3 targets"), "{}", run.stdout);
    assert!(
        run.stdout.contains("Dry run. Nothing was cleaned."),
        "{}",
        run.stdout
    );
    for project in ["small", "big", "nested/deeper/medium"] {
        assert!(
            sandbox.has_target(project),
            "{project} must survive a dry run"
        );
    }
}

#[test]
fn yes_cleans_every_cargo_target_and_nothing_else() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 64 * KIB);
    sandbox.built_crate("group/beta", 32 * KIB);
    sandbox.built_crate("group/beta/tools/gamma", 16 * KIB); // crate inside a crate

    // Things that look similar but must be left alone:
    sandbox.krate("never-built");
    sandbox.target("orphan/target", 8 * KIB); // no Cargo.toml next to it
    sandbox.krate("not-cargo-output");
    sandbox.write("not-cargo-output/target/site/index.html", "<html>"); // target, but not cargo's
    sandbox.built_crate(".hidden/delta", 8 * KIB);
    sandbox.built_crate("web/node_modules/epsilon", 8 * KIB);

    let run = sandbox.run(&["--yes"]);
    run.assert_success();

    assert_eq!(
        run.listed_projects(),
        ["alpha", "group/beta", "group/beta/tools/gamma"],
        "{}",
        run.stdout
    );
    assert_eq!(run.stdout.matches("[ OK ]").count(), 3, "{}", run.stdout);
    assert!(
        run.stdout
            .contains("There is no spoon. 112.0 KiB freed from 3 targets."),
        "{}",
        run.stdout
    );

    for cleaned in ["alpha", "group/beta", "group/beta/tools/gamma"] {
        assert!(
            !sandbox.has_target(cleaned),
            "{cleaned}/target should be gone"
        );
        assert!(
            sandbox.path(cleaned).join("Cargo.toml").is_file(),
            "{cleaned}/Cargo.toml must stay"
        );
        assert!(
            sandbox.path(cleaned).join("src/lib.rs").is_file(),
            "{cleaned}/src must stay"
        );
    }
    assert!(
        sandbox
            .path("orphan/target/debug/deps/libmock.rlib")
            .is_file()
    );
    assert!(
        sandbox
            .path("not-cargo-output/target/site/index.html")
            .is_file()
    );
    assert!(sandbox.has_target(".hidden/delta"));
    assert!(sandbox.has_target("web/node_modules/epsilon"));
}

#[test]
fn second_run_finds_nothing_left_to_clean() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    sandbox.run(&["-y"]).assert_success();
    let again = sandbox.run(&["-y"]);
    again.assert_success();
    assert!(
        again
            .stdout
            .contains("The Matrix is clean. No cargo targets found."),
        "{}",
        again.stdout
    );
}

#[test]
fn piped_run_without_yes_only_lists() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    let run = sandbox.run(&[]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["alpha"]);
    assert!(run.stdout.contains("pass --yes"), "{}", run.stdout);
    assert!(
        run.stdout.contains("Nothing was cleaned."),
        "{}",
        run.stdout
    );
    assert!(sandbox.has_target("alpha"));
}

#[test]
fn plain_output_carries_no_escape_codes() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    let output = Command::new(BIN)
        .arg(sandbox.root())
        .arg("-y")
        .env_remove("NO_COLOR")
        .output()
        .unwrap();
    let run = Run::from(output);
    run.assert_success();
    assert!(!run.stdout.contains('\x1b'), "{:?}", run.stdout);
    assert!(!run.stderr.contains('\x1b'), "{:?}", run.stderr);
}

#[test]
fn build_output_inside_a_target_is_not_scanned() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("outer", 4 * KIB);
    // `cargo package` unpacks a full crate, target and all, into target/package.
    sandbox.built_crate("outer/target/package/outer-0.1.0", 4 * KIB);

    let run = sandbox.run(&["--dry-run"]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["outer"], "{}", run.stdout);
}

#[test]
fn workspace_is_cleaned_once_at_its_root() {
    let sandbox = Sandbox::new();
    sandbox.write(
        "ws/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"one\", \"two\"]\n",
    );
    for member in ["one", "two"] {
        sandbox.write(
            &format!("ws/{member}/Cargo.toml"),
            format!("[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        );
        sandbox.write(&format!("ws/{member}/src/lib.rs"), "");
    }
    sandbox.target("ws/target", 20 * KIB);

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["ws"], "{}", run.stdout);
    assert!(!sandbox.has_target("ws"));
    assert!(sandbox.path("ws/one/src/lib.rs").is_file());
}

#[test]
fn stray_target_in_a_workspace_member_is_cleaned_in_place() {
    // A member that still carries a target of its own (say, from before it
    // joined the workspace). Cleaning it must not wipe the workspace target.
    let sandbox = Sandbox::new();
    sandbox.write(
        "ws/Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"one\"]\n",
    );
    sandbox.write(
        "ws/one/Cargo.toml",
        "[package]\nname = \"one\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    sandbox.write("ws/one/src/lib.rs", "");
    sandbox.target("ws/one/target", 20 * KIB);

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["ws/one"], "{}", run.stdout);
    assert!(!sandbox.has_target("ws/one"));
    assert!(
        run.stdout.contains("20.0 KiB freed from 1 target."),
        "{}",
        run.stdout
    );
}

#[test]
fn old_target_without_cache_tag_is_still_cleaned() {
    let sandbox = Sandbox::new();
    sandbox.krate("ancient");
    sandbox.write("ancient/target/debug/deps/libold.rlib", vec![0u8; 4 * KIB]);

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["ancient"], "{}", run.stdout);
    assert!(!sandbox.has_target("ancient"));
}

#[test]
fn ignores_inherited_cargo_target_dir() {
    // With CARGO_TARGET_DIR exported, a plain `cargo clean` would wipe that
    // directory instead of the one we listed.
    let sandbox = Sandbox::new();
    sandbox.built_crate("scan/alpha", 4 * KIB);
    sandbox.target("elsewhere/shared-target", 4 * KIB);

    let output = Command::new(BIN)
        .arg(sandbox.path("scan"))
        .arg("--yes")
        .env("CARGO_TARGET_DIR", sandbox.path("elsewhere/shared-target"))
        .output()
        .unwrap();
    Run::from(output).assert_success();

    assert!(!sandbox.has_target("scan/alpha"));
    assert!(
        sandbox
            .path("elsewhere/shared-target/debug/deps/libmock.rlib")
            .is_file()
    );
}

#[test]
fn failed_clean_is_reported_and_the_rest_still_runs() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("good", 8 * KIB);
    sandbox.write("broken/Cargo.toml", "this is { not a manifest");
    sandbox.target("broken/target", 4 * KIB);

    let run = sandbox.run(&["--yes"]);
    assert_eq!(
        run.code,
        Some(1),
        "stdout:\n{}\nstderr:\n{}",
        run.stdout,
        run.stderr
    );
    assert!(run.stdout.contains("[ OK ]  good"), "{}", run.stdout);
    assert!(run.stdout.contains("[FAIL]  broken"), "{}", run.stdout);
    assert!(
        run.stdout.contains("8.0 KiB freed from 1 target."),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("1 target could not be cleaned."),
        "{}",
        run.stdout
    );
    assert!(!sandbox.has_target("good"));
    assert!(sandbox.has_target("broken"));
}

#[test]
fn empty_tree_is_reported_as_clean() {
    let sandbox = Sandbox::new();
    sandbox.krate("never-built");

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert!(
        run.stdout
            .contains("The Matrix is clean. No cargo targets found."),
        "{}",
        run.stdout
    );
}

#[test]
fn scan_root_itself_can_be_a_project() {
    let sandbox = Sandbox::new();
    sandbox.built_crate(".", 4 * KIB);

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert_eq!(run.listed_projects(), ["."], "{}", run.stdout);
    assert!(!sandbox.path("target").exists());
}

#[test]
fn defaults_to_the_current_directory() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    let output = Command::new(BIN)
        .arg("--yes")
        .current_dir(sandbox.root())
        .output()
        .unwrap();
    Run::from(output).assert_success();
    assert!(!sandbox.has_target("alpha"));
}

#[test]
fn works_when_invoked_as_a_cargo_subcommand() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    // `cargo target-cleaner <args>` runs `cargo-target-cleaner target-cleaner <args>`.
    let output = Command::new(BIN)
        .arg("target-cleaner")
        .arg(sandbox.root())
        .arg("--yes")
        .output()
        .unwrap();
    Run::from(output).assert_success();
    assert!(!sandbox.has_target("alpha"));
}

#[test]
fn missing_path_and_conflicting_flags_are_usage_errors() {
    let sandbox = Sandbox::new();
    sandbox.built_crate("alpha", 4 * KIB);

    let output = Command::new(BIN)
        .arg(sandbox.path("no-such-dir"))
        .arg("--yes")
        .output()
        .unwrap();
    let missing = Run::from(output);
    assert_eq!(missing.code, Some(2));
    assert!(missing.stderr.contains("cannot scan"), "{}", missing.stderr);

    let output = Command::new(BIN)
        .arg(sandbox.path("alpha/Cargo.toml"))
        .arg("--yes")
        .output()
        .unwrap();
    let file = Run::from(output);
    assert_eq!(file.code, Some(2));
    assert!(
        file.stderr.contains("is not a directory"),
        "{}",
        file.stderr
    );

    let conflict = sandbox.run(&["--yes", "--dry-run"]);
    assert_eq!(conflict.code, Some(2));
    assert!(sandbox.has_target("alpha"));
}

#[cfg(unix)]
#[test]
fn hard_links_are_counted_once_and_symlinks_are_not_followed() {
    let sandbox = Sandbox::new();
    sandbox.krate("linked");
    sandbox.write("linked/target/CACHEDIR.TAG", CACHE_TAG);
    sandbox.write(
        "linked/target/debug/deps/libbig.rlib",
        vec![0u8; 100 * KIB - CACHE_TAG.len()],
    );
    // Cargo "uplifts" artifacts as hard links: same bytes, two names.
    fs::hard_link(
        sandbox.path("linked/target/debug/deps/libbig.rlib"),
        sandbox.path("linked/target/debug/libbig.rlib"),
    )
    .unwrap();

    // A symlinked project must not be reported (or cleaned) a second time,
    // and a symlink inside a target must not inflate its size.
    sandbox.write("outside/huge.bin", vec![0u8; 500 * KIB]);
    std::os::unix::fs::symlink(
        sandbox.path("outside"),
        sandbox.path("linked/target/debug/escape"),
    )
    .unwrap();
    std::os::unix::fs::symlink(sandbox.path("linked"), sandbox.path("alias")).unwrap();

    let run = sandbox.run(&["--yes"]);
    run.assert_success();
    assert_eq!(
        run.listed(),
        [("linked".to_string(), "100.0 KiB".to_string())],
        "{}",
        run.stdout
    );
    assert!(!sandbox.has_target("linked"));
    assert!(
        sandbox.path("outside/huge.bin").is_file(),
        "symlink targets must survive"
    );
}

/// Drives the full-screen picker through a pseudo-terminal.
#[cfg(unix)]
mod interactive {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(20);

    struct Session {
        child: Box<dyn Child + Send + Sync>,
        writer: Box<dyn Write + Send>,
        terminal: Arc<Mutex<Terminal>>,
        // Keeps the pty open for as long as the session lives.
        _master: Box<dyn portable_pty::MasterPty + Send>,
    }

    /// What a real terminal would be showing, plus the raw bytes it received.
    struct Terminal {
        emulator: vt100::Parser,
        raw: String,
    }

    impl Session {
        fn start(sandbox: &Sandbox, args: &[&str]) -> Self {
            let (rows, cols) = (30, 100);
            let pty = native_pty_system()
                .openpty(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .expect("open pty");
            let mut command = CommandBuilder::new(BIN);
            command.arg(sandbox.root());
            command.args(args);
            command.env("TERM", "xterm-256color");
            command.env_remove("NO_COLOR");
            command.env_remove("CARGO_TARGET_DIR");
            let child = pty.slave.spawn_command(command).expect("spawn in pty");
            drop(pty.slave);

            let terminal = Arc::new(Mutex::new(Terminal {
                emulator: vt100::Parser::new(rows.try_into().unwrap(), cols.try_into().unwrap(), 0),
                raw: String::new(),
            }));
            let mut reader = pty.master.try_clone_reader().expect("pty reader");
            let sink = Arc::clone(&terminal);
            thread::spawn(move || {
                let mut buffer = [0u8; 8192];
                while let Ok(read) = reader.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    let mut terminal = sink.lock().unwrap();
                    terminal.emulator.process(&buffer[..read]);
                    terminal
                        .raw
                        .push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            });

            let writer = pty.master.take_writer().expect("pty writer");
            Self {
                child,
                writer,
                terminal,
                _master: pty.master,
            }
        }

        /// The text currently visible on the emulated terminal.
        fn screen(&self) -> String {
            self.terminal.lock().unwrap().emulator.screen().contents()
        }

        /// Blocks until `needle` is visible on screen.
        #[track_caller]
        fn wait_for(&self, needle: &str) {
            let deadline = Instant::now() + TIMEOUT;
            while !self.screen().contains(needle) {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {needle:?} on:\n{}",
                    self.screen()
                );
                thread::sleep(Duration::from_millis(20));
            }
        }

        fn send(&mut self, keys: &str) {
            self.writer.write_all(keys.as_bytes()).unwrap();
            self.writer.flush().unwrap();
        }

        /// Waits for the process to exit.
        #[track_caller]
        fn finish(mut self) -> Finished {
            let deadline = Instant::now() + TIMEOUT;
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    // Let the reader thread drain what is left in the pty.
                    thread::sleep(Duration::from_millis(150));
                    let terminal = self.terminal.lock().unwrap();
                    return Finished {
                        code: status.exit_code(),
                        screen: terminal.emulator.screen().contents(),
                        raw: terminal.raw.clone(),
                    };
                }
                if Instant::now() > deadline {
                    let _ = self.child.kill();
                    panic!("process did not exit; terminal shows:\n{}", self.screen());
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }

    struct Finished {
        code: u32,
        /// What is left on the (normal) screen after the program exited.
        screen: String,
        /// Every byte the program wrote, escape sequences included.
        raw: String,
    }

    const DOWN: &str = "\x1b[B";
    const ENTER: &str = "\r";
    const ENTER_ALT_SCREEN: &str = "\x1b[?1049h";
    const LEAVE_ALT_SCREEN: &str = "\x1b[?1049l";
    const SHOW_CURSOR: &str = "\x1b[?25h";

    fn three_crates() -> Sandbox {
        let sandbox = Sandbox::new();
        sandbox.built_crate("big", 300 * KIB);
        sandbox.built_crate("medium", 200 * KIB);
        sandbox.built_crate("small", 100 * KIB);
        sandbox
    }

    #[test]
    fn picker_lists_targets_before_anything_is_cleaned() {
        let sandbox = three_crates();
        let mut session = Session::start(&sandbox, &[]);

        session.wait_for("selected 3/3");
        let screen = session.screen();
        assert!(screen.contains("CARGO TARGET CLEANER"), "{screen}");
        assert!(screen.contains("3 targets · 600.0 KiB"), "{screen}");
        let row = |name: &str| {
            screen
                .lines()
                .position(|line| line.contains("[x]") && line.contains(name))
        };
        let (big, medium, small) = (row("big"), row("medium"), row("small"));
        assert!(
            big.is_some() && big < medium && medium < small,
            "largest first:\n{screen}"
        );
        assert!(
            screen.contains("▸ [x]  300.0 KiB"),
            "cursor starts on the largest:\n{screen}"
        );
        assert!(screen.contains("600.0 KiB to free"), "{screen}");
        for project in ["big", "medium", "small"] {
            assert!(
                sandbox.has_target(project),
                "nothing may be cleaned while the picker is open"
            );
        }

        session.send("q");
        session.finish();
    }

    #[test]
    fn picker_cleans_only_what_stays_selected() {
        let sandbox = three_crates();
        let mut session = Session::start(&sandbox, &[]);

        session.wait_for("selected 3/3");
        session.send(DOWN);
        session.send(" "); // deselect `medium`, the second largest
        session.wait_for("selected 2/3");
        session.wait_for("400.0 KiB to free");
        assert!(
            session.screen().contains("▸ [ ]  200.0 KiB"),
            "{}",
            session.screen()
        );
        session.send(ENTER);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(!sandbox.has_target("big"));
        assert!(
            sandbox.has_target("medium"),
            "deselected target must be kept"
        );
        assert!(!sandbox.has_target("small"));

        assert!(done.raw.contains(ENTER_ALT_SCREEN) && done.raw.contains(LEAVE_ALT_SCREEN));
        assert!(
            done.screen
                .contains("There is no spoon. 400.0 KiB freed from 2 targets."),
            "{}",
            done.screen
        );
        assert_eq!(done.screen.matches("[ OK ]").count(), 2, "{}", done.screen);
        assert!(!done.screen.contains("medium"), "{}", done.screen);
    }

    #[test]
    fn picker_can_start_from_nothing_and_pick_one() {
        let sandbox = three_crates();
        let mut session = Session::start(&sandbox, &["--no-rain"]);

        session.wait_for("selected 3/3");
        session.send("n");
        session.wait_for("nothing will be cleaned");
        session.send("jj "); // vim keys down to `small`, select it
        session.wait_for("selected 1/3");
        session.wait_for("100.0 KiB to free");
        session.send(ENTER);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(sandbox.has_target("big"));
        assert!(sandbox.has_target("medium"));
        assert!(!sandbox.has_target("small"));
    }

    #[test]
    fn invert_flips_the_selection() {
        let sandbox = three_crates();
        let mut session = Session::start(&sandbox, &[]);

        session.wait_for("selected 3/3");
        session.send(" "); // deselect `big`…
        session.wait_for("selected 2/3");
        session.send("i"); // …then invert: only `big` is selected
        session.wait_for("selected 1/3");
        session.send(ENTER);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(!sandbox.has_target("big"));
        assert!(sandbox.has_target("medium"));
        assert!(sandbox.has_target("small"));
    }

    #[test]
    fn quitting_the_picker_cleans_nothing() {
        for quit_key in ["q", "\x1b", "\x03"] {
            let sandbox = three_crates();
            let mut session = Session::start(&sandbox, &[]);

            session.wait_for("selected 3/3");
            session.send(quit_key);

            let done = session.finish();
            assert_eq!(done.code, 0, "{}", done.screen);
            assert!(
                done.screen.contains("You took the blue pill."),
                "{quit_key:?}: {}",
                done.screen
            );
            assert!(
                done.raw.contains(LEAVE_ALT_SCREEN),
                "terminal must be restored"
            );
            assert!(done.raw.contains(SHOW_CURSOR), "cursor must be restored");
            for project in ["big", "medium", "small"] {
                assert!(
                    sandbox.has_target(project),
                    "{quit_key:?} must not clean {project}"
                );
            }
        }
    }

    #[test]
    fn confirming_an_empty_selection_cleans_nothing() {
        let sandbox = three_crates();
        let mut session = Session::start(&sandbox, &[]);

        session.wait_for("selected 3/3");
        session.send("n");
        session.wait_for("nothing will be cleaned");
        session.send(ENTER);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(done.screen.contains("Nothing selected."), "{}", done.screen);
        for project in ["big", "medium", "small"] {
            assert!(sandbox.has_target(project));
        }
    }

    #[test]
    fn long_list_scrolls_to_reach_the_last_target() {
        let sandbox = Sandbox::new();
        for index in 0..40 {
            sandbox.built_crate(&format!("crate-{index:02}"), (100 - index) * KIB);
        }
        let mut session = Session::start(&sandbox, &[]);

        session.wait_for("selected 40/40");
        session.wait_for("1–20 of 40");
        assert!(
            !session.screen().contains("crate-39"),
            "{}",
            session.screen()
        );
        session.send("n");
        session.wait_for("nothing will be cleaned");
        session.send("G "); // jump to the smallest target and select it
        session.wait_for("21–40 of 40");
        session.wait_for("selected 1/40");
        assert!(
            session.screen().contains("crate-39"),
            "{}",
            session.screen()
        );
        session.send(ENTER);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(!sandbox.has_target("crate-39"));
        assert!((0..39).all(|index| sandbox.has_target(&format!("crate-{index:02}"))));
    }

    #[test]
    fn empty_tree_skips_the_picker() {
        let sandbox = Sandbox::new();
        sandbox.krate("never-built");
        let session = Session::start(&sandbox, &[]);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(
            done.screen.contains("The Matrix is clean."),
            "{}",
            done.screen
        );
        assert!(done.raw.contains(LEAVE_ALT_SCREEN) && done.raw.contains(SHOW_CURSOR));
    }

    #[test]
    fn yes_in_a_terminal_cleans_without_the_picker() {
        let sandbox = three_crates();
        let session = Session::start(&sandbox, &["--yes"]);

        let done = session.finish();
        assert_eq!(done.code, 0, "{}", done.screen);
        assert!(
            !done.raw.contains(ENTER_ALT_SCREEN),
            "--yes must not open the picker"
        );
        assert!(
            done.screen.contains("600.0 KiB freed from 3 targets."),
            "{}",
            done.screen
        );
        for project in ["big", "medium", "small"] {
            assert!(!sandbox.has_target(project));
        }
    }
}
