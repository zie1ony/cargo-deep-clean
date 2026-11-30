//! A cell buffer that only sends the terminal what changed since last frame.

use std::io::{self, Write};

use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// ANSI 256-colour index.
    pub fg: u8,
    pub bg: Option<u8>,
    pub bold: bool,
}

impl Style {
    pub const fn fg(fg: u8) -> Self {
        Self {
            fg,
            bg: None,
            bold: false,
        }
    }

    pub const fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub const fn on(self, bg: u8) -> Self {
        Self {
            bg: Some(bg),
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    ch: char,
    style: Style,
}

/// Second half of a double-width glyph; never printed on its own.
const CONTINUATION: char = '\0';
const BLANK: Cell = Cell {
    ch: ' ',
    style: Style::fg(0),
};
/// Differs from anything drawable, forcing a repaint.
const STALE: Cell = Cell {
    ch: '\u{1}',
    style: Style::fg(0),
};

pub struct Canvas {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    shown: Vec<Cell>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![BLANK; width * height],
            shown: vec![STALE; width * height],
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        *self = Self::new(width, height);
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn clear(&mut self) {
        self.cells.fill(BLANK);
    }

    pub fn set(&mut self, x: usize, y: usize, ch: char, style: Style) {
        if x >= self.width || y >= self.height {
            return;
        }
        let index = y * self.width + x;
        // Overwriting half of a wide glyph must not leave the other half behind.
        if self.cells[index].ch == CONTINUATION && x > 0 {
            self.cells[index - 1].ch = ' ';
        }
        if x + 1 < self.width && self.cells[index + 1].ch == CONTINUATION {
            self.cells[index + 1].ch = ' ';
        }
        self.cells[index] = Cell { ch, style };
    }

    /// Writes `text` starting at `(x, y)`, clipped to the canvas, and returns
    /// the column after the last glyph.
    pub fn put(&mut self, mut x: usize, y: usize, text: &str, style: Style) -> usize {
        for ch in text.chars() {
            let width = ch.width().unwrap_or(0);
            if width == 0 {
                continue;
            }
            if x + width > self.width {
                break;
            }
            self.set(x, y, ch, style);
            if width == 2 {
                self.set(x + 1, y, CONTINUATION, style);
            }
            x += width;
        }
        x
    }

    pub fn fill(&mut self, x: usize, y: usize, width: usize, style: Style) {
        for x in x..(x + width).min(self.width) {
            self.set(x, y, ' ', style);
        }
    }

    /// Draws a double-line box with an opaque interior.
    pub fn frame(&mut self, x: usize, y: usize, width: usize, height: usize, style: Style) {
        if width < 2 || height < 2 {
            return;
        }
        let (right, bottom) = (x + width - 1, y + height - 1);
        for row in y + 1..bottom {
            self.set(x, row, '║', style);
            self.fill(x + 1, row, width - 2, style);
            self.set(right, row, '║', style);
        }
        for col in x + 1..right {
            self.set(col, y, '═', style);
            self.set(col, bottom, '═', style);
        }
        self.set(x, y, '╔', style);
        self.set(right, y, '╗', style);
        self.set(x, bottom, '╚', style);
        self.set(right, bottom, '╝', style);
    }

    /// Draws a divider across a box drawn with [`Canvas::frame`].
    pub fn divider(&mut self, x: usize, y: usize, width: usize, style: Style) {
        if width < 2 {
            return;
        }
        self.set(x, y, '╟', style);
        for col in x + 1..x + width - 1 {
            self.set(col, y, '─', style);
        }
        self.set(x + width - 1, y, '╢', style);
    }

    /// Sends every cell that changed since the previous flush.
    pub fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        // Synchronized update: the terminal presents the frame atomically.
        out.write_all(b"\x1b[?2026h")?;
        let mut active: Option<Style> = None;

        for y in 0..self.height {
            let row = y * self.width;
            let mut pen: Option<usize> = None; // where the terminal cursor sits
            let mut x = 0;
            while x < self.width {
                if self.cells[row + x] == self.shown[row + x] {
                    x += 1;
                    continue;
                }
                // A wide glyph is always repainted from its first half.
                let start = if self.cells[row + x].ch == CONTINUATION && x > 0 {
                    x - 1
                } else {
                    x
                };
                let cell = self.cells[row + start];
                if pen != Some(start) {
                    write!(out, "\x1b[{};{}H", y + 1, start + 1)?;
                }
                if active != Some(cell.style) {
                    write_style(out, cell.style)?;
                    active = Some(cell.style);
                }
                let ch = if cell.ch == CONTINUATION {
                    ' '
                } else {
                    cell.ch
                };
                write!(out, "{ch}")?;
                let wide = start + 1 < self.width && self.cells[row + start + 1].ch == CONTINUATION;
                x = start + if wide { 2 } else { 1 };
                pen = Some(x);
            }
        }

        out.write_all(b"\x1b[0m\x1b[?2026l")?;
        out.flush()?;
        self.shown.copy_from_slice(&self.cells);
        Ok(())
    }

    #[cfg(test)]
    pub fn row_text(&self, y: usize) -> String {
        self.cells[y * self.width..(y + 1) * self.width]
            .iter()
            .filter(|cell| cell.ch != CONTINUATION)
            .map(|cell| cell.ch)
            .collect()
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        (0..self.height)
            .map(|y| self.row_text(y))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn write_style(out: &mut impl Write, style: Style) -> io::Result<()> {
    write!(
        out,
        "\x1b[0;{}38;5;{}",
        if style.bold { "1;" } else { "" },
        style.fg
    )?;
    if let Some(bg) = style.bg {
        write!(out, ";48;5;{bg}")?;
    }
    out.write_all(b"m")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Style = Style::fg(46);

    fn flushed(canvas: &mut Canvas) -> String {
        let mut out = Vec::new();
        canvas.flush(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn put_clips_at_the_right_edge() {
        let mut canvas = Canvas::new(5, 1);
        assert_eq!(canvas.put(3, 0, "abcdef", PLAIN), 5);
        assert_eq!(canvas.row_text(0), "   ab");
        // Out-of-bounds writes are ignored rather than panicking.
        canvas.put(0, 7, "nope", PLAIN);
        canvas.set(9, 0, 'x', PLAIN);
    }

    #[test]
    fn wide_glyphs_occupy_two_cells() {
        let mut canvas = Canvas::new(6, 1);
        assert_eq!(canvas.put(0, 0, "日本x", PLAIN), 5);
        assert_eq!(canvas.row_text(0), "日本x ");
        // A wide glyph that does not fully fit is dropped.
        let mut narrow = Canvas::new(3, 1);
        assert_eq!(narrow.put(0, 0, "日本", PLAIN), 2);
        assert_eq!(narrow.row_text(0), "日 ");
    }

    #[test]
    fn overwriting_half_a_wide_glyph_blanks_the_other_half() {
        let mut canvas = Canvas::new(4, 1);
        canvas.put(0, 0, "日本", PLAIN);
        canvas.set(1, 0, 'x', PLAIN);
        assert_eq!(canvas.row_text(0), " x本");
        canvas.set(2, 0, 'y', PLAIN);
        assert_eq!(canvas.row_text(0), " xy ");
    }

    #[test]
    fn second_flush_only_sends_what_changed() {
        let mut canvas = Canvas::new(10, 2);
        canvas.put(0, 0, "matrix", PLAIN);
        assert!(flushed(&mut canvas).contains("matrix"));

        let unchanged = flushed(&mut canvas);
        assert!(
            !unchanged.contains("matrix") && !unchanged.contains('H'),
            "{unchanged:?}"
        );

        canvas.set(2, 0, 'X', PLAIN);
        let delta = flushed(&mut canvas);
        assert!(delta.contains("\x1b[1;3H"), "{delta:?}");
        assert!(delta.contains('X') && !delta.contains("ma"), "{delta:?}");
    }

    #[test]
    fn frame_is_opaque_and_bordered() {
        let mut canvas = Canvas::new(6, 4);
        canvas.put(0, 1, "rrrrrr", PLAIN);
        canvas.frame(0, 0, 6, 4, PLAIN);
        canvas.divider(0, 2, 6, PLAIN);
        assert_eq!(canvas.text(), "╔════╗\n║    ║\n╟────╢\n╚════╝");
    }
}
