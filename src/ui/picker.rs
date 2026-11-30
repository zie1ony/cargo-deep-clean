//! Selection state for the list of targets. Knows nothing about drawing.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::scan::Project;

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Stay,
    Confirm,
    Abort,
}

pub struct Picker {
    items: Vec<Project>,
    picked: Vec<bool>,
    cursor: usize,
    offset: usize,
    page: usize,
}

impl Picker {
    /// Everything starts selected: the common case is "clean it all, except…".
    pub fn new(items: Vec<Project>) -> Self {
        let picked = vec![true; items.len()];
        Self {
            items,
            picked,
            cursor: 0,
            offset: 0,
            page: 1,
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Verdict {
        let last = self.items.len().saturating_sub(1);
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('c' | 'd') => Verdict::Abort,
                _ => Verdict::Stay,
            };
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (self.cursor + 1).min(last),
            KeyCode::PageUp => self.cursor = self.cursor.saturating_sub(self.page),
            KeyCode::PageDown => self.cursor = (self.cursor + self.page).min(last),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.cursor = last,
            KeyCode::Char(' ') => {
                if let Some(picked) = self.picked.get_mut(self.cursor) {
                    *picked = !*picked;
                }
            }
            KeyCode::Char('a') => self.picked.fill(true),
            KeyCode::Char('n') => self.picked.fill(false),
            KeyCode::Char('i') => self.picked.iter_mut().for_each(|picked| *picked = !*picked),
            KeyCode::Enter => return Verdict::Confirm,
            KeyCode::Esc | KeyCode::Char('q') => return Verdict::Abort,
            _ => {}
        }
        Verdict::Stay
    }

    /// Tells the picker how many rows are on screen and scrolls so the cursor
    /// is among them.
    pub fn set_viewport(&mut self, rows: usize) {
        self.page = rows.max(1);
        if self.cursor < self.offset {
            self.offset = self.cursor;
        } else if self.cursor >= self.offset + self.page {
            self.offset = self.cursor + 1 - self.page;
        }
        self.offset = self.offset.min(self.items.len().saturating_sub(self.page));
    }

    pub fn items(&self) -> &[Project] {
        &self.items
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn is_picked(&self, index: usize) -> bool {
        self.picked[index]
    }

    pub fn picked_count(&self) -> usize {
        self.picked.iter().filter(|picked| **picked).count()
    }

    pub fn picked_size(&self) -> u64 {
        self.picked_items().map(|item| item.size).sum()
    }

    pub fn total_size(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum()
    }

    pub fn into_picked(self) -> Vec<Project> {
        self.items
            .into_iter()
            .zip(self.picked)
            .filter_map(|(item, picked)| picked.then_some(item))
            .collect()
    }

    fn picked_items(&self) -> impl Iterator<Item = &Project> {
        self.items
            .iter()
            .zip(&self.picked)
            .filter_map(|(item, picked)| picked.then_some(item))
    }
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use super::*;

    pub fn project(name: &str, size: u64) -> Project {
        let dir = PathBuf::from("/root").join(name);
        Project {
            target: dir.join("target"),
            dir,
            size,
            modified: None,
        }
    }

    pub fn picker(sizes: &[u64]) -> Picker {
        Picker::new(
            sizes
                .iter()
                .enumerate()
                .map(|(i, size)| project(&format!("p{i}"), *size))
                .collect(),
        )
    }

    fn press(picker: &mut Picker, code: KeyCode) -> Verdict {
        picker.on_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn names(picker: Picker) -> Vec<String> {
        picker
            .into_picked()
            .iter()
            .map(|p| p.dir.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn everything_is_selected_by_default() {
        let picker = picker(&[30, 20, 10]);
        assert_eq!(picker.picked_count(), 3);
        assert_eq!(picker.picked_size(), 60);
        assert_eq!(names(picker), ["p0", "p1", "p2"]);
    }

    #[test]
    fn space_toggles_the_row_under_the_cursor() {
        let mut picker = picker(&[30, 20, 10]);
        press(&mut picker, KeyCode::Down);
        assert_eq!(press(&mut picker, KeyCode::Char(' ')), Verdict::Stay);
        assert_eq!(picker.picked_size(), 40);
        assert_eq!(names(picker), ["p0", "p2"]);
    }

    #[test]
    fn bulk_keys_select_all_none_and_invert() {
        let mut picker = picker(&[30, 20, 10]);
        press(&mut picker, KeyCode::Char('n'));
        assert_eq!(picker.picked_count(), 0);
        press(&mut picker, KeyCode::Char(' '));
        press(&mut picker, KeyCode::Char('i'));
        assert_eq!(picker.picked_size(), 30);
        press(&mut picker, KeyCode::Char('a'));
        assert_eq!(picker.picked_count(), 3);
    }

    #[test]
    fn cursor_stays_within_the_list() {
        let mut picker = picker(&[30, 20, 10]);
        press(&mut picker, KeyCode::Up);
        assert_eq!(picker.cursor(), 0);
        for _ in 0..10 {
            press(&mut picker, KeyCode::Char('j'));
        }
        assert_eq!(picker.cursor(), 2);
        press(&mut picker, KeyCode::Home);
        assert_eq!(picker.cursor(), 0);
        press(&mut picker, KeyCode::End);
        assert_eq!(picker.cursor(), 2);
        press(&mut picker, KeyCode::Char('k'));
        assert_eq!(picker.cursor(), 1);
    }

    #[test]
    fn viewport_follows_the_cursor() {
        let mut picker = picker(&[9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
        picker.set_viewport(4);
        press(&mut picker, KeyCode::PageDown);
        picker.set_viewport(4);
        assert_eq!((picker.cursor(), picker.offset()), (4, 1));
        press(&mut picker, KeyCode::End);
        picker.set_viewport(4);
        assert_eq!((picker.cursor(), picker.offset()), (9, 6));
        press(&mut picker, KeyCode::PageUp);
        press(&mut picker, KeyCode::PageUp);
        picker.set_viewport(4);
        assert_eq!((picker.cursor(), picker.offset()), (1, 1));
        // A taller window never leaves blank rows at the bottom.
        picker.set_viewport(30);
        assert_eq!(picker.offset(), 0);
    }

    #[test]
    fn enter_confirms_and_quit_keys_abort() {
        let mut picker = picker(&[1]);
        assert_eq!(press(&mut picker, KeyCode::Enter), Verdict::Confirm);
        assert_eq!(press(&mut picker, KeyCode::Char('q')), Verdict::Abort);
        assert_eq!(press(&mut picker, KeyCode::Esc), Verdict::Abort);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(picker.on_key(ctrl_c), Verdict::Abort);
        // Ctrl+A must not be mistaken for "select all".
        picker.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        picker.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(picker.picked_count(), 0);
    }
}
