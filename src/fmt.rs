//! Small text helpers: sizes, ages and width-aware truncation.

use std::path::Path;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Binary units, formatted the way `cargo clean` reports them.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // 1023.96 would print as "1024.0", so compare against the rounded value.
    while (value * 10.0).round() / 10.0 >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn human_age(secs: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match secs {
        s if s < MINUTE => "just now".to_string(),
        s if s < HOUR => format!("{}m ago", s / MINUTE),
        s if s < DAY => format!("{}h ago", s / HOUR),
        s if s < 60 * DAY => format!("{}d ago", s / DAY),
        s if s < 730 * DAY => format!("{}mo ago", s / (30 * DAY)),
        s => format!("{}y ago", s / (365 * DAY)),
    }
}

/// How a project is shown to the user: relative to the scan root.
pub fn display_path(root: &Path, dir: &Path) -> String {
    match dir.strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
        Ok(rel) => rel.display().to_string(),
        Err(_) => dir.display().to_string(),
    }
}

/// Truncates from the left, keeping the tail (the interesting end of a path).
pub fn fit_tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut kept = Vec::new();
    let mut used = 1; // the ellipsis
    for ch in text.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        kept.push(ch);
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

/// Pads with spaces on the left up to `width` display columns.
pub fn pad_left(text: &str, width: usize) -> String {
    format!("{}{text}", " ".repeat(width.saturating_sub(text.width())))
}

/// Pads with spaces on the right up to `width` display columns.
pub fn pad_right(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MiB");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024 / 2), "2.5 GiB");
    }

    #[test]
    fn sizes_never_print_1024_of_a_unit() {
        assert_eq!(human_size(1024 * 1024 - 1), "1.0 MiB");
        assert_eq!(human_size(1024 * 1024 * 1024 - 1), "1.0 GiB");
    }

    #[test]
    fn ages_pick_a_sensible_unit() {
        assert_eq!(human_age(5), "just now");
        assert_eq!(human_age(90), "1m ago");
        assert_eq!(human_age(3 * 3600), "3h ago");
        assert_eq!(human_age(3 * 86400), "3d ago");
        assert_eq!(human_age(90 * 86400), "3mo ago");
        assert_eq!(human_age(800 * 86400), "2y ago");
    }

    #[test]
    fn paths_are_shown_relative_to_the_root() {
        let root = Path::new("/work");
        assert_eq!(display_path(root, Path::new("/work")), ".");
        assert_eq!(display_path(root, Path::new("/work/a/b")), "a/b");
        assert_eq!(display_path(root, Path::new("/else/a")), "/else/a");
    }

    #[test]
    fn truncation_respects_display_width() {
        assert_eq!(fit_tail("short", 10), "short");
        assert_eq!(fit_tail("workspace/project", 8), "…project");
        assert_eq!(fit_tail("anything", 0), "");
        // Wide glyphs take two columns each.
        assert_eq!(fit_tail("日本語", 5), "…本語");
        assert_eq!(fit_tail("日本語", 4), "…語");
    }

    #[test]
    fn padding_counts_columns_not_bytes() {
        assert_eq!(pad_left("ab", 4), "  ab");
        assert_eq!(pad_right("日", 4), "日  ");
        assert_eq!(pad_left("toolong", 3), "toolong");
    }
}
