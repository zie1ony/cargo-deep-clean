//! Draws the scanning splash and the target picker onto a [`Canvas`].

use std::path::Path;
use std::time::{Duration, SystemTime};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::canvas::{Canvas, Style};
use super::palette::*;
use super::picker::Picker;
use crate::fmt::{display_path, fit_tail, human_age, human_size, pad_left, pad_right};

const TITLE: &str = " CARGO TARGET CLEANER ";
const BORDER: Style = Style::fg(MID);
const TITLE_STYLE: Style = Style::fg(BRIGHT).bold();
const LABEL: Style = Style::fg(MID);
const VALUE: Style = Style::fg(BRIGHT);
const KEY: Style = Style::fg(WHITE).bold();

/// Rows of the picker panel that are not list entries.
const PICKER_CHROME: usize = 8;

#[derive(Debug, Default, Clone, Copy)]
pub struct ScanState {
    pub located: usize,
    pub measured: Option<(usize, usize)>,
}

pub fn draw_scan(canvas: &mut Canvas, state: &ScanState, elapsed: Duration) {
    let located = format!("{} located", state.located);
    let measured = match state.measured {
        Some((done, total)) => format!("{done}/{total}"),
        None => "…".to_string(),
    };

    let (width, height) = (canvas.width(), canvas.height());
    let (box_width, box_height) = (48, 9);
    if width < box_width || height < box_height {
        canvas.put(
            0,
            0,
            &format!("tracing targets: {located}, weighed {measured}"),
            VALUE,
        );
        return;
    }
    let (x, y) = ((width - box_width) / 2, (height - box_height) / 2);
    canvas.frame(x, y, box_width, box_height, BORDER);
    canvas.put(x + 2, y, TITLE, TITLE_STYLE);
    canvas.put(x + box_width - 11, y + box_height - 1, " q abort ", LABEL);

    // Typed out as the scan runs; it never delays the scan itself.
    let lines = ["Wake up, Neo...", "The Matrix has your disk space."];
    let mut typed = (elapsed.as_millis() / 35) as usize;
    for (row, line) in lines.iter().enumerate() {
        let shown: String = line.chars().take(typed).collect();
        let style = if row == 0 {
            Style::fg(WHITE).bold()
        } else {
            Style::fg(GLOW)
        };
        let end = canvas.put(x + 3, y + 2 + row, &shown, style);
        let finished = typed >= line.chars().count();
        let is_last = row == lines.len() - 1;
        if !finished || (is_last && (elapsed.as_millis() / 400).is_multiple_of(2)) {
            canvas.put(end, y + 2 + row, "█", VALUE);
        }
        if !finished {
            break;
        }
        typed = typed.saturating_sub(line.chars().count() + 8); // a short pause between lines
    }

    let mut status = |row: usize, label: &str, value: &str| {
        let mut pen = Pen::new(canvas, x + 3, y + row, x + box_width - 2);
        pen.put(&format!("{label:.<24} "), LABEL).put(value, VALUE);
    };
    status(5, "tracing targets ", &located);
    status(6, "weighing them ", &measured);
}

pub fn draw_picker(canvas: &mut Canvas, picker: &mut Picker, root: &Path, now: SystemTime) {
    let (width, height) = (canvas.width(), canvas.height());
    if width < 40 || height < PICKER_CHROME + 1 {
        canvas.put(0, 0, "terminal too small: enlarge it, or q to quit", VALUE);
        return;
    }

    let panel_width = if width >= 64 {
        (width - 6).min(112)
    } else {
        width
    };
    let breathing_room = if height >= PICKER_CHROME + 6 { 2 } else { 0 };
    let rows = picker
        .items()
        .len()
        .min(height - PICKER_CHROME - breathing_room)
        .max(1);
    picker.set_viewport(rows);
    let panel_height = rows + PICKER_CHROME;
    let (x, y) = ((width - panel_width) / 2, (height - panel_height) / 2);
    let (inner_x, inner_end) = (x + 2, x + panel_width - 2);

    canvas.frame(x, y, panel_width, panel_height, BORDER);
    canvas.put(x + 2, y, TITLE, TITLE_STYLE);

    // Scan root on the left, grand total on the right.
    let count = picker.items().len();
    let summary = format!(
        "{count} target{} · {}",
        plural(count),
        human_size(picker.total_size())
    );
    let root_width = (inner_end - inner_x).saturating_sub(summary.width() + 7);
    Pen::new(canvas, inner_x, y + 1, inner_end)
        .put("root ", LABEL)
        .put(&fit_tail(&root.display().to_string(), root_width), VALUE);
    canvas.put(
        inner_end.saturating_sub(summary.width()),
        y + 1,
        &summary,
        VALUE,
    );
    canvas.divider(x, y + 2, panel_width, BORDER);

    let largest = picker
        .items()
        .iter()
        .map(|item| item.size)
        .max()
        .unwrap_or(0);
    let layout = RowLayout::new(panel_width);
    for slot in 0..rows {
        let index = picker.offset() + slot;
        if index >= count {
            break;
        }
        draw_row(
            canvas,
            picker,
            root,
            now,
            index,
            largest,
            &layout,
            (x, y + 3 + slot),
        );
    }

    let below = y + 3 + rows;
    canvas.divider(x, below, panel_width, BORDER);
    if count > rows {
        let range = format!(
            " {}–{} of {count} ",
            picker.offset() + 1,
            picker.offset() + rows
        );
        canvas.put(
            inner_end.saturating_sub(range.width()),
            below,
            &range,
            LABEL,
        );
    }

    let mut pen = Pen::new(canvas, inner_x, below + 1, inner_end);
    if picker.picked_count() == 0 {
        pen.put("selected ", LABEL)
            .put("0", KEY)
            .put(&format!("/{count}"), VALUE);
        pen.put("  ▸  ", Style::fg(DIM))
            .put("nothing will be cleaned", LABEL);
    } else {
        pen.put("selected ", LABEL)
            .put(&picker.picked_count().to_string(), KEY)
            .put(&format!("/{count}"), VALUE);
        pen.put("  ▸  ", Style::fg(DIM))
            .put(&human_size(picker.picked_size()), KEY)
            .put(" to free", LABEL);
    }

    let mut pen = Pen::new(canvas, inner_x, below + 2, inner_end);
    for (key, action) in [
        ("↑↓", "move"),
        ("space", "toggle"),
        ("a", "all"),
        ("n", "none"),
        ("i", "invert"),
    ] {
        pen.put(key, KEY).put(&format!(" {action}  "), LABEL);
    }

    let mut pen = Pen::new(canvas, inner_x, below + 3, inner_end);
    let roomy = inner_end - inner_x >= 60;
    pen.put("enter", Style::fg(RED).bold())
        .put(
            if roomy {
                " red pill: clean selected   "
            } else {
                " clean   "
            },
            LABEL,
        )
        .put("q", Style::fg(BLUE).bold())
        .put(
            if roomy {
                " blue pill: walk away"
            } else {
                " quit"
            },
            LABEL,
        );
}

/// Column widths of a list row, derived from the panel width.
struct RowLayout {
    panel_width: usize,
    path: usize,
    bar: bool,
    age: bool,
}

impl RowLayout {
    const MARK: usize = 3;
    const CHECKBOX: usize = 3;
    const SIZE: usize = 11;
    const BAR: usize = 10;
    const AGE: usize = 10;
    const GAP: usize = 2;

    fn new(panel_width: usize) -> Self {
        let bar = panel_width >= 72;
        let age = panel_width >= 54;
        // Borders, fixed columns, the gap before the path and a trailing pad.
        let mut fixed = 2 + Self::MARK + Self::CHECKBOX + Self::SIZE + Self::GAP + 1;
        if bar {
            fixed += Self::GAP + Self::BAR;
        }
        if age {
            fixed += Self::AGE;
        }
        Self {
            panel_width,
            path: panel_width.saturating_sub(fixed),
            bar,
            age,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    canvas: &mut Canvas,
    picker: &Picker,
    root: &Path,
    now: SystemTime,
    index: usize,
    largest: u64,
    layout: &RowLayout,
    (x, y): (usize, usize),
) {
    let item = &picker.items()[index];
    let on_cursor = index == picker.cursor();
    let picked = picker.is_picked(index);

    let lit = |style: Style| if on_cursor { style.on(DARK) } else { style };
    let text = lit(match (on_cursor, picked) {
        (true, true) => Style::fg(WHITE).bold(),
        (true, false) => Style::fg(FADED),
        (false, true) => Style::fg(BRIGHT),
        (false, false) => Style::fg(DIM),
    });
    let bar_style = lit(Style::fg(if picked { GREEN } else { DIM }));
    let age_style = lit(Style::fg(match (on_cursor, picked) {
        (true, _) => GLOW,
        (false, true) => MID,
        (false, false) => DIM,
    }));

    if on_cursor {
        canvas.fill(x + 1, y, layout.panel_width - 2, text);
    }
    let mut pen = Pen::new(canvas, x + 1, y, x + layout.panel_width - 1);
    pen.put(
        if on_cursor { " ▸ " } else { "   " },
        lit(Style::fg(BRIGHT).bold()),
    );
    pen.put(if picked { "[x]" } else { "[ ]" }, text);
    pen.put(&pad_left(&human_size(item.size), RowLayout::SIZE), text);
    if layout.bar {
        let filled = match item.size {
            0 => 0,
            size => ((size as u128 * RowLayout::BAR as u128).div_ceil(largest.max(1) as u128)
                as usize)
                .clamp(1, RowLayout::BAR),
        };
        pen.put("  ", text)
            .put(&pad_right(&"█".repeat(filled), RowLayout::BAR), bar_style);
    }
    let path = fit_tail(&display_path(root, &item.dir), layout.path);
    pen.put("  ", text)
        .put(&pad_right(&path, layout.path), text);
    if layout.age {
        let age = item
            .modified
            .map(|modified| human_age(now.duration_since(modified).unwrap_or_default().as_secs()))
            .unwrap_or_else(|| "empty".to_string());
        pen.put(&pad_left(&age, RowLayout::AGE), age_style);
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Writes styled segments left to right, never past `end`.
struct Pen<'a> {
    canvas: &'a mut Canvas,
    x: usize,
    y: usize,
    end: usize,
}

impl<'a> Pen<'a> {
    fn new(canvas: &'a mut Canvas, x: usize, y: usize, end: usize) -> Self {
        Self { canvas, x, y, end }
    }

    fn put(&mut self, text: &str, style: Style) -> &mut Self {
        let mut buffer = [0u8; 4];
        for ch in text.chars() {
            if self.x + ch.width().unwrap_or(0) > self.end {
                break;
            }
            self.x = self
                .canvas
                .put(self.x, self.y, ch.encode_utf8(&mut buffer), style);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::scan::Project;
    use crate::ui::picker::tests::{picker, project};

    const GIB: u64 = 1024 * 1024 * 1024;

    fn render(picker: &mut Picker, width: usize, height: usize) -> String {
        let mut canvas = Canvas::new(width, height);
        draw_picker(&mut canvas, picker, Path::new("/root"), SystemTime::now());
        canvas.text()
    }

    #[test]
    fn picker_lists_targets_with_sizes_and_totals() {
        let mut picker = picker(&[3 * GIB, GIB]);
        let screen = render(&mut picker, 100, 30);
        assert!(screen.contains("CARGO TARGET CLEANER"), "{screen}");
        assert!(screen.contains("root /root"), "{screen}");
        assert!(screen.contains("2 targets · 4.0 GiB"), "{screen}");
        assert!(
            screen.contains("▸ [x]    3.0 GiB  ██████████  p0"),
            "{screen}"
        );
        assert!(
            screen.contains("  [x]    1.0 GiB  ████        p1"),
            "{screen}"
        );
        assert!(
            screen.contains("selected 2/2  ▸  4.0 GiB to free"),
            "{screen}"
        );
        assert!(screen.contains("red pill"), "{screen}");
    }

    #[test]
    fn picker_reflects_deselection() {
        let mut picker = picker(&[3 * GIB, GIB]);
        picker.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        let screen = render(&mut picker, 100, 30);
        assert!(screen.contains("▸ [ ]    3.0 GiB"), "{screen}");
        assert!(
            screen.contains("selected 1/2  ▸  1.0 GiB to free"),
            "{screen}"
        );
        picker.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(render(&mut picker, 100, 30).contains("nothing will be cleaned"));
    }

    #[test]
    fn long_lists_scroll_and_say_where_they_are() {
        let sizes: Vec<u64> = (0..40).rev().collect();
        let mut picker = picker(&sizes);
        let screen = render(&mut picker, 80, 20);
        assert!(screen.contains(" 1–10 of 40 "), "{screen}");
        assert!(screen.contains("p9") && !screen.contains("p10"), "{screen}");
        picker.on_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        let screen = render(&mut picker, 80, 20);
        assert!(screen.contains(" 31–40 of 40 "), "{screen}");
        assert!(
            screen.contains("▸ [x]") && screen.contains("p39"),
            "{screen}"
        );
    }

    #[test]
    fn every_row_keeps_the_panel_intact_at_any_size() {
        let mut items: Vec<Project> = (0..5)
            .map(|i| project(&format!("crate-{i}"), i * GIB))
            .collect();
        items.push(project(&"very-long-directory-name/".repeat(12), 7 * GIB));
        items.push(project("日本語のプロジェクト/クレート", 2 * GIB));
        let mut picker = Picker::new(items);

        for width in 40..140 {
            for height in [PICKER_CHROME + 1, 12, 24, 50] {
                let screen = render(&mut picker, width, height);
                for line in screen.lines().filter(|line| line.contains('║')) {
                    let trimmed = line.trim();
                    assert!(
                        trimmed.starts_with('║') && trimmed.ends_with('║'),
                        "{width}x{height}: {line:?}"
                    );
                    assert_eq!(line.width(), width, "{width}x{height}: {line:?}");
                }
            }
        }
    }

    #[test]
    fn tiny_terminals_get_a_hint_instead_of_a_broken_panel() {
        let mut picker = picker(&[GIB]);
        assert!(render(&mut picker, 30, 30).contains("terminal too small"));
        assert!(render(&mut picker, 80, 5).contains("terminal too small"));
    }

    #[test]
    fn scan_splash_types_its_greeting_and_reports_progress() {
        let state = ScanState {
            located: 12,
            measured: Some((5, 12)),
        };
        let mut canvas = Canvas::new(80, 24);
        draw_scan(&mut canvas, &state, Duration::from_millis(105));
        let early = canvas.text();
        assert!(early.contains("Wak█") && !early.contains("Wake"), "{early}");

        canvas.clear();
        draw_scan(&mut canvas, &state, Duration::from_secs(10));
        let late = canvas.text();
        assert!(late.contains("Wake up, Neo..."), "{late}");
        assert!(late.contains("The Matrix has your disk space."), "{late}");
        assert!(
            late.contains("tracing targets ........ 12 located"),
            "{late}"
        );
        assert!(late.contains("weighing them .......... 5/12"), "{late}");

        let mut small = Canvas::new(40, 3);
        draw_scan(&mut small, &ScanState::default(), Duration::ZERO);
        assert!(small.text().contains("tracing targets: 0 located"));
    }
}
