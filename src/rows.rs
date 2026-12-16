//! Screen rows store character positions, never byte indices. Wrapping changes
//! only the view. Keep giant generated expressions horizontally scrollable.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    pub line: usize,
    pub start: usize,
    pub len: usize,
    pub indent: usize,
    pub clipped: bool,
}
impl Row {
    pub fn hit(self, col: usize) -> (usize, usize) {
        (
            self.line,
            self.start + col.saturating_sub(self.indent).min(self.len),
        )
    }
}
fn wrap_row(line: usize, s: &str, width: usize, limit: usize, rows: &mut Vec<Row>) -> bool {
    if width < 12 || s.len() > width.saturating_mul(limit) {
        return false;
    }
    let mut pos = 0;
    let original = rows.len();
    let mut rest = s;
    loop {
        let indent = if pos == 0 { 0 } else { 2 };
        let room = width - indent;
        let mut count = 0;
        let mut cut = 0;
        let mut bytes = 0;
        let mut preferred = None;
        for (byte, c) in rest.char_indices().take(room) {
            count += 1;
            bytes = byte + c.len_utf8();
            if count >= room / 2
                && (c.is_whitespace() || matches!(c, ',' | '(' | '[' | '.' | '+' | '='))
            {
                preferred = Some((count, bytes));
            }
        }
        let len = if bytes == rest.len() {
            count
        } else {
            let (n, at) = preferred.unwrap_or((count, bytes));
            cut = at;
            n
        };
        rows.push(Row {
            line,
            start: pos,
            len,
            indent,
            clipped: false,
        });
        if cut == 0 {
            return true;
        }
        if rows.len() - original >= limit {
            rows.truncate(original);
            return false;
        }
        rest = &rest[cut..];
        pos += len;
    }
}
pub(super) fn layout(
    e: &mut Editor,
    fold: Option<(usize, usize)>,
    w: usize,
    h: usize,
    wrap: bool,
) -> Vec<Row> {
    if w == 0 || h == 0 {
        return vec![];
    }
    e.ensure_visible(h, w);
    let mut rows = Vec::with_capacity(h + 4);
    let mut first = 0;
    let mut cursor_wrapped = false;
    for relative in 0..h {
        let n = chrome::line_at(e, relative, fold);
        let Some(s) = e.lines.get(n) else { break };
        let wrapped =
            wrap && fold.is_none_or(|(a, _)| a != n) && wrap_row(n, s, w, h.min(16), &mut rows);
        if !wrapped {
            let start = if wrap && e.row != n { 0 } else { e.scroll_x };
            let count = s.chars().skip(start).take(w + 1).count();
            rows.push(Row {
                line: n,
                start,
                len: count.min(w),
                indent: 0,
                clipped: count > w,
            });
        }
        if n == e.row {
            cursor_wrapped = wrapped;
            while rows.len() - first > h {
                let top = rows[first].line;
                while first < rows.len() && rows[first].line == top {
                    first += 1
                }
            }
        }
        if n >= e.row && rows.len() - first >= h {
            break;
        }
    }
    if cursor_wrapped {
        e.scroll_x = 0;
    }
    rows.drain(..first);
    rows.truncate(h);
    if let Some(first) = rows.first() {
        e.scroll = first.line
    }
    rows
}
pub(crate) fn draw_editor(
    s: &mut Screen,
    e: &mut Editor,
    r: Rect,
    focused: bool,
    write: bool,
    rust: bool,
    numbers: bool,
    fold: Option<(usize, usize)>,
    marks: &[usize],
    wrap: bool,
) -> Vec<Row> {
    use chrome::{ACCENT, FAINT, INK, WARM};
    let bits = !rust && numbers;
    let gutter = chrome::gutter(e.lines.len(), r.w, rust && numbers);
    let margin = if gutter == 0 { 1 } else { gutter };
    let available = r.w.saturating_sub(margin + 1);
    let rows = layout(e, fold, available, r.h, wrap);
    for (i, &part) in rows.iter().enumerate() {
        let row = part.line;
        let line = &e.lines[row];
        let y = r.y + i;
        let current = e.row == row;
        let x = r.x + margin + part.indent;
        if part.indent > 0 {
            s.put(x - 2, y, "↳", FAINT, None, 1)
        } else if gutter > 0 {
            let pad = gutter - 2;
            s.put(
                r.x,
                y,
                &format!("{:>pad$}", row + 1),
                if current { WARM } else { 244 },
                None,
                pad,
            );
            if current {
                s.strong(r.x, y, pad)
            }
            let mark = marks.contains(&row);
            let glyph = if mark { "◆" } else { " " };
            s.put(
                r.x + pad,
                y,
                glyph,
                if mark { WARM } else { ACCENT },
                None,
                1,
            );
        } else if current {
            s.put(r.x, y, "›", chrome::MARKER, None, 1)
        }
        if bits && line.is_ascii() && line.len() == 22 {
            for (start, end, color) in [(0, 8, 245), (10, 14, 252), (14, 18, 250), (20, 22, 180)] {
                s.put(
                    x + start,
                    y,
                    &line[start..end],
                    if current { ACCENT } else { color },
                    None,
                    (end - start).min(available.saturating_sub(start)),
                );
            }
            if available >= 30 {
                if let Ok(b) = u8::from_str_radix(&line[20..22], 16) {
                    let c = if b.is_ascii_graphic() {
                        b as char
                    } else {
                        '·'
                    };
                    s.put(
                        x + 25,
                        y,
                        &c.to_string(),
                        if current { WARM } else { 244 },
                        None,
                        1,
                    );
                }
            }
        } else {
            let mut visible = line
                .chars()
                .skip(part.start)
                .take(part.len)
                .collect::<String>();
            let more = part.clipped;
            let folded = fold.filter(|(a, _)| *a == row);
            if let Some((a, b)) = folded {
                visible = chrome::clip(&format!("… {} lines  {visible}", b - a), available);
            }
            let color = if line.trim_start().starts_with("//") {
                108
            } else if current {
                INK
            } else {
                253
            };
            desk::paint(s, x, y, &visible, color, rust);
            if rust && part.indent == 0 && part.start == 0 && folded.is_none() {
                let indent = visible.chars().take_while(|c| *c == ' ').count();
                if indent < visible.len() {
                    for col in (0..indent.saturating_sub(1)).step_by(4) {
                        s.put(x + col, y, "│", 242, None, 1)
                    }
                }
            }
            if more {
                s.put(r.x + r.w - 1, y, "›", FAINT, None, 1)
            }
            if part.start > 0 && part.indent == 0 {
                s.put(x - 1, y, "‹", FAINT, None, 1)
            }
        }
        if current
            && focused
            && e.col >= part.start
            && !(rows.get(i + 1).is_some_and(|p| p.line == row) && e.col >= part.start + part.len)
        {
            let col = e.col - part.start;
            if col + part.indent <= available && (!bits || col < 22) {
                s.highlight(x + col, y, 232, if write { 116 } else { INK });
            }
        }
    }
    if rust {
        for i in rows.len()..r.h {
            s.put(r.x + gutter.saturating_sub(3), r.y + i, "~", 243, None, 1)
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapping_preserves_text_and_hits() {
        let text="pub fn run(bytes: &[u8], index: usize) -> Option<u8> {\n    bytes.get(index).copied()\n}";
        let mut e = Editor::from_text(text, false);
        for w in 12..75 {
            let rows = layout(&mut e, None, w, 12, true);
            for (n, line) in e.lines.iter().enumerate() {
                let mut joined = String::new();
                for row in rows.iter().filter(|v| v.line == n) {
                    assert!(row.len + row.indent <= w);
                    joined.extend(line.chars().skip(row.start).take(row.len));
                    assert_eq!(row.hit(row.indent), (n, row.start));
                }
                assert_eq!(joined, line.as_str());
            }
            assert_eq!(e.text(), text);
            assert!(!e.dirty);
        }
    }
    #[test]
    fn wrapped_cursor_stays_visible_and_large_rows_scroll() {
        let mut e = Editor::from_text(
            &format!("0123456789abcdef\n0123456789abcdef\n{}", "x".repeat(9000)),
            false,
        );
        e.row = 1;
        e.col = 14;
        let rows = layout(&mut e, None, 12, 3, true);
        assert!(rows.iter().any(|r| r.line == 1 && r.start > 0));
        e.row = 2;
        e.col = 8000;
        let rows = layout(&mut e, None, 12, 3, true);
        let last = rows.last().unwrap();
        assert_eq!(last.hit(11), (2, 8000));
        assert!(last.clipped);
    }
}
