//! Minimal line buffer with bounded snapshot undo groups.
//! Each uninterrupted run of inserted characters shares an undo step.
use std::rc::Rc;
#[derive(Clone, Debug)]
struct Snapshot {
    lines: Vec<Rc<String>>,
    row: usize,
    col: usize,
}

#[derive(Debug)]
pub struct Editor {
    pub lines: Vec<Rc<String>>,
    pub row: usize,
    pub col: usize,
    pub scroll: usize,
    pub scroll_x: usize,
    pub dirty: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    grouped: bool,
}

impl Editor {
    pub fn from_text(source: &str, dirty: bool) -> Self {
        let lines = source.split('\n').map(|line| Rc::new(line.to_owned())).collect();
        Self { lines, row: 0, col: 0, scroll: 0, scroll_x: 0,
            dirty, undo: Vec::new(), redo: Vec::new(), grouped: false }
    }
    pub fn text(&self) -> String {
        let size = self.lines.iter().map(|line| line.len()).sum::<usize>() + self.lines.len().saturating_sub(1);
        let mut text = String::with_capacity(size);
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 { text.push('\n'); }
            text.push_str(line);
        }
        text
    }
    pub fn break_group(&mut self) { self.grouped = false; }
    pub fn rewrite(&mut self,text:&str){
        self.break_group(); self.before_edit();
        self.lines=text.split('\n').map(|l|Rc::new(l.to_owned())).collect();
        self.row=self.row.min(self.lines.len()-1); self.col=self.col.min(self.current_len());
        self.break_group();
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot { lines: self.lines.clone(), row: self.row, col: self.col }
    }
    fn restore(&mut self, snapshot: Snapshot) {
        self.lines = snapshot.lines;
        self.row = snapshot.row;
        self.col = snapshot.col;
        self.grouped = false;
        self.dirty = true;
    }
    fn before_edit(&mut self) {
        if !self.grouped {
            if self.undo.len() >= 80 { self.undo.remove(0); }
            self.undo.push(self.snapshot());
            self.redo.clear();
            self.grouped = true;
        }
        self.dirty = true;
    }
    fn byte_at(line: &str, col: usize) -> usize {
        line.char_indices().nth(col).map(|(i, _)| i).unwrap_or(line.len())
    }
    fn current_len(&self) -> usize {
        self.lines.get(self.row).map(|l| l.chars().count()).unwrap_or(0)
    }
    pub fn move_left(&mut self) {
        self.break_group();
        if self.col > 0 { self.col -= 1; }
        else if self.row > 0 { self.row -= 1; self.col = self.current_len(); }
    }
    pub fn move_right(&mut self) {
        self.break_group();
        if self.col < self.current_len() { self.col += 1; }
        else if self.row + 1 < self.lines.len() { self.row += 1; self.col = 0; }
    }
    pub fn move_up(&mut self) {
        self.break_group();
        self.row = self.row.saturating_sub(1);
        self.col = self.col.min(self.current_len());
    }
    pub fn move_down(&mut self) {
        self.break_group();
        self.row = (self.row + 1).min(self.lines.len().saturating_sub(1));
        self.col = self.col.min(self.current_len());
    }
    pub fn home(&mut self) { self.break_group(); self.col = 0; }
    pub fn end(&mut self) { self.break_group(); self.col = self.current_len(); }
    pub fn page(&mut self, delta: isize, height: usize) {
        self.break_group();
        self.row = self.row.saturating_add_signed(delta.saturating_mul(height as isize))
            .min(self.lines.len().saturating_sub(1));
        self.col = self.col.min(self.current_len());
    }
    pub fn insert(&mut self, ch: char) {
        if ch == '\n' { self.newline(); return; }
        self.before_edit();
        let idx = Self::byte_at(&self.lines[self.row], self.col);
        Rc::make_mut(&mut self.lines[self.row]).insert(idx, ch);
        self.col += 1;
    }
    pub fn insert_str(&mut self, text: &str) {
        self.break_group();
        for c in text.chars() { self.insert(c); }
        self.break_group();
    }
    pub fn newline(&mut self) {
        self.break_group();
        self.before_edit();
        let idx = Self::byte_at(&self.lines[self.row], self.col);
        let suffix = Rc::make_mut(&mut self.lines[self.row]).split_off(idx);
        self.row += 1; self.col = 0;
        self.lines.insert(self.row, Rc::new(suffix));
        self.break_group();
    }
    pub fn backspace(&mut self) {
        if self.row == 0 && self.col == 0 { return; }
        self.before_edit();
        if self.col > 0 {
            let end = Self::byte_at(&self.lines[self.row], self.col);
            let start = Self::byte_at(&self.lines[self.row], self.col - 1);
            Rc::make_mut(&mut self.lines[self.row]).replace_range(start..end, "");
            self.col -= 1;
        } else {
            let removed = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.current_len();
            Rc::make_mut(&mut self.lines[self.row]).push_str(&removed);
        }
    }
    pub fn delete(&mut self) {
        if self.col >= self.current_len() && self.row + 1 == self.lines.len() { return; }
        self.before_edit();
        if self.col < self.current_len() {
            let start = Self::byte_at(&self.lines[self.row], self.col);
            let end = Self::byte_at(&self.lines[self.row], self.col + 1);
            Rc::make_mut(&mut self.lines[self.row]).replace_range(start..end, "");
        } else {
            let next = self.lines.remove(self.row + 1);
            Rc::make_mut(&mut self.lines[self.row]).push_str(&next);
        }
    }
    pub fn undo(&mut self) -> bool {
        self.break_group();
        let Some(s) = self.undo.pop() else { return false; };
        self.redo.push(self.snapshot());
        self.restore(s);
        true
    }
    pub fn redo(&mut self) -> bool {
        self.break_group();
        let Some(s) = self.redo.pop() else { return false; };
        self.undo.push(self.snapshot());
        self.restore(s);
        true
    }
    pub fn find(&mut self, query: &str) -> bool {
        if query.is_empty() { return false; }
        self.break_group();
        for n in 0..self.lines.len() {
            let row = (self.row + n) % self.lines.len();
            let line = &self.lines[row];
            let from = if n == 0 { Self::byte_at(line, self.col.saturating_add(1)) } else { 0 };
            if let Some(pos) = line[from..].find(query) {
                self.row = row;
                self.col = line[..from + pos].chars().count();
                return true;
            }
        }
        for (row, line) in self.lines.iter().enumerate() {
            if let Some(pos) = line.find(query) {
                self.row = row;
                self.col = line[..pos].chars().count();
                return true;
            }
        }
        false
    }
    pub fn ensure_visible(&mut self, height: usize, width: usize) {
        if height == 0 || width == 0 { return; }
        if self.row < self.scroll { self.scroll = self.row; }
        if self.row >= self.scroll + height { self.scroll = self.row + 1 - height; }
        if self.col < self.scroll_x { self.scroll_x = self.col; }
        if self.col >= self.scroll_x + width { self.scroll_x = self.col + 1 - width; }
    }
    pub fn line(&self) -> String {
        self.lines.get(self.row).map(|line| line.as_ref().clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_edits_and_undo() {
        let mut b = Editor::from_text("a🙂b", false);
        b.move_right(); b.move_right();
        b.insert('!');
        assert_eq!(b.text(), "a🙂!b");
        assert!(b.undo());
        assert_eq!(b.text(), "a🙂b");
        assert!(b.redo());
        assert_eq!(b.text(), "a🙂!b");
    }
    #[test]
    fn history_shares_untouched_lines() {
        let mut editor = Editor::from_text("first\nsecond", false);
        editor.insert('x');
        assert!(Rc::ptr_eq(&editor.lines[1], &editor.undo[0].lines[1]));
        editor.break_group();
        editor.insert('y');
        assert!(editor.undo());
        assert_eq!(editor.text(), "xfirst\nsecond");
        assert!(editor.redo());
        assert_eq!(editor.text(), "xyfirst\nsecond");
    }

    #[test]
    fn split_join_lines() {
        let mut b = Editor::from_text("foo", false);
        b.end(); b.newline(); b.insert('x');
        assert_eq!(b.text(), "foo\nx");
        b.backspace(); b.backspace();
        assert_eq!(b.text(), "foo");
    }
}
