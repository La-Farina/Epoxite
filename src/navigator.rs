//! Function index, filtered browser and a read-only preview of the actual editor buffer.
use super::*;
use chrome::{clip, keys, middle, status_color, tail, ACCENT, FAINT, INK, WARM};

const FILTERS: [&str; 5] = ["all", "readable", "register", "partial", "skipped"];

#[derive(Default)]
pub(super) struct Browser {
    filter: usize,
    hits: Vec<usize>,
    declarations: Vec<Option<usize>>,
    kinds: Vec<usize>,
    counts: [usize; 5],
    preview: Preview,
}

// Keep byte boundaries for the selected function only. A preview never
// moves the live cursor or mutates, saves or re-runs the original source.
#[derive(Default)]
struct Preview {
    key: Option<(usize, usize)>,
    lines: Vec<(usize, usize, usize)>,
    shift: usize,
}
impl Preview {
    fn index(&mut self, editor: &Editor, start: usize, width: usize) {
        if self.key == Some((start, width)) {
            return;
        }
        self.lines.clear();
        self.key = Some((start, width));
        self.shift = 0;
        for (n, line) in editor.lines.iter().enumerate().skip(start) {
            if n > start && declaration(line).is_some() {
                break;
            }
            let mut off = 0;
            loop {
                let end = if line.len() - off <= width {
                    line.len()
                } else {
                    line[off..]
                        .char_indices()
                        .nth(width)
                        .map_or(line.len(), |p| off + p.0)
                };
                self.lines.push((n, off, end));
                if end >= line.len() {
                    break;
                }
                off = end;
            }
            if line.trim_end() == "}" {
                break;
            }
        }
    }
    fn scroll(&mut self, by: isize, height: usize) {
        self.shift = self
            .shift
            .saturating_add_signed(by)
            .min(self.lines.len().saturating_sub(height));
    }
}
#[derive(Clone, Copy)]
struct Layout {
    r: Rect,
    first: usize,
    end: usize,
    start: usize,
    split: Option<usize>,
    tabs: bool,
}
impl Layout {
    fn new(w: usize, h: usize, pick: usize, count: usize) -> Self {
        let width = (if w > 106 { w - 4 } else { w }).min(152);
        let height = (if h >= 26 { h - 2 } else { h }).min(35);
        let r = Rect {
            x: (w - width) / 2,
            y: (h - height) / 2,
            w: width,
            h: height,
        };
        let split = (width >= 78 && height >= 15).then_some(r.x + (width * 42 / 100).clamp(32, 59));
        let tabs = height >= 13;
        let first = r.y
            + if tabs {
                6
            } else if height >= 10 {
                4
            } else {
                3
            };
        let end = r.y + height - if tabs { 5 } else { 2 };
        let rows = end - first;
        let start = pick
            .saturating_sub(rows / 2)
            .min(count.saturating_sub(rows));
        Self {
            r,
            first,
            end,
            start,
            split,
            tabs,
        }
    }
    fn select(&self, x: usize, y: usize) -> Option<usize> {
        if x > self.r.x
            && x < self.split.unwrap_or(self.r.x + self.r.w - 1)
            && (self.first..self.end).contains(&y)
        {
            Some(self.start + y - self.first)
        } else {
            None
        }
    }
}
impl Desk {
    fn refilter(&mut self, keep: Option<usize>) {
        let q = self.query.to_lowercase();
        let words: Vec<_> = q.split_whitespace().collect();
        let b = &mut self.browser;
        b.hits.clear();
        for (i, s) in self.list.iter().enumerate() {
            if (b.filter == 0 || b.kinds[i] == b.filter) && words.iter().all(|w| s.contains(w)) {
                b.hits.push(i)
            }
        }
        self.pick = keep
            .and_then(|k| b.hits.binary_search(&k).ok())
            .unwrap_or_default()
    }

    fn filter_labels(&self, room: usize) -> Vec<(usize, usize, String)> {
        let b = &self.browser;
        let mut labels = Vec::new();
        for compact in 0..=2 {
            let mut x = 0;
            labels.clear();
            for (i, word) in ["All", "Readable", "Register", "Partial", "Skipped"]
                .iter()
                .enumerate()
            {
                if compact == 2 && i != b.filter {
                    continue;
                }
                let name = if compact == 1 {
                    word.to_string()
                } else {
                    format!("{word} {}", b.counts[i])
                };
                let title = if b.filter == i {
                    format!("[{name}]")
                } else {
                    name
                };
                let n = title.len();
                labels.push((i, x, title));
                x += n + 2;
            }
            if x.saturating_sub(2) <= room {
                break;
            }
        }
        labels
    }
}
impl App {
    pub(crate) fn browse_functions(&mut self) -> io::Result<()> {
        let b = self
            .bin
            .as_ref()
            .ok_or_else(|| io::Error::other("Open a binary first"))?;
        let mut browser = Browser::default();
        browser.counts[0] = b.funcs.len();
        let mut list = Vec::with_capacity(b.funcs.len());
        for f in &b.funcs {
            let (kind, _, role) = self.ui.stats.get(f.address);
            let k = FILTERS.iter().position(|v| *v == kind).unwrap_or(0);
            browser.kinds.push(k);
            if k > 0 {
                browser.counts[k] += 1
            }
            let hint = self.ui.labels.get(&f.address).map(String::as_str).or_else(||self.ui.aliases.get(&f.address).copied()).unwrap_or("");
            list.push(
                format!(
                    "{:#x}  {kind}  {}  {role}  {hint}  {}",
                    f.address,
                    f.name,
                    name(f)
                )
                .to_lowercase(),
            );
        }
        browser.declarations.resize(b.funcs.len(), None);
        if self.generated_file {
            for (row, line) in self.rust.lines.iter().enumerate() {
                if let Some(&k) = declaration(line).and_then(|key| self.ui.names.get(key)) {
                    if let Some(d) = browser.declarations.get_mut(k) {
                        d.get_or_insert(row);
                    }
                }
            }
        }
        self.ui.show("Functions", list);
        self.ui.browser = browser;
        self.ui.refilter(Some(self.func_index));
        Ok(())
    }

    pub(super) fn browser_key(&mut self, key: Key) -> io::Result<()> {
        let u = &mut self.ui;
        let (w, h) = term::dimensions();
        if w < 30 || h < 8 {
            return Ok(());
        }
        let n = u.browser.hits.len();
        let g = Layout::new(w, h, u.pick, n);
        let selected = u.browser.hits.get(u.pick).copied();
        if let Some(div) = g.split {
            let height = g.end - g.first - 1;
            let page = height.saturating_sub(1).max(1) as isize;
            let motion = match key {
                Key::Left => -page,
                Key::Right => page,
                Key::Mouse(64, x, _) if u.mouse && x > div => -2,
                Key::Mouse(65, x, _) if u.mouse && x > div => 2,
                _ => 0,
            };
            if motion != 0 {
                u.browser.preview.scroll(motion, height);
                return Ok(());
            }
        }
        let change = match key {
            Key::Ch('\t') | Key::Right => Some((u.browser.filter + 1) % 5),
            Key::Left => Some((u.browser.filter + 4) % 5),
            Key::Mouse(0, x, y) if u.mouse && g.tabs && y == g.r.y + 3 => u
                .filter_labels(g.r.w - 4)
                .into_iter()
                .find(|(_, a, t)| {
                    let start = g.r.x + 2 + a;
                    (start..start + t.len()).contains(&x)
                })
                .map(|(i, _, _)| i),
            _ => None,
        };
        if let Some(filter) = change {
            u.browser.filter = filter;
            u.refilter(selected);
            return Ok(());
        }
        let end = n.saturating_sub(1);
        let choice = match key {
            Key::Escape | Key::CtrlC => {
                u.title.clear();
                u.query.clear();
                u.browser = Browser::default();
                u.list = Vec::new();
                return Ok(());
            }
            Key::Ch(c) if !c.is_control() => {
                u.query.push(c);
                u.refilter(None);
                None
            }
            Key::Ctrl('u') => {
                u.query.clear();
                u.refilter(None);
                None
            }
            Key::Backspace => {
                u.query.pop();
                u.refilter(None);
                None
            }
            Key::Home => {
                u.pick = 0;
                None
            }
            Key::End => {
                u.pick = end;
                None
            }
            Key::PageUp => {
                u.pick = u.pick.saturating_sub(g.end - g.first);
                None
            }
            Key::PageDown => {
                u.pick = (u.pick + g.end - g.first).min(end);
                None
            }
            Key::Up | Key::Mouse(64, ..) => {
                u.pick = u.pick.saturating_sub(1);
                None
            }
            Key::Down | Key::Mouse(65, ..) => {
                u.pick = (u.pick + 1).min(end);
                None
            }
            Key::Mouse(0, x, y) if u.mouse => {
                g.select(x, y).and_then(|k| u.browser.hits.get(k)).copied()
            }
            Key::Enter => selected,
            _ => None,
        };
        if let Some(i) = choice {
            u.title.clear();
            u.query.clear();
            u.browser = Browser::default();
            u.list = Vec::new();
            if self.asm.dirty {
                return Err(io::Error::other(
                    "Save assembly notes before changing functions",
                ));
            }
            self.full = None;
            self.execute("Functions", "", i)?
        }
        Ok(())
    }

    pub(crate) fn draw_browser(&mut self, s: &mut Screen) {
        let Some(b) = self.bin.as_ref() else { return };
        let nav = &mut self.ui.browser;
        let g = Layout::new(s.width, s.height, self.ui.pick, nav.hits.len());
        let target = nav
            .hits
            .get(self.ui.pick)
            .and_then(|&id| nav.declarations[id]);
        if let (Some(div), Some(start)) = (g.split, target) {
            let pad = self.rust.lines.len().to_string().len().max(3) + 2;
            let width = g.r.x + g.r.w - 4 - div - pad;
            nav.preview.index(&self.rust, start, width);
            nav.preview.scroll(0, g.end - g.first - 1);
        } else {
            nav.preview = Preview::default()
        }
        let u = &self.ui;
        let nav = &u.browser;
        let n = nav.hits.len();
        let g = Layout::new(s.width, s.height, u.pick, n);
        let r = g.r;
        let x = r.x + 2;
        let room = r.w - 4;
        let y = r.y;
        let last = y + r.h - 2;
        let left = g.split.map_or(room, |p| p - x - 1);
        s.frame(r, "Functions", false);
        s.put(r.x + 3, y, "Functions", 147, None, 9);
        s.strong(r.x + 3, y, 9);
        let progress = if n == 0 {
            "0 matches".into()
        } else {
            format!("{}/{}", u.pick + 1, n)
        };
        let title = format!(" {progress} ");
        if title.len() + 16 <= r.w {
            s.put(
                r.x + r.w - 2 - title.len(),
                y,
                &title,
                INK,
                None,
                title.len(),
            )
        }
        s.put(x, y + 1, "/", chrome::MARKER, None, 1);
        if u.query.is_empty() {
            s.put(
                x + 2,
                y + 1,
                "Find by name, address, role or status",
                FAINT,
                None,
                room - 2,
            )
        } else {
            s.put(
                x + 2,
                y + 1,
                &format!("{}▏", tail(&u.query, room - 3)),
                INK,
                None,
                room - 2,
            )
        }
        if g.tabs {
            let labels = u.filter_labels(room);
            for (i, offset, label) in &labels {
                s.put(
                    x + offset,
                    y + 3,
                    &label.replace(['[', ']'], " "),
                    if *i == nav.filter { 232 } else { 249 },
                    if *i == nav.filter { Some(ACCENT) } else { None },
                    room - offset,
                )
            }
            if labels.len() == 1 && room > 27 {
                s.put(x + room - 10, y + 3, "Tab Filter", FAINT, None, 10)
            }
            s.put(x, y + 4, &"─".repeat(room), chrome::RULE, None, room);
            s.put(x, last - 3, &"─".repeat(room), chrome::RULE, None, room);
        } else {
            s.put(
                x,
                y + 2,
                &format!("Tab  {}", FILTERS[nav.filter]),
                ACCENT,
                None,
                room,
            );
        }
        let wide = left >= 39;
        if g.tabs || r.h >= 10 {
            if wide {
                s.put(
                    x + 2,
                    g.first - 1,
                    "Address     Status     Function",
                    FAINT,
                    None,
                    left - 2,
                )
            } else {
                s.put(
                    x + 2,
                    g.first - 1,
                    "Status     Function",
                    FAINT,
                    None,
                    left - 2,
                )
            }
        }
        if let Some(div) = g.split {
            for row in g.first - 1..g.end {
                s.put(div, row, "│", INK, None, 1)
            }
        }
        for (slot, &id) in nav
            .hits
            .iter()
            .enumerate()
            .skip(g.start)
            .take(g.end - g.first)
        {
            let f = &b.funcs[id];
            let line = g.first + slot - g.start;
            let chosen = slot == u.pick;
            let (kind, _, _) = u.stats.get(f.address);
            if chosen {
                s.put(x, line, "▎", chrome::MARKER, None, 1)
            } else if id == self.func_index {
                s.put(x, line, "•", FAINT, None, 1)
            }
            if wide {
                s.put(
                    x + 2,
                    line,
                    &tail(&format!("{:#x}", f.address), 11),
                    if chosen { INK } else { FAINT },
                    None,
                    11,
                )
            }
            let pad = if wide { 14 } else { 2 };
            s.put(
                x + pad,
                line,
                kind,
                if kind == "readable" && !chosen {
                    116
                } else {
                    status_color(kind)
                },
                None,
                10,
            );
            let space = left - pad - 11;
            let label = if let Some(v)=u.labels.get(&f.address) { v.clone() } else if let Some(hint) = u.aliases.get(&f.address) {
                format!("~{hint}")
            } else {
                f.name.clone()
            };
            s.put(
                x + pad + 11,
                line,
                &middle(&label, space),
                if chosen { ACCENT } else { 252 },
                None,
                space,
            );
            if chosen {
                s.strong(x + pad + 11, line, space)
            }
        }
        if let Some(&id) = nav.hits.get(u.pick) {
            let f = &b.funcs[id];
            let (kind, detail, role) = u.stats.get(f.address);
            if let Some(div) = g.split {
                let p = div + 2;
                let width = x + room - p;
                let preview = &nav.preview;
                let visible = g.end - g.first - 1;
                let addr = if preview.lines.len() > visible {
                    format!(
                        "{}–{} / {}",
                        preview.shift + 1,
                        preview.shift + visible,
                        preview.lines.len()
                    )
                } else {
                    format!("{:#x}  ·  {} bytes", f.address, f.size)
                };
                s.put(p, g.first - 1, "Rust preview", 147, None, width);
                s.strong(p, g.first - 1, 12);
                if width >= addr.len() + 14 {
                    s.put(
                        p + width - addr.len(),
                        g.first - 1,
                        &addr,
                        FAINT,
                        None,
                        addr.len(),
                    )
                }
                let top = g.first + 1;
                if nav.declarations[id].is_some() && kind != "skipped" {
                    let digits = self.rust.lines.len().to_string().len().max(3);
                    let gutter = digits + 2;
                    for (i, &(n, a, b)) in preview
                        .lines
                        .iter()
                        .skip(preview.shift)
                        .take(visible)
                        .enumerate()
                    {
                        let row = top + i;
                        if a == 0 {
                            s.put(p, row, &format!("{:>digits$}", n + 1), FAINT, None, digits)
                        } else {
                            s.put(p + gutter - 2, row, "↳", FAINT, None, 1)
                        }
                        paint(s, p + gutter, row, &self.rust.lines[n][a..b], 253, true);
                    }
                } else {
                    let why = if !self.generated_file {
                        "The generated buffer is not open."
                    } else if kind == "skipped" {
                        "No Rust body was generated."
                    } else {
                        "No matching definition in the editor."
                    };
                    s.put(p, top, why, WARM, None, width);
                    if !detail.is_empty() {
                        s.put(p, top + 1, &clip(detail, width), 252, None, width)
                    }
                    if top + 3 < g.end {
                        s.put(
                            p,
                            top + 3,
                            "Enter to inspect the bytes",
                            ACCENT,
                            None,
                            width,
                        );
                    }
                }
            }
            if g.tabs {
                let tag = if u.labels.contains_key(&f.address) { "saved label   " } else if u.aliases.contains_key(&f.address) {
                    "~ inferred name   "
                } else {
                    ""
                };
                let label = format!("{tag}{}   {:#x}", f.name, f.address);
                s.put(x, last - 2, &middle(&label, room), 147, None, room);
                let note = if !detail.is_empty() {
                    detail.to_owned()
                } else if role != "" && role != "unknown" {
                    format!("{role}   ·   {} bytes", f.size)
                } else {
                    format!("{} bytes   ·   {kind}", f.size)
                };
                s.put(
                    x,
                    last - 1,
                    &clip(&note, room),
                    if kind == "partial" || kind == "skipped" {
                        WARM
                    } else {
                        FAINT
                    },
                    None,
                    room,
                );
            }
        } else {
            s.put(x, g.first, "No matches", WARM, None, left);
            if g.end > g.first + 1 {
                s.put(
                    x,
                    g.first + 1,
                    "Ctrl+U clears your search",
                    FAINT,
                    None,
                    left,
                )
            }
        }
        if room < 39 {
            s.put(x, last, "↑↓ Move  Enter  Esc  Tab", ACCENT, None, room)
        } else {
            keys(
                s,
                x,
                last,
                room,
                &[
                    ("↑↓", "Move"),
                    ("Tab", "Filter"),
                    ("Enter", "Jump"),
                    ("Esc", "Back"),
                    if g.split.is_some() {
                        ("←→", "Scroll code")
                    } else {
                        ("PgUp/Dn", "List")
                    },
                    ("Ctrl+U", "Clear"),
                ],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_scroll_is_bounded_and_stops_before_the_next_function() {
        let text="pub fn first() {\n    let café = 9;\n    println!(\"{}\", café);\n}\n\npub fn next() {}";
        let e = Editor::from_text(text, false);
        let mut p = Preview::default();
        p.index(&e, 0, 9);
        let code = p
            .lines
            .iter()
            .map(|&(i, a, b)| &e.lines[i][a..b])
            .collect::<String>();
        assert!(code.contains("café"));
        assert!(!code.contains("next()"));
        p.scroll(200, 2);
        assert_eq!(p.shift, p.lines.len() - 2);
        p.scroll(-200, 2);
        assert_eq!(p.shift, 0);
        p.index(&e, 5, 50);
        assert_eq!(p.lines.len(), 1);
        assert_eq!(e.text(), text);
    }
    #[test]
    fn names_and_categories_filter_in_any_order() {
        let mut ui = Desk::default();
        ui.list = vec![
            "0x4000 readable sum_array".into(),
            "0x4100 partial sum".into(),
        ];
        ui.browser.kinds = vec![1, 3];
        ui.query = "SUM 0x4".into();
        ui.refilter(Some(1));
        assert_eq!(ui.pick, 1);
        ui.browser.filter = 1;
        ui.refilter(None);
        assert_eq!(ui.browser.hits, vec![0]);
        ui.query = "does not exist".into();
        ui.refilter(None);
        assert!(ui.browser.hits.is_empty());
    }
    #[test]
    fn result_clicks_stay_within_the_list_when_resizing() {
        for w in 30..180 {
            for h in 8..45 {
                let g = Layout::new(w, h, 220, 500);
                assert!(g.end > g.first);
                assert_eq!(g.select(g.r.x + 3, g.first), Some(g.start));
                if let Some(div) = g.split {
                    assert!(g.select(div + 3, g.first).is_none())
                }
                assert!(g.select(g.r.x + 3, g.end).is_none())
            }
        }
    }
}
