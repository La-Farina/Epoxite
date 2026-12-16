//! Literal search in the Rust/text editor. Store one running total per matching
//! line rather than a position for every byte in a large generated expression.
use super::*;
use chrome::{tail, ACCENT, FAINT, INK, WARM};

#[derive(Default)]
pub(crate) struct Search {
    origin: (usize, usize, usize, usize),
    fold: Option<(usize, usize)>,
    query: String,
    size: usize,
    counts: Vec<(usize, usize)>,
    current: usize,
}

impl Search {
    pub fn active(&self) -> bool {
        !self.query.is_empty() && self.total() != 0
    }
    fn total(&self) -> usize {
        self.counts.last().map_or(0, |p| p.1)
    }
    fn scan(&mut self, e: &Editor, text: &str) {
        self.query = text.to_string();
        self.size = text.chars().count();
        self.counts.clear();
        self.current = 0;
        if text.is_empty() {
            return;
        }
        let mut total = 0;
        for (i, line) in e.lines.iter().enumerate() {
            let count = line.matches(text).count();
            if count != 0 {
                total += count;
                self.counts.push((i, total))
            }
        }
        if total > 0 {
            self.current = self.before(e, self.origin.0, self.origin.1) % total
        }
    }
    fn before(&self, e: &Editor, row: usize, col: usize) -> usize {
        let at = self.counts.partition_point(|p| p.0 < row);
        let mut n = if at == 0 { 0 } else { self.counts[at - 1].1 };
        if self.counts.get(at).is_some_and(|p| p.0 == row) {
            let text = &e.lines[row];
            let end = text.char_indices().nth(col).map_or(text.len(), |p| p.0);
            n += text
                .match_indices(&self.query)
                .take_while(|p| p.0 < end)
                .count();
        }
        n
    }
    fn position(&self, e: &Editor) -> Option<(usize, usize)> {
        let i = self.counts.partition_point(|p| p.1 <= self.current);
        let row = self.counts.get(i)?.0;
        let n = self.current - if i == 0 { 0 } else { self.counts[i - 1].1 };
        let line = e.lines.get(row)?;
        let (byte, _) = line.match_indices(&self.query).nth(n)?;
        Some((row, line[..byte].chars().count()))
    }
    fn label(&self) -> String {
        if self.query.is_empty() {
            String::new()
        } else if !self.active() {
            "No matches".into()
        } else {
            format!("{}/{}", self.current + 1, self.total())
        }
    }
}

impl App {
    pub(crate) fn begin_find(&mut self) {
        let e = &self.rust;
        self.ui.search = Search {
            origin: (e.row, e.col, e.scroll, e.scroll_x),
            fold: self.ui.fold,
            ..Search::default()
        };
        self.mode = Mode::Prompt(Prompt::CodeSearch);
        self.prompt.clear();
        self.rust.break_group();
    }
    fn find_move(&mut self) {
        let e = &mut self.rust;
        let search = &self.ui.search;
        if let Some((r, c)) = search.position(e) {
            self.ui.fold = None;
            e.row = r;
            e.col = c;
            if e.row < e.scroll || e.row >= e.scroll + 3 {
                e.scroll = e.row.saturating_sub(2)
            }
        } else {
            (e.row, e.col, e.scroll, e.scroll_x) = search.origin;
            self.ui.fold = search.fold;
        }
    }
    pub(crate) fn end_find(&mut self) {
        self.ui.search = Search::default();
        self.status = "Search cleared".into()
    }
    pub(crate) fn find_again(&mut self, back: bool) {
        let s = &mut self.ui.search;
        if !s.active() {
            if self.mode == Mode::Normal {
                self.begin_find()
            }
            return;
        }
        let n = s.total();
        let k = s.before(
            &self.rust,
            self.rust.row,
            self.rust.col + usize::from(!back),
        );
        s.current = if back { (k + n - 1) % n } else { k % n };
        self.find_move();
        if self.mode == Mode::Normal {
            self.show_hit()
        }
    }
    fn show_hit(&mut self) {
        let s = &self.ui.search;
        self.status = format!("Find  {}   {}", chrome::clip(&s.query, 45), s.label());
    }
    pub(crate) fn find_input(&mut self, key: Key) {
        match key {
            Key::Escape | Key::CtrlC => {
                let search = std::mem::take(&mut self.ui.search);
                let e = &mut self.rust;
                (e.row, e.col, e.scroll, e.scroll_x) = search.origin;
                self.ui.fold = search.fold;
                self.prompt.clear();
                self.mode = Mode::Normal;
                return;
            }
            Key::Enter => {
                self.mode = Mode::Normal;
                self.prompt.clear();
                if self.ui.search.query.is_empty() {
                    self.end_find()
                } else {
                    self.show_hit();
                    if self.ui.search.active() {
                        let from = self.ui.search.origin.0;
                        if from != self.rust.row {
                            self.ui.back.push(from);
                            self.ui.forward.clear()
                        }
                        self.sync_function();
                    }
                }
                return;
            }
            Key::Backspace => {
                self.prompt.pop();
            }
            Key::Up | Key::Down | Key::Ch('\t') => {
                self.find_again(key == Key::Up);
                return;
            }
            Key::Ctrl('u') => self.prompt.clear(),
            Key::Ch(c) if !c.is_control() => self.prompt.push(c),
            _ => return,
        }
        self.ui.search.scan(&self.rust, &self.prompt);
        self.find_move()
    }
    pub(crate) fn find_bar(&self, s: &mut Screen) {
        let y = s.height - 1;
        let label = self.ui.search.label();
        let hints: &[(&str, &str)] = if s.width >= 74 {
            &[("↑↓", "Move"), ("Enter", "Keep"), ("Esc", "Cancel")]
        } else {
            &[]
        };
        let width = chrome::hint_width(hints);
        let space = s.width.saturating_sub(7 + label.len() + width);
        s.put(1, y, "/", chrome::MARKER, None, 1);
        if self.prompt.is_empty() {
            s.put(3, y, "Find", FAINT, None, space)
        } else {
            s.put(
                2,
                y,
                &format!("{}▏", tail(&self.prompt, space.saturating_sub(1))),
                INK,
                None,
                space,
            )
        }
        chrome::keys(s, s.width - 1 - width, y, width, hints);
        s.put(
            s.width - 3 - width - label.len(),
            y,
            &label,
            if self.ui.search.active() {
                ACCENT
            } else {
                WARM
            },
            None,
            label.len(),
        );
    }
    pub(crate) fn highlight_find(&self, s: &mut Screen, r: Rect) {
        let needle = &self.ui.search;
        if !needle.active() {
            return;
        }
        let margin = chrome::gutter(self.rust.lines.len(), r.w, self.ui.numbers).max(1);
        for (i, part) in self.ui.rust_rows.iter().enumerate() {
            if self.ui.fold.is_some_and(|p| p.0 == part.line) {
                continue;
            }
            let line = &self.rust.lines[part.line];
            let mut last = 0;
            let mut col = 0;
            for (off, hit) in line.match_indices(&needle.query) {
                let start = col + line[last..off].chars().count();
                if start >= part.start + part.len {
                    break;
                }
                col = start + needle.size;
                last = off + hit.len();
                let selected = (part.line, start) == (self.rust.row, self.rust.col);
                for c in start.max(part.start)..col.min(part.start + part.len) {
                    s.highlight(
                        r.x + margin + part.indent + c - part.start,
                        r.y + i,
                        232,
                        if selected { WARM } else { 153 },
                    )
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_counts_unicode_characters_and_multiple_hits() {
        let mut a = App::new(&Options::default()).unwrap();
        a.ui = desk::Desk::default();
        a.focus = Pane::Rust;
        a.rust = Editor::from_text("π cat cat\n\nxcat", false);
        a.rust.col = 3;
        a.begin_find();
        for c in "cat".chars() {
            a.find_input(Key::Ch(c))
        }
        assert_eq!(a.ui.search.label(), "2/3");
        assert_eq!((a.rust.row, a.rust.col), (0, 6));
        a.find_input(Key::Down);
        assert_eq!((a.rust.row, a.rust.col), (2, 1));
        a.find_input(Key::Down);
        assert_eq!((a.rust.row, a.rust.col), (0, 2));
        a.find_input(Key::Up);
        assert_eq!((a.rust.row, a.rust.col), (2, 1));
        a.find_input(Key::Escape);
        assert_eq!((a.rust.row, a.rust.col), (0, 3));
        assert!(!a.rust.dirty);
    }
    #[test]
    fn unmatched_queries_never_move_the_editor() {
        let mut s = Search::default();
        let e = Editor::from_text("aaaaaa", false);
        s.scan(&e, "aa");
        assert_eq!(s.total(), 3);
        s.scan(&e, "ab");
        assert_eq!(s.position(&e), None);
        s.scan(&e, "");
        assert_eq!(s.position(&e), None);
    }
}
