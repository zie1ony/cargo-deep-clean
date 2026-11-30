//! Runs `cargo clean` for a single project.

use std::env;
use std::fs;
use std::process::{Command, Stdio};

use crate::scan::{Project, measure};

pub enum Cleaned {
    /// Bytes that are gone from the target directory.
    Freed(u64),
    /// Why the target could not be cleaned.
    Failed(String),
}

pub fn cargo_clean(project: &Project) -> Cleaned {
    // Set by cargo when we run as `cargo target-cleaner`.
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command
        .arg("clean")
        .arg("--manifest-path")
        .arg(project.dir.join("Cargo.toml"));

    if has_cache_tag(project) {
        // Pin cargo to the directory that was shown to the user, whatever the
        // environment or a workspace further up would otherwise resolve to.
        command.arg("--target-dir").arg(&project.target);
    } else {
        // Cargo refuses an explicit target dir without a valid cache tag (very
        // old target dirs lack one), so let it use the default location instead.
        command
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_TARGET_DIR");
    }

    let output = match command.stdin(Stdio::null()).output() {
        Ok(output) => output,
        Err(err) => return Cleaned::Failed(format!("could not run cargo: {err}")),
    };
    if !output.status.success() {
        return Cleaned::Failed(first_error(&String::from_utf8_lossy(&output.stderr)));
    }

    let left = if project.target.exists() {
        measure(&project.target).size
    } else {
        0
    };
    if project.size > 0 && left >= project.size {
        return Cleaned::Failed(
            "cargo clean ran but left this target untouched (is target-dir redirected?)"
                .to_string(),
        );
    }
    Cleaned::Freed(project.size - left)
}

/// Whether the target carries the tag cargo writes into directories it owns.
fn has_cache_tag(project: &Project) -> bool {
    const SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
    fs::read(project.target.join("CACHEDIR.TAG")).is_ok_and(|tag| tag.starts_with(SIGNATURE))
}

/// Picks the line of cargo's stderr that says what went wrong.
fn first_error(stderr: &str) -> String {
    let lines = || {
        stderr
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    };
    lines()
        .find_map(|line| line.strip_prefix("error: "))
        .or_else(|| lines().next())
        .unwrap_or("cargo clean failed")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::first_error;

    #[test]
    fn error_line_is_extracted_from_cargo_output() {
        let stderr = "warning: something\nerror: key with no value\n --> Cargo.toml:1:6\n";
        assert_eq!(first_error(stderr), "key with no value");
        assert_eq!(first_error("\n  boom\n"), "boom");
        assert_eq!(first_error(""), "cargo clean failed");
    }
}
