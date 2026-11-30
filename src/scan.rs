//! Finds cargo projects that carry a `target` directory and weighs them.

#[cfg(target_os = "macos")]
mod macos;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::SystemTime;

/// A cargo project whose `target` directory can be cleaned.
#[derive(Debug, Clone)]
pub struct Project {
    /// Directory holding `Cargo.toml`.
    pub dir: PathBuf,
    /// `<dir>/target`.
    pub target: PathBuf,
    /// Bytes used by the target directory (hard links counted once).
    pub size: u64,
    /// Newest modification time found inside the target directory.
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy)]
pub enum Progress {
    /// Number of projects located so far.
    Located(usize),
    /// Target directories weighed so far.
    Measured { done: usize, total: usize },
}

/// Directories that are never worth descending into.
const SKIPPED_DIRS: &[&str] = &["node_modules"];

/// Locates every cleanable project under `root` and measures its target
/// directory. The result is sorted largest first.
pub fn scan(root: &Path, progress: &(dyn Fn(Progress) + Sync)) -> Vec<Project> {
    let dirs = locate(root, |found| progress(Progress::Located(found)));
    let total = dirs.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let projects = Mutex::new(Vec::with_capacity(total));

    let workers = thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8)
        .min(total.max(1));
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(dir) = dirs.get(index) else { break };
                    let target = dir.join("target");
                    let measure = measure(&target);
                    projects.lock().unwrap().push(Project {
                        dir: dir.clone(),
                        target,
                        size: measure.size,
                        modified: measure.modified,
                    });
                    let done = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress(Progress::Measured { done, total });
                }
            });
        }
    });

    let mut projects = projects.into_inner().unwrap();
    projects.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.dir.cmp(&b.dir)));
    projects
}

/// Walks `root` and returns every directory that has both a `Cargo.toml` and a
/// cargo-generated `target` directory. Target directories, hidden directories
/// and symlinks are never descended into.
pub fn locate(root: &Path, mut on_found: impl FnMut(usize)) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        let mut target = None;
        let mut has_manifest = false;
        let mut is_cache = false;

        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            if file_type.is_dir() {
                if name == "target" {
                    target = Some(entry.path());
                } else if !is_skipped(&name.to_string_lossy()) {
                    subdirs.push(entry.path());
                }
            } else if name == "Cargo.toml" {
                has_manifest = true;
            } else if name == "CACHEDIR.TAG" {
                is_cache = true;
            }
        }

        // A tagged cache directory (e.g. a target dir living under another
        // name) holds nothing a human wrote; only an explicit root is scanned.
        if is_cache && dir != root {
            continue;
        }
        match target {
            Some(target) if has_manifest && is_cargo_target(&target) => {
                found.push(dir);
                on_found(found.len());
            }
            // Just a regular directory that happens to be called `target`.
            Some(target) => subdirs.push(target),
            None => {}
        }
        stack.extend(subdirs);
    }

    found.sort();
    found
}

fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIRS.contains(&name)
}

/// Cargo leaves recognisable traces in the directories it creates.
fn is_cargo_target(target: &Path) -> bool {
    target.join("CACHEDIR.TAG").is_file()
        || target.join(".rustc_info.json").is_file()
        || target.join("debug").is_dir()
        || target.join("release").is_dir()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Sums up the regular files under `dir` without following symlinks.
pub fn measure(dir: &Path) -> Measure {
    measure_with(dir, &mut Lister::new())
}

fn measure_with(dir: &Path, lister: &mut Lister) -> Measure {
    let mut result = Measure::default();
    let mut seen_links = HashSet::new();
    let mut entries = Vec::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(dir) = stack.pop() {
        lister.list(&dir, &mut entries);
        for entry in entries.drain(..) {
            match entry {
                Entry::Dir(name) => stack.push(dir.join(name)),
                Entry::File {
                    size,
                    modified,
                    link,
                } => {
                    // Cargo hard-links artifacts between `deps/` and the
                    // profile root; counting both would overstate what
                    // cleaning frees.
                    if link.is_some_and(|id| !seen_links.insert(id)) {
                        continue;
                    }
                    result.size += size;
                    result.modified = result.modified.max(modified);
                }
            }
        }
    }
    result
}

/// What sizing needs to know about a directory entry. Symlinks and other
/// special files hold no build output and are not represented at all.
#[derive(Debug)]
enum Entry {
    Dir(OsString),
    File {
        size: u64,
        modified: Option<SystemTime>,
        /// `(device, inode)` for files that have more than one name.
        link: Option<(u64, u64)>,
    },
}

/// Lists directories, preferring a platform fast path where there is one.
struct Lister {
    #[cfg(target_os = "macos")]
    buffer: Option<Vec<u8>>,
}

impl Lister {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            buffer: Some(vec![0; macos::BUFFER_SIZE]),
        }
    }

    /// Uses only what the standard library offers; the reference behaviour.
    #[cfg(test)]
    fn portable() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            buffer: None,
        }
    }

    /// Replaces the contents of `entries` with what `dir` holds. Unreadable
    /// directories simply come back empty.
    fn list(&mut self, dir: &Path, entries: &mut Vec<Entry>) {
        entries.clear();
        #[cfg(target_os = "macos")]
        if let Some(buffer) = &mut self.buffer {
            if macos::list(dir, buffer, entries).is_ok() {
                return;
            }
            entries.clear(); // e.g. a filesystem without bulk attribute support
        }
        list_portable(dir, entries);
    }
}

fn list_portable(dir: &Path, entries: &mut Vec<Entry>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            entries.push(Entry::Dir(entry.file_name()));
        } else if meta.is_file() {
            entries.push(Entry::File {
                size: meta.len(),
                modified: meta.modified().ok(),
                link: link_id(&meta),
            });
        }
    }
}

#[cfg(unix)]
fn link_id(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn link_id(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree with everything sizing has to get right.
    fn tricky_tree() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let path = |rel: &str| root.path().join(rel);
        fs::create_dir_all(path("debug/deps")).unwrap();
        fs::create_dir_all(path("debug/incremental/crate-1x2y/s-abc")).unwrap();
        fs::create_dir_all(path("empty")).unwrap();
        fs::create_dir_all(path("ünïcødé 日本語")).unwrap();
        fs::write(
            path("CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55",
        )
        .unwrap();
        fs::write(path("debug/deps/libbig.rlib"), vec![7u8; 100_000]).unwrap();
        fs::write(
            path("debug/incremental/crate-1x2y/s-abc/dep-graph.bin"),
            vec![1u8; 4321],
        )
        .unwrap();
        fs::write(path("ünïcødé 日本語/ファイル"), "wide").unwrap();
        fs::write(path("empty-file"), "").unwrap();
        // Enough entries in one directory to need several batches.
        for index in 0..3000 {
            fs::write(
                path(&format!(
                    "debug/deps/unit-{index:04}-with-a-rather-long-name.o"
                )),
                [0u8; 10],
            )
            .unwrap();
        }
        #[cfg(unix)]
        {
            fs::hard_link(path("debug/deps/libbig.rlib"), path("debug/libbig.rlib")).unwrap();
            fs::hard_link(
                path("debug/deps/libbig.rlib"),
                path("debug/libbig-again.rlib"),
            )
            .unwrap();
            std::os::unix::fs::symlink(path("debug/deps"), path("debug/deps-link")).unwrap();
            std::os::unix::fs::symlink("/nonexistent", path("dangling")).unwrap();
        }
        root
    }

    #[test]
    fn measure_counts_each_file_once() {
        let tree = tricky_tree();
        let measured = measure(tree.path());
        assert_eq!(measured.size, 43 + 100_000 + 4321 + 4 + 3000 * 10);
        assert!(measured.modified.is_some());
        assert_eq!(measure(&tree.path().join("empty")), Measure::default());
        assert_eq!(
            measure(&tree.path().join("no-such-dir")),
            Measure::default()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fast_path_is_actually_taken_on_macos() {
        let tree = tricky_tree();
        let mut entries = Vec::new();
        macos::list(
            &tree.path().join("debug/deps"),
            &mut vec![0; macos::BUFFER_SIZE],
            &mut entries,
        )
        .unwrap();
        assert_eq!(entries.len(), 3001);
        // A buffer that fits only a few records at a time must give the same answer.
        let mut trickle = Vec::new();
        macos::list(
            &tree.path().join("debug/deps"),
            &mut vec![0; 512],
            &mut trickle,
        )
        .unwrap();
        assert_eq!(trickle.len(), 3001);
        assert!(
            macos::list(
                &tree.path().join("no-such-dir"),
                &mut vec![0; 512],
                &mut entries
            )
            .is_err()
        );
    }

    #[test]
    fn fast_path_agrees_with_the_portable_listing() {
        let tree = tricky_tree();
        let portable = measure_with(tree.path(), &mut Lister::portable());
        assert_eq!(measure(tree.path()), portable);

        // And on a real cargo target directory, when the tests run from one.
        if let Some(target) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.to_path_buf()))
        {
            let fast = measure(&target);
            let portable = measure_with(&target, &mut Lister::portable());
            // The build may still be writing; sizes can only be compared when stable.
            if fast == measure(&target) {
                assert_eq!(fast.size, portable.size, "{}", target.display());
            }
        }
    }
}
