//! Terminal-native interface. Keep chrome separate from source syntax.
use super::*;

pub fn tail(text: &str, width: usize) -> String {
    let n = text.chars().count();
    if n <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    format!("…{}", text.chars().skip(n - width + 1).collect::<String>())
}
pub fn gutter(lines: usize, width: usize, enabled: bool) -> usize {
    if !enabled || width <= 14 {
        return 0;
    }
    lines.to_string().len().max(3) + 2
}
fn keys(s: &mut Screen, y: usize, pairs: &[(&str, &str)]) {
    let mut x = 1;
    for &(k, label) in pairs {
        let n = k.chars().count();
        let m = label.chars().count();
        if x + n + 1 + m >= s.width {
            continue;
        }
        s.put(x, y, k, 231, None, n);
        s.put(x + n + 1, y, label, 249, None, m);
        x += n + m + 4;
    }
}
impl App {
    pub(super) fn banner(&self, s: &mut Screen) {
        let w = s.width;
        let meta = match self.bin.as_ref() {
            Some(b) => format!("{}  ·  {}", b.format, b.arch),
            None => "Text editor".to_owned(),
        };
        let path = self
            .bin
            .as_ref()
            .map(|b| &b.path)
            .unwrap_or(&self.rust_path);
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        s.put(1, 0, "EPOXITE", 231, None, 7);
        s.put(10, 0, "1.1a", 247, None, 4);
        let mut end = w - 1;
        if w > meta.chars().count() + 40 {
            end -= meta.chars().count();
            s.put(end, 0, &meta, 250, None, w - end);
            end -= 3;
        }
        let room = end.saturating_sub(16);
        s.put(16, 0, &tail(&file, room), 231, None, room);
    }
    pub(super) fn footer(&self, s: &mut Screen, mode: &str) {
        let w = s.width;
        let y = s.height - 3;
        let mark = if self.rust.dirty || self.asm.dirty {
            "  *"
        } else {
            ""
        };
        let pane = if self.bits && self.focus == Pane::Assembly {
            "BINARY"
        } else {
            self.focus.name()
        };
        let title = format!("{mode}  {pane}{mark}");
        s.put(
            1,
            y,
            &title,
            if self.mode == Mode::Write { 221 } else { 231 },
            None,
            w - 2,
        );
        let pos = match self.focus {
            Pane::Rust => format!(
                "{}Ln {}  Col {}  ·  {}%",
                if self.ui.marks.contains(&self.rust.row) {
                    "◆  "
                } else {
                    ""
                },
                self.rust.row + 1,
                self.rust.col + 1,
                (self.rust.row + 1) * 100 / self.rust.lines.len().max(1)
            ),
            Pane::Assembly if self.bits => {
                format!("Offset 0x{:08x}", self.byte_start + self.asm.row)
            }
            Pane::Assembly => format!("Ln {}  Col {}", self.asm.row + 1, self.asm.col + 1),
            Pane::Files => format!(
                "{} / {}",
                (self.explorer.selected + 1).min(self.explorer.items.len()),
                self.explorer.items.len()
            ),
        };
        let n = pos.chars().count();
        if w > n + title.len() + 4 {
            s.put(w - n - 1, y, &pos, 252, None, n)
        }
        if self.mode == Mode::Normal {
            let tabs = format!("{} tabs", self.ui.tabs.len() + 1);
            if w >= 72 && self.ui.tabs.len() > 0 {
                s.put(title.len() + 4, y, &tabs, 247, None, tabs.len())
            }
        }
        s.put(
            1,
            y + 1,
            &self.status,
            if self.status.contains("failed") {
                203
            } else {
                250
            },
            None,
            w - 2,
        );
        if self.mode == Mode::Normal {
            let common = [
                ("Ctrl+P", "commands"),
                ("Tab", "pane"),
                ("s", "save"),
                ("q", "quit"),
            ];
            let specific: &[(&str, &str)] = match self.focus {
                Pane::Rust => &[
                    ("w", "edit"),
                    ("/", "find"),
                    ("b", "mark"),
                    ("?", "help"),
                    ("Ctrl+G", "line"),
                ],
                Pane::Files => &[
                    ("Enter", "open"),
                    ("/", "filter"),
                    ("?", "contents"),
                    ("n", "new"),
                    ("t", "trash"),
                ],
                Pane::Assembly if self.bits => &[
                    ("v", "assembly"),
                    ("h/l", "function"),
                    ("Enter", "Rust"),
                    ("Home", "start"),
                ],
                Pane::Assembly => &[
                    ("v", "bytes"),
                    ("h/l", "function"),
                    ("Enter", "Rust"),
                    ("w", "notes"),
                ],
            };
            let mut list = vec![common[0], specific[0], common[2], common[3], common[1]];
            list.extend_from_slice(&specific[1..]);
            keys(s, y + 2, &list);
        }
        if self.mode == Mode::Write {
            keys(
                s,
                y + 2,
                &[
                    ("Esc", "normal"),
                    ("Enter", "newline"),
                    ("Ctrl+Z", "undo"),
                    ("Ctrl+Y", "redo"),
                ],
            )
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_names_keep_suffix() {
        assert_eq!(tail("/home/work/λ.rs", 5), "…λ.rs");
        assert_eq!(tail("abc", 0), "")
    }
    #[test]
    fn gutter_fits_stream() {
        assert_eq!(gutter(50046, 45, true), 7);
        assert_eq!(gutter(300, 45, true), 5);
        assert_eq!(gutter(300, 45, false), 0)
    }
}
