//! Shared positions for the readable-function list and file explorer.
use super::*;
use chrome::{middle, ACCENT, FAINT, INK};

#[derive(Clone, Copy)]
pub(crate) struct Outline {
    pub frame: Rect,
    pub first: usize,
    pub rows: usize,
}
impl App {
    pub(crate) fn outline(&self, r: Rect) -> Option<Outline> {
        if self.ui.hide_outline
            || !self.generated_file
            || self.bin.is_none()
            || self.focus == Pane::Files
            || self.full.is_some()
            || self.explorer.view != ExplorerView::Directory
            || self.ui.readable.is_empty()
            || r.h < 15
            || r.w < 18
            || r.x < 66
        {
            return None;
        }
        let n = self.ui.readable.len();
        let rows = (r.h / 2).saturating_sub(1).min(n).min(18);
        let at = self.ui.readable.partition_point(|&i| i < self.func_index);
        let first = at.saturating_sub(rows / 2).min(n - rows);
        Some(Outline {
            frame: Rect { h: rows + 2, ..r },
            first,
            rows,
        })
    }
    pub(crate) fn files_area(&self, r: Rect) -> Rect {
        if let Some(o) = self.outline(r) {
            Rect {
                y: r.y + o.frame.h,
                h: r.h - o.frame.h,
                ..r
            }
        } else {
            r
        }
    }
    pub(crate) fn draw_outline(&self, s: &mut Screen, o: Outline) {
        let Some(bin) = self.bin.as_ref() else { return };
        let r = o.frame;
        let n = self.ui.readable.len();
        chrome::panel(
            s,
            r,
            false,
            if r.w >= 21 { "f Readable" } else { "Readable" },
            &n.to_string(),
            147,
        );
        for (row, &i) in self
            .ui
            .readable
            .iter()
            .skip(o.first)
            .take(o.rows)
            .enumerate()
        {
            let f = &bin.funcs[i];
            let line = r.y + 1 + row;
            let name = self.ui.labels.get(&f.address).cloned().or_else(||self
                .ui
                .aliases
                .get(&f.address)
                .map(|s| format!("~{s}")))
                .unwrap_or_else(|| f.name.clone());
            let current = i == self.func_index;
            if current {
                s.put(r.x + 1, line, "▎", chrome::MARKER, None, 1)
            }
            let mut size = r.w - 5;
            let addr = format!("{:x}", f.address);
            if r.w >= 28 && size >= addr.len() + 15 {
                size -= addr.len() + 2;
                s.put(
                    r.x + r.w - 2 - addr.len(),
                    line,
                    &addr,
                    if current { INK } else { FAINT },
                    None,
                    addr.len(),
                )
            }
            s.put(
                r.x + 3,
                line,
                &middle(&name, size),
                if current { ACCENT } else { 250 },
                None,
                size,
            );
            if current {
                s.strong(r.x + 3, line, size)
            }
        }
    }
    pub(crate) fn jump_readable(&mut self, step: isize) {
        let n = self.ui.readable.len();
        if self.bin.is_none() || n == 0 || !self.generated_file {
            self.status = "No readable functions in this buffer".into();
            return;
        }
        let k = if step > 0 {
            self.ui.readable.partition_point(|&i| i <= self.func_index) % n
        } else {
            (self.ui.readable.partition_point(|&i| i < self.func_index) + n - 1) % n
        };
        self.open_readable(k)
    }
    pub(crate) fn open_readable(&mut self, k: usize) {
        if self.asm.dirty {
            self.status = "Save assembly notes before changing functions".into();
            return;
        }
        let Some(&i) = self.ui.readable.get(k) else {
            return;
        };
        self.focus = Pane::Rust;
        self.func_index = i;
        if let Err(e) = self.reload_asm() {
            self.status = e.to_string();
            return;
        }
        self.ui.fold = None;
        if self.locate() {
            self.status = format!(
                "Readable function {} of {}   ·   , . to step",
                k + 1,
                self.ui.readable.len()
            );
        } else {
            self.focus = Pane::Assembly;
        }
        if self.full.is_some() {
            self.full = Some(self.focus)
        }
    }
    pub(crate) fn outline_click(&mut self, r: Rect, x: usize, y: usize, b: u16) -> bool {
        let Some(o) = self.outline(r) else {
            return false;
        };
        if y >= r.y + o.frame.h {
            return false;
        }
        match b {
            64 => self.jump_readable(-1),
            65 => self.jump_readable(1),
            0 if self.mode == Mode::Normal && y == r.y => {
                if let Err(e) = self.browse_functions() {
                    self.status = e.to_string()
                }
            }
            0 if self.mode == Mode::Normal
                && y > r.y
                && y <= r.y + o.rows
                && x > r.x
                && x < r.x + r.w - 1 =>
            {
                self.open_readable(o.first + y - r.y - 1)
            }
            _ => (),
        }
        true
    }
}
