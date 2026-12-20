//! Geometry is shared by the renderer and mouse hit testing.
use super::*;

pub const INK: u8 = 231;
pub const FAINT: u8 = 245;
pub const ACCENT: u8 = 121;
pub const WARM: u8 = 221;
pub const HEADING: u8 = 147;
pub const MARKER: u8 = 203;
pub const RULE: u8 = 250;
pub fn range_count(n: usize) -> String {
    if n == 1 {
        "1 range".to_string()
    } else {
        format!("{n} ranges")
    }
}
pub fn tail(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.into();
    }
    if width == 0 {
        return String::new();
    }
    format!(
        "…{}",
        text.chars().skip(count - width + 1).collect::<String>()
    )
}
pub fn clip(s: &str, w: usize) -> String {
    if w == 0 {
        return String::new();
    }
    if s.chars().nth(w).is_none() {
        return s.into();
    }
    format!("{}…", s.chars().take(w - 1).collect::<String>())
}
pub fn middle(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w || w < 8 {
        return clip(s, w);
    }
    let end = (w / 3).clamp(4, 12);
    format!(
        "{}…{}",
        s.chars().take(w - 1 - end).collect::<String>(),
        s.chars().skip(n - end).collect::<String>()
    )
}
pub fn gutter(lines: usize, width: usize, enabled: bool) -> usize {
    if !enabled || width <= 14 {
        0
    } else {
        lines.to_string().len().max(3) + 2
    }
}
// Short footer groups use the same two-column gaps as the picker.
// Count cells, not UTF-8 bytes, for keys such as ↑↓.
pub fn hint_width(pairs: &[(&str, &str)]) -> usize {
    let labels: usize = pairs.iter().map(|(key, text)| {
        key.chars().count() + 1 + text.chars().count()
    }).sum();
    labels + 2 * pairs.len().saturating_sub(1)
}
pub fn keys(s: &mut Screen, x: usize, y: usize, limit: usize, pairs: &[(&str, &str)]) {
    let mut at = x;
    for &(k, label) in pairs {
        let n = k.chars().count();
        let m = label.chars().count();
        if at + n + 1 + m > x + limit {
            continue;
        }
        let key = match k {
            "q" | "d" | "y" | "/" => MARKER,
            "Esc" => HEADING,
            _ => ACCENT,
        };
        s.put(at, y, k, key, None, n);
        s.strong(at, y, n);
        s.put(at + n + 1, y, label, 247, None, m);
        at += n + m + if limit > 90 { 4 } else { 3 };
    }
}
pub fn rects(
    w: usize,
    h: usize,
    focus: Pane,
    full: Option<Pane>,
    binary: bool,
    left: usize,
    right: usize,
) -> Vec<(Pane, Rect)> {
    if w < 30 || h < 8 {
        return vec![];
    }
    let area = |x, width| Rect {
        x,
        y: 1,
        w: width,
        h: h - 3,
    };
    if let Some(pane) = full {
        return vec![(pane, area(0, w))];
    }
    if w < 62 || h < 10 {
        return vec![(focus, area(0, w))];
    }
    let gap = 0;
    if (!binary && focus != Pane::Assembly) || (w < 90 && focus == Pane::Files) {
        let side = (w * right / 100).clamp(20, w - 40);
        return vec![
            (Pane::Rust, area(0, w - side - gap)),
            (Pane::Files, area(w - side, side)),
        ];
    }
    if w < 90 {
        return vec![
            (Pane::Assembly, area(0, 26)),
            (Pane::Rust, area(26, w - 26)),
        ];
    }
    let side = (w * right / 100).clamp(18, w - 26 - 44 - 2 * gap);
    let code = (w * left / 100).clamp(26, w - side - 44 - 2 * gap);
    vec![
        (Pane::Assembly, area(0, code)),
        (Pane::Rust, area(code + gap, w - code - side - 2 * gap)),
        (Pane::Files, area(w - side, side)),
    ]
}
pub fn body(r: Rect) -> Rect {
    Rect {
        x: r.x + 1,
        y: r.y + 2,
        w: r.w.saturating_sub(2),
        h: r.h.saturating_sub(2),
    }
}
pub fn line_at(e: &Editor, offset: usize, fold: Option<(usize, usize)>) -> usize {
    let n = e.scroll + offset;
    match fold {
        Some((a, b)) if e.scroll <= a && n > a => n + b - a,
        _ => n,
    }
}
#[derive(Default)]
pub(super) struct Summary {
    rows: std::collections::BTreeMap<u64, (&'static str, String, String)>,
    counts: [usize; 4],
}
impl Summary {
    pub fn parse(tsv: &str) -> Self {
        let mut out = Self::default();
        for row in tsv.lines() {
            let mut fields = row.split('\t');
            let Some(addr) = fields
                .next()
                .and_then(|s| s.strip_prefix("0x"))
                .and_then(|s| u64::from_str_radix(s, 16).ok())
            else {
                continue;
            };
            let Some(kind) = fields.nth(1) else { continue };
            let types = ["readable", "register", "partial", "skipped"];
            let Some(k) = types.iter().position(|v| *v == kind) else {
                continue;
            };
            let why = fields.next().unwrap_or("");
            let role = fields.next().unwrap_or("");
            out.rows.insert(addr, (types[k], why.into(), role.into()));
            out.counts[k] += 1;
        }
        out
    }
    pub fn get(&self, addr: u64) -> (&str, &str, &str) {
        self.rows
            .get(&addr)
            .map(|(k, why, role)| (*k, why.as_str(), role.as_str()))
            .unwrap_or(("unknown", "", ""))
    }
    pub fn label(&self) -> String {
        let [a, b, c, d] = self.counts;
        if self.rows.is_empty() {
            return "No coverage data".to_string();
        }
        if b + c + d == 0 {
            return format!("All {a} readable");
        }
        format!("{a} readable   {b} register   {c} partial   {d} skipped")
    }
}
pub fn status_color(kind: &str) -> u8 {
    match kind {
        "readable" => ACCENT,
        "register" => 183,
        "partial" => WARM,
        "skipped" => 203,
        _ => FAINT,
    }
}
fn short_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}
impl App {
    fn statusline(&self, s: &mut Screen) {
        let w = s.width;
        let y = s.height - 2;
        let (mode, tint) = match self.mode {
            Mode::Write => ("INSERT", 116),
            Mode::ConfirmDelete | Mode::ConfirmQuit => ("CONFIRM", 203),
            Mode::Prompt(Prompt::CodeSearch | Prompt::FileSearch | Prompt::ContentSearch) => {
                ("SEARCH", 221)
            }
            Mode::Prompt(_) => ("PROMPT", 183),
            _ => ("NORMAL", ACCENT),
        };
        s.fill(Rect { x: 0, y, w, h: 1 }, Some(235));
        let badge = if w >= 56 {
            format!("  {mode}  ")
        } else {
            format!(" {mode} ")
        };
        s.put(0, y, &badge, 232, Some(tint), badge.len());
        s.strong(0, y, badge.len());
        let mut x = badge.len() + 1;
        let (name, dirty, kind, position, percent) = match self.focus {
            Pane::Rust => {
                let ty = if self.generated_file
                    || self.rust_path.extension().is_some_and(|p| p == "rs")
                {
                    "rust"
                } else {
                    "text"
                };
                let row = self.rust.row + 1;
                let end = self.rust.lines.len().max(1);
                (
                    short_name(&self.rust_path),
                    self.rust.dirty,
                    ty,
                    format!("{}:{}", row, self.rust.col + 1),
                    if row == 1 {
                        "Top".into()
                    } else if row == end {
                        "Bot".into()
                    } else {
                        format!("{}%", row * 100 / end)
                    },
                )
            }
            Pane::Assembly => {
                let name = self
                    .bin
                    .as_ref()
                    .map(|b| short_name(&b.path))
                    .unwrap_or_else(|| "Assembly".into());
                let kind = if self.bits && self.ui.grid {
                    "hex"
                } else if self.bits {
                    "bytes"
                } else {
                    "asm"
                };
                let at = if self.bits {
                    format!("0x{:x}", self.byte_start + self.asm.row)
                } else {
                    format!("{}:{}", self.asm.row + 1, self.asm.col + 1)
                };
                (name, self.asm.dirty, kind, at, String::new())
            }
            Pane::Files => (
                short_name(&self.explorer.dir),
                false,
                "files",
                format!(
                    "{}/{}",
                    (self.explorer.selected + 1).min(self.explorer.items.len()),
                    self.explorer.items.len()
                ),
                String::new(),
            ),
        };
        let pos = format!(" {position} ");
        let mut right = w - pos.len().min(w.saturating_sub(x + 7));
        s.put(right, y, &pos, 232, Some(tint), w - right);
        s.strong(right, y, w - right);
        if w >= 50 && !percent.is_empty() {
            let pct = format!("  {percent}  ");
            right -= pct.len();
            s.put(right, y, &pct, INK, Some(237), pct.len())
        }
        if self.bin.as_ref().is_some_and(|b| b.truncated) {
            let t = if right >= x + 18 {
                " TRUNCATED "
            } else {
                " ! "
            };
            right = right.saturating_sub(t.len());
            s.put(right, y, t, 232, Some(203), t.len());
        }
        let mut add = |value: &str, fg: u8| {
            let len = value.chars().count();
            if right >= x + len + 20 && !value.is_empty() {
                right -= len + 3;
                s.put(right + 1, y, value, fg, Some(235), len)
            }
        };
        add(kind, if kind == "rust" { 180 } else { 116 });
        if let Some(b) = &self.bin {
            if w >= 70 {
                add(&b.arch, 250);
                add(&b.format, 250)
            }
        } else if self.focus == Pane::Rust {
            add("utf-8", 250)
        }

        if !self.ui.tabs.is_empty() {
            add(&format!("{} tabs", self.ui.tabs.len() + 1), 147)
        }
        let changed = if dirty { " [+]" } else { "" };
        let space = right.saturating_sub(x + changed.len() + 1);
        let file = middle(&name, space);
        let len = file.chars().count();
        s.put(x, y, &file, INK, Some(235), len);
        x += len;
        s.put(x, y, changed, WARM, Some(235), changed.len());
        x += changed.len();
        if self.focus == Pane::Rust && self.ui.marks.contains(&self.rust.row) && x + 4 < right {
            s.put(x + 1, y, "◆", WARM, Some(235), 1);
            x += 2;
        }
        if self.full.is_some() && x + 13 < right {
            s.put(x + 2, y, "[full]", 147, Some(235), 6);
        }
    }
    fn footer(&self, s: &mut Screen) {
        let (w, y) = (s.width, s.height - 1);
        let room = w - 2;
        self.statusline(s);
        if self.mode == Mode::ConfirmQuit || self.mode == Mode::ConfirmDelete {
            let delete = self.mode == Mode::ConfirmDelete;
            let message = if delete {
                let path = self
                    .deletion
                    .as_ref()
                    .map(|d| d.path.display().to_string())
                    .unwrap_or_default();
                format!("Delete forever?  {}", tail(&path, w.saturating_sub(44)))
            } else if self.rust.dirty || self.asm.dirty {
                "Quit with unsaved changes?".into()
            } else {
                "Quit Epoxite?".into()
            };
            let hints: &[(&str, &str)] = match (delete, w) {
                (true, ..=55) => &[("y", "Yes"), ("Esc", "No")],
                (true, _) => &[("y", "delete"), ("Esc", "cancel")],
                (_, ..=55) => &[("s", "Save"), ("d", "Drop"), ("Esc", "No")],
                (_, 56..=77) => &[("s", "save"), ("d", "drop"), ("Esc", "back")],
                _ => &[("s", "save & quit"), ("d", "discard"), ("Esc", "cancel")],
            };
            let width = hint_width(hints);
            let tint = if delete { MARKER } else { WARM };
            if w < 56 {
                let question = if delete { "Delete?" } else { "Quit?" };
                s.put(1, y, question, tint, None, 7);
                keys(s, 9, y, width.min(w.saturating_sub(9)), hints);
            } else {
                let n = room.saturating_sub(width + 2);
                s.put(1, y, &clip(&message, n), tint, None, n);
                keys(s, w - width - 1, y, width, hints);
            }
            return;
        }
        if self.mode == Mode::Prompt(Prompt::CodeSearch) && self.focus == Pane::Rust {
            self.find_bar(s);
            return;
        }
        if let Mode::Prompt(p) = self.mode {
            let label = match p {
                Prompt::CodeSearch => "/",
                Prompt::FileSearch => "File filter /",
                Prompt::ContentSearch => "Find in files /",
                Prompt::NewFile => "New file",
                Prompt::NewFolder => "New folder",
            };
            let n = room.saturating_sub(label.len() + 1);
            s.put(1, y, label, ACCENT, None, room);
            s.put(
                2 + label.len(),
                y,
                &format!("{}▏", tail(&self.prompt, n.saturating_sub(1))),
                INK,
                None,
                n,
            );
            return;
        }
        let write = self.mode == Mode::Write;
        let mut end = w - 1;
        let hints: &[(&str, &str)] = if write {
            &[("Esc", "Normal")]
        } else if self.ui.search.active() && self.focus == Pane::Rust {
            &[("n/N", "Next/prev"), ("Esc", "Clear")]
        } else if self.full.is_some() {
            &[("Esc", "Restore")]
        } else if self.focus == Pane::Files {
            &[("Enter", "Open"), ("/", "Filter")]
        } else if w >= 88 {
            &[("Ctrl+P", "Commands"), ("?", "Help")]
        } else {
            &[("?", "Help")]
        };
        let width = hint_width(hints);
        let info = if write {
            "-- INSERT --"
        } else if self.status.is_empty() {
            " "
        } else {
            self.status.as_str()
        };
        let warning = info.contains("failed")
            || info.contains("error")
            || info.contains("No match")
            || info.contains("not found")
            || info.contains("Save ");
        if w > width + 23 && (!warning || info.chars().count() + width + 5 < w) {
            end -= width;
            keys(s, end, y, width, hints);
            end -= 3;
        }
        let room = end.saturating_sub(1);
        if self.bin.is_some()
            && !write
            && !self.ui.stats.rows.is_empty()
            && info == self.ui.stats.label()
            && !info.starts_with("All ")
        {
            let mut at = 1;
            for (&n, label) in self
                .ui
                .stats
                .counts
                .iter()
                .zip(["readable", "register", "partial", "skipped"])
            {
                if n == 0 {
                    continue;
                }
                let text = format!("{n} {label}");
                if at + text.len() > end {
                    if at < end {
                        s.put(at, y, "…", FAINT, None, 1)
                    }
                    break;
                }
                s.put(
                    at,
                    y,
                    &n.to_string(),
                    status_color(label),
                    None,
                    n.to_string().len(),
                );
                s.put(
                    at + n.to_string().len() + 1,
                    y,
                    label,
                    247,
                    None,
                    label.len(),
                );
                at += text.len() + 3;
            }
        } else {
            s.put(
                1,
                y,
                &clip(info, room),
                if warning {
                    203
                } else if write {
                    116
                } else {
                    249
                },
                None,
                room,
            )
        }
    }
}
pub(crate) fn panel(s: &mut Screen, r: Rect, active: bool, caption: &str, tag: &str, tag_fg: u8) {
    let top = r.y.saturating_sub(1);
    let p = r.x + 2;
    let room = r.w.saturating_sub(4);
    let len = caption.chars().count().min(room);
    let color = if active { ACCENT } else { 250 };
    let text = middle(caption, room);
    s.put(p, top, &text, color, None, len);
    s.strong(p, top, len);
    if room > len + 4 && !tag.is_empty() {
        let label = middle(tag, room - len - 2);
        let width = label.chars().count();
        let start = p + room - width;
        s.put(start, top, &label, tag_fg, None, width);
    }
    s.put(r.x, r.y, &"─".repeat(r.w), INK, None, r.w);
    if active {
        s.put(r.x + 1, r.y, &"━".repeat(len + 2), ACCENT, None, r.w - 2);
    }
}
impl App {
    pub(super) fn panes(&self, w: usize, h: usize) -> Vec<(Pane, Rect)> {
        rects(
            w,
            h,
            self.focus,
            self.full,
            self.bin.is_some(),
            self.ui.left,
            self.ui.right,
        )
    }
    fn separators(&self, s: &mut Screen) {
        let panes = self.panes(s.width, s.height);
        for (pane, r) in panes.into_iter().skip(1) {
            let x = r.x;
            let secondary = (pane == Pane::Files)
                .then(|| self.files_area(r).y)
                .filter(|&y| y != r.y);
            for y in 0..s.height - 2 {
                let c = if y == r.y {
                    "┼"
                } else if Some(y) == secondary {
                    "├"
                } else {
                    "│"
                };
                s.put(x, y, c, INK, None, 1)
            }
        }
    }
    pub(super) fn canvas(&mut self, w: usize, h: usize) -> Screen {
        let mut s = Screen::new(w, h);
        if w < 30 || h < 8 {
            s.put(0, 0, "Resize to 30 × 8", INK, None, w);
            s.put(0, 1, "or larger", INK, None, w);
            return s;
        }
        if self.ui.title == "Functions" && self.bin.is_some() {
            self.draw_browser(&mut s);
            s.theme(&self.ui.theme, self.ui.accent);
            return s;
        }
        if self.ui.title != "Welcome"
            && !self.ui.from_home
            && (self.ui.title.is_empty() || (w >= 106 && h >= 27))
        {
            for (p, r) in self.panes(w, h) {
                self.draw_pane(&mut s, p, r)
            }
            self.separators(&mut s);
            self.footer(&mut s);
        }
        if !self.ui.title.is_empty() {
            s.dim();
            self.overlay(&mut s, w, h)
        }
        s.theme(&self.ui.theme, self.ui.accent);
        s
    }
    pub(super) fn draw(&mut self, renderer: &mut Renderer) -> io::Result<()> {
        let (w, h) = term::dimensions();
        renderer.draw(self.canvas(w, h))
    }
    fn draw_pane(&mut self, s: &mut Screen, pane: Pane, r: Rect) {
        let r = if pane == Pane::Files {
            if let Some(o) = self.outline(r) {
                self.draw_outline(s, o)
            }
            self.files_area(r)
        } else {
            r
        };
        let active = pane == self.focus;
        let rect = body(r);
        let (x, y, w) = (r.x + 2, r.y + 1, r.w - 4);
        let f = self.bin.as_ref().and_then(|b| b.funcs.get(self.func_index));
        match pane {
            Pane::Assembly => {
                let counter = self
                    .bin
                    .as_ref()
                    .map(|b| {
                        let file = short_name(&b.path);
                        let count = b.funcs.len();
                        let i = (self.func_index + 1).min(count);
                        let pos = format!("{i}/{count}");
                        let dirty = if self.asm.dirty { "[+] " } else { "" };
                        if w >= pos.len() + dirty.len() + 21 {
                            format!("{file}   {dirty}{pos}")
                        } else {
                            format!("{dirty}{pos}")
                        }
                    })
                    .unwrap_or_default();
                panel(
                    s,
                    r,
                    active,
                    if self.bits && self.ui.grid {
                        "1 Hex"
                    } else if self.bits {
                        "1 Binary"
                    } else {
                        "1 ASM"
                    },
                    &counter,
                    if self.asm.dirty { WARM } else { 249 },
                );
                if self.bits && self.ui.grid {
                    self.draw_grid(s, r);
                    return;
                }
                if self.bits {
                    s.put(x, y, "Offset    Bits     Hex", FAINT, None, w);
                    if w >= 30 {
                        s.put(x + 25, y, "ASCII", FAINT, None, w - 25);
                    }
                } else if let Some(f) = f {
                    s.put(
                        x,
                        y,
                        &clip(&format!("{}   0x{:x}", f.name, f.address), w),
                        WARM,
                        None,
                        w,
                    );
                } else {
                    s.put(x, y, "No binary loaded", FAINT, None, w);
                    s.put(x, y + 2, "Ctrl+O  Open file", ACCENT, None, w);
                    return;
                }
                rows::draw_editor(
                    s,
                    &mut self.asm,
                    rect,
                    active,
                    self.mode == Mode::Write,
                    false,
                    self.bits,
                    None,
                    &[],
                    false,
                );
            }
            Pane::Rust => {
                let file = self
                    .rust_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let dirty = if self.rust.dirty { " [+]" } else { "" };
                let title = if self.generated_file
                    || self.rust_path.extension().is_some_and(|v| v == "rs")
                {
                    "2 Rust"
                } else {
                    "2 Text"
                };
                let size = r.w.saturating_sub(title.len() + 10 + dirty.len());
                panel(
                    s,
                    r,
                    active,
                    title,
                    &format!("{}{dirty}", middle(&file, size)),
                    if self.rust.dirty { WARM } else { 249 },
                );
                if let Some(f) = f.filter(|_| self.generated_file) {
                    let (kind, _, _) = self.ui.stats.get(f.address);
                    let suffix = if w > kind.len() + 19 {
                        format!("0x{:x}   {}", f.address, kind)
                    } else {
                        kind.into()
                    };
                    let n = suffix.len().min(w);
                    s.put(x + w - n, y, &suffix, FAINT, None, n);
                    if kind.len() <= w {
                        s.put(
                            x + w - kind.len(),
                            y,
                            kind,
                            status_color(kind),
                            None,
                            kind.len(),
                        )
                    }
                    let space = w.saturating_sub(n + 2);
                    let label = if kind == "skipped" {
                        "No match · editor unchanged".into()
                    } else if let Some(label)=self.ui.labels.get(&f.address) { label.clone()
                    } else if let Some(label) = self.ui.aliases.get(&f.address) {
                        format!("~{label}")
                    } else {
                        f.name.clone()
                    };
                    s.put(
                        x,
                        y,
                        &middle(&label, space),
                        if kind == "skipped" { 203 } else { 147 },
                        None,
                        space,
                    )
                } else {
                    let path = self
                        .rust_path
                        .parent()
                        .unwrap_or(Path::new("."))
                        .display()
                        .to_string();
                    s.put(x, y, &tail(&path, w), FAINT, None, w);
                }
                self.ui.rust_rows = rows::draw_editor(
                    s,
                    &mut self.rust,
                    rect,
                    active,
                    self.mode == Mode::Write,
                    true,
                    self.ui.numbers,
                    self.ui.fold,
                    &self.ui.marks,
                    self.ui.wrap,
                );
                self.highlight_find(s, rect);
            }
            Pane::Files => {
                let title = match self.explorer.view {
                    ExplorerView::Directory => "3 Files",
                    ExplorerView::Trash => "3 Trash",
                    ExplorerView::Contents => "3 Results",
                };
                let e = &mut self.explorer;
                panel(s, r, active, title, "", INK);
                let path = if e.view == ExplorerView::Trash {
                    "Trash".into()
                } else if e.view == ExplorerView::Directory && !e.filter.is_empty() {
                    format!("/ {}", e.filter)
                } else {
                    e.dir
                        .file_name()
                        .map(|v| format!("{}/", v.to_string_lossy()))
                        .unwrap_or_else(|| "/".into())
                };
                s.put(x, y, &middle(&path, w), 111, None, w);
                let usable = rect.h;
                e.scroll = e
                    .scroll
                    .min(e.selected)
                    .min(e.items.len().saturating_sub(usable));
                if e.selected >= e.scroll + usable {
                    e.scroll = e.selected + 1 - usable
                }
                if e.items.is_empty() {
                    s.put(x, y + 1, "No entries", FAINT, None, w);
                }
                for (offset, item) in e.items.iter().skip(e.scroll).take(usable).enumerate() {
                    let picked = active && e.selected == e.scroll + offset;
                    let current = self.bin.as_ref().is_some_and(|b| b.path == item.path)
                        || item.path == self.rust_path;
                    let marker = if picked {
                        "›"
                    } else if current {
                        "●"
                    } else if item.name == ".." {
                        "↑"
                    } else if item.is_dir {
                        "▸"
                    } else {
                        " "
                    };
                    let fg = if picked {
                        ACCENT
                    } else if current {
                        INK
                    } else if item.is_dir {
                        111
                    } else {
                        252
                    };
                    let text = if item.name == ".." {
                        "../".into()
                    } else if item.is_dir {
                        format!("{}/", item.name)
                    } else {
                        item.name.clone()
                    };
                    let py = rect.y + offset;
                    if picked || current || item.is_dir || item.name == ".." {
                        s.put(
                            rect.x + 1,
                            py,
                            marker,
                            if picked { MARKER } else if current { ACCENT } else { fg },
                            None,
                            1,
                        );
                    } else {
                        s.put(
                            rect.x + 1,
                            py,
                            if e.scroll + offset + 1 >= e.items.len() {
                                "└"
                            } else {
                                "│"
                            },
                            242,
                            None,
                            1,
                        )
                    }
                    let file_color = if picked {
                        ACCENT
                    } else if current {
                        INK
                    } else if item.is_dir {
                        111
                    } else if item.name.ends_with(".rs") {
                        215
                    } else {
                        250
                    };
                    s.put(
                        rect.x + 3,
                        py,
                        &middle(&text, w - 1),
                        file_color,
                        None,
                        w - 1,
                    );
                    if current || picked {
                        s.strong(rect.x + 3, py, w - 1)
                    }
                }
            }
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

#[cfg(test)]
mod interface_tests {
    use super::*;
    #[test]
    fn coverage_counts_are_independent_of_the_total() {
        let report=Summary::parse("# 4 generated\naddress\tname\tstatus\tdetails\trole\n0x123\tf\treadable\t\tmain\n0x18\tt\tpartial\tcall\tunknown\n0x2\ts\tskipped\tbounds\tunknown");
        assert_eq!(report.get(0x18), ("partial", "call", "unknown"));
        assert_eq!(report.get(0x123).0, "readable");
        assert_eq!(
            report.label(),
            "1 readable   0 register   1 partial   1 skipped"
        );
        assert_eq!(report.get(0).0, "unknown");
    }
    #[test]
    fn responsive_panes_fit_with_unusual_width_settings() {
        for w in 30..260 {
            for (l, r) in [(12, 10), (30, 20), (45, 35)] {
                for focus in [Pane::Assembly, Pane::Rust, Pane::Files] {
                    for binary in [true, false] {
                        let layout = rects(w, 23, focus, None, binary, l, r);
                        assert!(layout.iter().any(|(p, _)| *p == focus));
                        let mut last = 0;
                        for (p, r) in layout {
                            assert!(r.x >= last);
                            assert!(r.w >= if p == Pane::Assembly { 26 } else { 18 });
                            last = r.x + r.w;
                            assert!(last <= w && r.y + r.h <= 21);
                        }
                        assert_eq!(last, w);
                    }
                }
            }
        }
    }
    #[test]
    fn names_retain_extensions_and_small_widths_fit() {
        assert_eq!(middle("extension-example.rs", 10), "exten…e.rs");
        for width in 0..28 {
            assert!(middle("entry-λ-α-β-file.rs", width).chars().count() <= width);
        }
    }
}

// These glyphs each occupy one terminal cell. All rows share a single origin.
pub(crate) const LOGO_WIDTH: usize = 67;
const LOGO: [&str; 11] = [
    " ██████████                                 ███   █████",
    "░░███░░░░░█                                ░░░   ░░███",
    " ░███  █ ░  ████████   ██████  █████ █████ ████  ███████    ██████",
    " ░██████   ░░███░░███ ███░░███░░███ ░░███ ░░███ ░░░███░    ███░░███",
    " ░███░░█    ░███ ░███░███ ░███ ░░░█████░   ░███   ░███    ░███████",
    " ░███ ░   █ ░███ ░███░███ ░███  ███░░░███  ░███   ░███ ███░███░░░",
    " ██████████ ░███████ ░░██████  █████ █████ █████  ░░█████ ░░██████",
    "░░░░░░░░░░  ░███░░░   ░░░░░░  ░░░░░ ░░░░░ ░░░░░    ░░░░░   ░░░░░░",
    "            ░███",
    "            █████",
    "           ░░░░░",
];

// The first menu prompt or filename is drawn one row below this anchor.
// Keep the full mark when it fits, then add the caption and breathing room.
pub(crate) fn masthead_y(w: usize, h: usize, body: usize) -> usize {
    let spare = h.saturating_sub(body);
    if w >= LOGO_WIDTH && spare + 1 >= LOGO.len() {
        spare.min((spare + LOGO.len() + 2) / 2)
    } else {
        spare / 2
    }
}

pub(crate) fn masthead(s: &mut Screen, y: usize, version: &str) {
    if s.width < LOGO_WIDTH || y + 1 < LOGO.len() {
        let title = "Epoxite";
        let suffix = format!("  {version}");
        let at = s.width.saturating_sub(title.len() + suffix.len()) / 2;
        s.logo_row(at, y, title, title.len());
        s.put(at + title.len(), y, &suffix, 247, None, suffix.len());
        return;
    }
    let left = (s.width - LOGO_WIDTH) / 2;
    let top = y.saturating_sub(LOGO.len() + 2);
    for (i, row) in LOGO.iter().enumerate() {
        s.logo_row(left, top + i, row, LOGO_WIDTH);
    }
    if y >= LOGO.len() {
        let line = (top + LOGO.len() + 1).min(y);
        let tag = format!("v{version}");
        let parts = [("Binary", ACCENT), (" to ", 247), ("Rust", HEADING),
                     ("   /   ", MARKER), (tag.as_str(), 252)];
        let len = parts.iter().map(|(text, _)| text.len()).sum::<usize>();
        let mut at = s.width.saturating_sub(len) / 2;
        for (text, color) in parts {
            s.put(at, line, text, color, None, text.len());
            if color == ACCENT || color == HEADING {
                s.strong(at, line, text.len());
            }
            at += text.len();
        }
    }
}

#[cfg(test)]
mod masthead_checks {
    use super::*;
    #[test]
    fn exact_art_and_centering() {
        assert_eq!(LOGO.iter().map(|r| r.chars().count()).max(), Some(LOGO_WIDTH));
        for w in [67, 68, 80, 107, 160] {
            for y in 10..=18 {
                let mut screen = Screen::new(w, y + 2);
                screen.put(0, y + 1, "prompt", 231, None, 6);
                masthead(&mut screen, y, crate::VERSION);
                let top = y.saturating_sub(13);
                for (i, row) in LOGO.iter().enumerate() {
                    let expected = format!("{}{row}", " ".repeat((w - LOGO_WIDTH) / 2));
                    assert_eq!(screen.row_text(top + i).trim_end(), expected);
                }
                assert!(screen.row_text(y + 1).starts_with("prompt"));
            }
        }
    }
}
