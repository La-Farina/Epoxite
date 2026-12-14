//! A second projection of the byte cursor. Only read enough bytes for the viewport.
use super::*;
use chrome::{ACCENT, FAINT, INK, WARM};
#[derive(Clone, Copy)]
struct Grid {
    left: usize,
    top: usize,
    cols: usize,
    rows: usize,
    first: usize,
    ascii: bool,
}
impl Grid {
    fn new(frame: Rect, cursor: usize, origin: usize) -> Self {
        let width = frame.w.saturating_sub(4);
        let cols = if width >= 58 {
            16
        } else if width >= 34 {
            8
        } else {
            4
        };
        let ascii = width >= 11 + 4 * cols;
        let rows = chrome::body(frame).h;
        let first_row = origin / cols;
        let at = cursor / cols;
        let first = first_row.min(at).max((at + 1).saturating_sub(rows)) * cols;
        Self {
            left: frame.x + 2,
            top: frame.y + 2,
            cols,
            first,
            rows,
            ascii,
        }
    }
    fn hex(&self, c: usize) -> usize {
        self.left + 10 + c * 3
    }
    fn text(&self, c: usize) -> usize {
        self.left + 11 + 3 * self.cols + c
    }
    fn hit(&self, x: usize, y: usize) -> Option<usize> {
        if y < self.top || y >= self.top + self.rows {
            return None;
        }
        let c = if self.ascii && x >= self.text(0) {
            x - self.text(0)
        } else {
            let dx = x.checked_sub(self.hex(0))?;
            if dx % 3 == 2 {
                return None;
            }
            dx / 3
        };
        if c >= self.cols {
            return None;
        }
        Some(self.first + (y - self.top) * self.cols + c)
    }
}
impl App {
    fn grid_for(&self, frame: Rect) -> Grid {
        let cursor = self.byte_start + self.asm.row;
        let origin = self
            .bin
            .as_ref()
            .and_then(|b| b.funcs.get(self.func_index))
            .map_or(cursor, |f| f.offset);
        Grid::new(frame, cursor, self.ui.grid_top.unwrap_or(origin))
    }
    pub(crate) fn toggle_grid(&mut self) -> io::Result<()> {
        if self.bin.is_none() {
            return Err(io::Error::other("Open a binary first"));
        }
        if self.asm.dirty {
            return Err(io::Error::other("Save assembly notes first"));
        }
        if !self.bits {
            self.flip_view()?;
            self.ui.grid = true
        } else {
            self.ui.grid = !self.ui.grid
        }
        self.focus = Pane::Assembly;
        if self.full.is_some() {
            self.full = Some(Pane::Assembly)
        }
        self.status = if self.ui.grid {
            "Hex grid   ·   x for individual bits"
        } else {
            "Binary   ·   x for hex grid"
        }
        .into();
        Ok(())
    }
    pub(crate) fn grid_key(&mut self, key: Key) -> bool {
        let (w, h) = term::dimensions();
        let Some((_, frame)) = self.panes(w, h).into_iter().find(|p| p.0 == Pane::Assembly) else {
            return false;
        };
        let g = self.grid_for(frame);
        let step = g.cols as isize;
        let by = match key {
            Key::Left => -1,
            Key::Right => 1,
            Key::Up | Key::Ch('k') => -step,
            Key::Down | Key::Ch('j') => step,
            Key::PageUp => -step * g.rows as isize,
            Key::PageDown => step * g.rows as isize,
            _ => return false,
        };
        self.step_bytes(by);
        true
    }
    pub(crate) fn grid_click(&mut self, frame: Rect, b: u16, x: usize, y: usize) {
        let g = self.grid_for(frame);
        self.focus = Pane::Assembly;
        self.mode = Mode::Normal;
        self.ui.drag = None;
        if b == 64 || b == 65 {
            self.step_bytes(g.cols as isize * if b == 64 { -3 } else { 3 });
        } else if b == 0 {
            if let Some(at) = g
                .hit(x, y)
                .filter(|&p| self.bin.as_ref().is_some_and(|b| p < b.data.len()))
            {
                self.bytes_at(at)
            }
        }
    }
    pub(crate) fn draw_grid(&mut self, s: &mut Screen, frame: Rect) {
        let Some(b) = &self.bin else { return };
        let g = self.grid_for(frame);
        let cursor = self.byte_start + self.asm.row;
        self.ui.grid_top = Some(g.first);
        let sy = g.top - 1;
        s.put(g.left, sy, "Offset", FAINT, None, 8);
        for col in 0..g.cols {
            s.put(
                g.hex(col),
                sy,
                &format!("{col:02X}"),
                if cursor % g.cols == col {
                    ACCENT
                } else {
                    FAINT
                },
                None,
                2,
            )
        }
        if g.ascii {
            s.put(
                g.text(0),
                sy,
                if g.cols == 4 { "Text" } else { "ASCII" },
                FAINT,
                None,
                g.cols,
            )
        }
        let func = b.funcs.get(self.func_index);
        for row in 0..g.rows {
            let at = g.first + g.cols * row;
            if at >= b.data.len() {
                break;
            }
            let y = g.top + row;
            let current = (at..at + g.cols).contains(&cursor);
            s.put(
                g.left,
                y,
                &format!("{at:08x}"),
                if current { ACCENT } else { FAINT },
                None,
                8,
            );
            if current {
                s.put(g.left - 1, y, "›", ACCENT, None, 1)
            }
            for (c, &byte) in b.data[at..].iter().take(g.cols).enumerate() {
                let k = at + c;
                let here = k == cursor;
                let inside = func.is_some_and(|f| k >= f.offset && k - f.offset < f.size);
                let color = if here {
                    232
                } else if inside {
                    INK
                } else if byte == 0 {
                    244
                } else {
                    249
                };
                let bg = if here { Some(WARM) } else { None };
                s.put(g.hex(c), y, &format!("{byte:02X}"), color, bg, 2);
                if g.ascii {
                    let ch = if byte.is_ascii_graphic() {
                        byte as char
                    } else {
                        '·'
                    };
                    s.put(
                        g.text(c),
                        y,
                        &ch.to_string(),
                        if here {
                            232
                        } else if byte.is_ascii_graphic() {
                            ACCENT
                        } else {
                            FAINT
                        },
                        bg,
                        1,
                    );
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_hex_and_ascii_position_points_to_the_same_byte() {
        for w in 26..160 {
            let r = Rect {
                x: 0,
                y: 1,
                w,
                h: 20,
            };
            for at in [0, 5, 333, 10_000] {
                let g = Grid::new(r, at, 320);
                assert!(at >= g.first && at < g.first + g.cols * g.rows);
                for i in 0..g.cols {
                    assert!(g.hex(i) + 1 < r.w - 1);
                    assert_eq!(g.hit(g.hex(i) + 1, g.top + 1), Some(g.first + g.cols + i));
                    assert_eq!(g.hit(g.hex(i) + 2, g.top), None);
                    if g.ascii {
                        assert!(g.text(i) < r.w - 1);
                        assert_eq!(g.hit(g.text(i), g.top), Some(g.first + i))
                    }
                }
            }
        }
    }
}
