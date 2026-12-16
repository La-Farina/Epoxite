//! Keyboard and mouse share the same visible rows and scroll origin.
use super::*;
use chrome::{clip, keys, middle, tail, ACCENT, FAINT, INK, WARM};

struct Menu {
    rect: Rect,
    first: usize,
    rows: usize,
    start: usize,
    split: Option<usize>,
    left: usize,
    bottom: usize,
}

impl Desk {
    fn menu_rect(&self, w: usize, h: usize) -> Menu {
        let home = self.title == "Welcome";
        let dual = home && w >= 78 && h >= 17;
        let size = if dual {
            82
        } else if home {
            54
        } else if self.ask {
            68
        } else {
            78
        };
        let width = (if w > size + 4 {
            size
        } else if w >= 55 {
            w - 4
        } else {
            w
        })
        .min(w);
        let half = if dual { 36 } else { width };
        // At 80x24 keep all nine actions and the entire 11-row logo.
        // Drop the upper rule and bottom margin before hiding any actions.
        let tight = home && w >= chrome::LOGO_WIDTH && (24..27).contains(&h);
        let first = if self.ask || tight {
            3
        } else if h >= 12 {
            4
        } else {
            2
        };
        let footer = if h >= 12 && !tight { 3 } else { 2 };
        let count = if self.query.is_empty() || home {
            self.list.len()
        } else {
            self.matches().len()
        };
        let height = if self.ask {
            8.min(h)
        } else {
            (count.max(1) + first + footer)
                .clamp(8, if home { 17 } else { 24 })
                .min(h)
        };
        let x = (w - width) / 2;
        let y = if home {
            chrome::masthead_y(w, h, height)
        } else {
            (h - height) / 2
        };
        let rows = height.saturating_sub(first + footer).max(1);
        Menu {
            rect: Rect {
                x,
                y,
                w: width,
                h: height,
            },
            first: y + first,
            rows,
            start: self
                .pick
                .saturating_sub(rows / 2)
                .min(count.saturating_sub(rows)),
            split: dual.then_some(x + half),
            left: half.saturating_sub(4),
            bottom: y + height - 2 + usize::from(tight),
        }
    }
    pub(super) fn page_size(&self) -> usize {
        let (w, h) = term::dimensions();
        self.menu_rect(w, h).rows
    }
    pub(super) fn click_menu(&self, x: usize, y: usize) -> Option<usize> {
        let (w, h) = term::dimensions();
        let m = self.menu_rect(w, h);
        let left = m.rect.x + 1;
        if x < left
            || x >= m.split.unwrap_or(m.rect.x + m.rect.w - 1)
            || y < m.first
            || y >= m.first + m.rows
        {
            return None;
        }
        let k = m.start + y - m.first;
        (k < self.matches().len()).then_some(k)
    }
    pub(super) fn quick_recent(&self, x: usize, y: usize) -> Option<usize> {
        let (w, h) = term::dimensions();
        let m = self.menu_rect(w, h);
        if x <= m.split? || x >= m.rect.x + m.rect.w - 1 || y < m.first || y >= m.first + 8 {
            return None;
        }
        let k = (y - m.first) / 2;
        (k < self.recent_paths.len()).then_some(k)
    }
    fn recent_panel(&self, s: &mut Screen, m: &Menu, divide: usize) {
        let x = divide + 3;
        let w = m.rect.x + m.rect.w - x - 2;
        let top = m.first;
        for y in top - 1..m.bottom - 1 {
            s.put(divide, y, "│", chrome::RULE, None, 1)
        }
        if self.recent_paths.is_empty() {
            s.put(x, top - 1, "Quick keys", chrome::HEADING, None, w);
            s.strong(x, top - 1, 10);
            for (i, (k, v)) in [
                ("Ctrl+O", "Open a file"),
                ("1 2 3", "Focus a pane"),
                ("f", "Browse functions"),
                ("w", "Edit Rust"),
            ]
            .iter()
            .enumerate()
            {
                s.put(x, top + 2 * i + 1, k, ACCENT, None, 7);
                s.put(x + 8, top + 2 * i + 1, v, 252, None, w - 8);
            }
            return;
        }
        s.put(x, top - 1, "Recent files", chrome::HEADING, None, w);
        s.strong(x, top - 1, 12);
        for (i, path) in self.recent_paths.iter().take(4).enumerate() {
            let file = Path::new(path);
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let folder = file
                .parent()
                .unwrap_or(Path::new("."))
                .display()
                .to_string();
            let y = top + 2 * i;
            s.put(x, y, &(i + 1).to_string(), ACCENT, None, 1);
            s.strong(x, y, 1);
            s.put(x + 3, y, &middle(&name, w - 3), 252, None, w - 3);
            s.put(x + 3, y + 1, &tail(&folder, w - 3), 245, None, w - 3);
        }
    }
}
fn hint(action: &str) -> &'static str {
    match action {
        "Paste hex" => "Two digits per byte   00 00 01 0b c0 03 5f d6",
        "Paste bits" => "Eight bits per byte, in file order",
        "ARCH PATH" => "aarch64 ./sample.raw   or   x86_64 ./code.bin",
        "Open file" | "Open project" => "Enter a relative or absolute path",
        "Line or 0x address" => "Line 42 or address 0x400170",
        "Assembly% Explorer%" => "Two widths in percent, e.g. 30 20",
        "Replace: old => new" => "old text => new text",
        _ => "Type a value and press Enter",
    }
}
impl App {
    pub(crate) fn overlay(&self, s: &mut Screen, w: usize, h: usize) {
        let u = &self.ui;
        let home = u.title == "Welcome";
        let m = u.menu_rect(w, h);
        let r = m.rect;
        let x = r.x + 2;
        let y = r.y;
        let inner = r.w - 4;
        let caption = &u.title;
        // Give the popover a one-cell margin, preserving the workspace around it.
        s.fill(
            Rect {
                x: r.x.saturating_sub(1),
                y: r.y.saturating_sub(1),
                w: r.w + 2,
                h: r.h + 2,
            },
            None,
        );
        if home {
            chrome::masthead(s, y, crate::VERSION)
        } else {
            s.frame(r, caption, false);
            let len = caption.chars().count().min(r.w.saturating_sub(6));
            s.put(r.x + 3, y, caption, 147, None, len);
            s.strong(r.x + 3, y, len)
        }
        if u.ask {
            s.put(
                x,
                y + 2,
                &format!("› {}▏", tail(&u.query, inner - 3)),
                INK,
                None,
                inner,
            );
            s.put(x, y + 2, "›", chrome::MARKER, None, 1);
            s.put(x, y + 4, &clip(hint(&u.title), inner), FAINT, None, inner);
            keys(
                s,
                x,
                m.bottom,
                inner,
                &[("Enter", "Apply"), ("Esc", "Cancel")],
            );
            return;
        }
        let items = u.matches();
        let progress = if items.is_empty() {
            "0".into()
        } else {
            format!("{}/{}", u.pick + 1, items.len())
        };
        let room = inner.saturating_sub(progress.len() + 2);
        let search = if u.query.is_empty() {
            if u.title == "Commands" || home {
                "Type to filter actions"
            } else {
                "Type to filter"
            }
        } else {
            ""
        };
        s.put(x, y + 1, "/", chrome::MARKER, None, 1);
        if u.query.is_empty() {
            s.put(
                x + 2,
                y + 1,
                &clip(search, room.saturating_sub(2)),
                FAINT,
                None,
                room.saturating_sub(2),
            );
        } else {
            s.put(
                x + 2,
                y + 1,
                &format!("{}▏", tail(&u.query, room.saturating_sub(3))),
                INK,
                None,
                room.saturating_sub(2),
            )
        }
        s.put(
            x + inner - progress.len(),
            y + 1,
            &progress,
            WARM,
            None,
            progress.len(),
        );
        let headings = m.first >= y + 3;
        if m.first == y + 4 {
            s.put(x, y + 2, &"─".repeat(inner), chrome::RULE, None, inner);
        }
        if headings {
            let sub = match u.title.as_str() {
                "Welcome" => "Start",
                "Commands" => "Actions",
                "Keyboard shortcuts" => "Key          Action",
                "Recent files" | "Tabs" => "Path",
                "Recovery details" => "Coverage report",
                _ => "Results",
            };
            s.put(x, m.first - 1, sub, chrome::HEADING, None, m.left);
            if home {
                s.strong(x, m.first - 1, sub.len())
            }
        }
        if let Some(split) = m.split {
            u.recent_panel(s, &m, split)
        }
        if items.is_empty() {
            let msg = if !u.query.is_empty() {
                "No matches"
            } else if u.title == "Recent files" {
                "No recent files yet"
            } else {
                "Nothing here yet"
            };
            s.put(x, m.first, msg, FAINT, None, m.left);
        }
        for (k, &i) in items.iter().enumerate().skip(m.start).take(m.rows) {
            let at = m.first + k - m.start;
            let selected = k == u.pick;
            let fg = if selected { ACCENT } else { 252 };
            let text = &u.list[i];
            if selected {
                s.put(x, at, "▎", chrome::MARKER, None, 1)
            }
            let space = m.left - 2;
            if home || u.title == "Commands" {
                let (action, hotkey) = text.split_once("   ").unwrap_or((text, ""));
                if !hotkey.is_empty() && hotkey.len() + action.len() + 2 <= space {
                    s.put(
                        x + m.left - hotkey.len(),
                        at,
                        hotkey,
                        if selected { WARM } else { FAINT },
                        None,
                        hotkey.len(),
                    )
                }
                s.put(x + 2, at, &clip(action, space), fg, None, space);
                if selected {
                    s.strong(x + 2, at, space)
                }
            } else if u.title == "Keyboard shortcuts" {
                let (key, label) = text.split_once("  ").unwrap_or((text, ""));
                let at_label = key.len().max(11) + 2;
                s.put(
                    x,
                    at,
                    key,
                    if selected { WARM } else { ACCENT },
                    None,
                    m.left,
                );
                let len = m.left.saturating_sub(at_label);
                s.put(x + at_label, at, &clip(label.trim(), len), fg, None, len);
            } else {
                let value = if matches!(u.title.as_str(), "Recent files" | "Tabs") {
                    tail(text, space)
                } else {
                    clip(text, space)
                };
                s.put(x + 2, at, &value, fg, None, space);
            }
        }
        if headings {
            s.put(x, m.bottom - 1, &"─".repeat(inner), chrome::RULE, None, inner)
        }
        if inner < 37 {
            s.put(x, m.bottom, "↑↓ Move  Enter  Esc", ACCENT, None, inner)
        } else {
            let mut labels = vec![
                ("↑↓", "Move"),
                ("Enter", "Select"),
                ("Esc", if home { "Workspace" } else { "Back" }),
            ];
            if home && m.split.is_some() && !u.recent_paths.is_empty() {
                labels.push(("1–4", "Recent"))
            }
            if home {
                labels.push(("q", "Quit"))
            } else {
                labels.push(("PgUp/Dn", "Page"))
            }
            keys(s, x, m.bottom, inner, &labels);
        }
    }
}
