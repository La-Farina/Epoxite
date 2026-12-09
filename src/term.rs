//! Dependency-free ANSI terminal renderer and basic raw key decoder.
//! `stty` is used for portability (Linux and macOS); no Rust crates are needed.
use std::io::{self, IsTerminal, Read, Write};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Ch(char), Escape, Enter, Backspace, Delete,
    Left, Right, Up, Down, Home, End, PageUp, PageDown, CtrlC,
}

#[cfg(target_os = "linux")]
const TIOCGWINSZ: u64 = 0x5413;
#[cfg(target_os = "macos")]
const TIOCGWINSZ: u64 = 0x40087468;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const TIOCGWINSZ: u64 = 0x5413;

#[repr(C)]
struct Winsize { row: u16, col: u16, xpixel: u16, ypixel: u16 }
#[repr(C)]
struct Pollfd { fd: i32, events: i16, revents: i16 }
unsafe extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn poll(fds: *mut Pollfd, nfds: usize, timeout: i32) -> i32;
}

pub fn dimensions() -> (usize, usize) {
    let mut sz = Winsize { row: 0, col: 0, xpixel: 0, ypixel: 0 };
    let ok = unsafe { ioctl(1, TIOCGWINSZ, &mut sz) } == 0;
    if ok && sz.row >= 8 && sz.col >= 30 { (sz.col as usize, sz.row as usize) }
    else { (100, 30) }
}

fn next_byte() -> io::Result<u8> {
    let mut buf = [0u8; 1];
    io::stdin().read_exact(&mut buf)?;
    Ok(buf[0])
}
fn available(timeout_ms: i32) -> bool {
    let mut fds = Pollfd { fd: 0, events: 0x001, revents: 0 };
    unsafe { poll(&mut fds, 1, timeout_ms) > 0 && fds.revents & 0x001 != 0 }
}

pub fn key() -> io::Result<Key> {
    let b = next_byte()?;
    Ok(match b {
        0x03 => Key::CtrlC,
        b'\r' | b'\n' => Key::Enter,
        0x7f | 0x08 => Key::Backspace,
        0x1b => {
            if !available(28) { return Ok(Key::Escape); }
            let intro = next_byte()?;
            if intro == b'[' || intro == b'O' {
                let mut seq = Vec::new();
                for _ in 0..12 {
                    if !available(30) { break; }
                    let b = next_byte()?;
                    seq.push(b);
                    if (b as char).is_ascii_alphabetic() || b == b'~' { break; }
                }
                match seq.as_slice() {
                    b"A" => Key::Up, b"B" => Key::Down,
                    b"C" => Key::Right, b"D" => Key::Left,
                    b"H" | b"1~" | b"7~" => Key::Home,
                    b"F" | b"4~" | b"8~" => Key::End,
                    b"3~" => Key::Delete,
                    b"5~" => Key::PageUp, b"6~" => Key::PageDown,
                    _ => Key::Escape,
                }
            } else { Key::Escape }
        }
        b'\t' => Key::Ch('\t'),
        b if b.is_ascii_control() => Key::Escape,
        b if b.is_ascii() => Key::Ch(b as char),
        first => {
            let need = if first & 0xe0 == 0xc0 { 2 } else if first & 0xf0 == 0xe0 { 3 }
                else if first & 0xf8 == 0xf0 { 4 } else { 1 };
            let mut utf8 = vec![first];
            for _ in 1..need { utf8.push(next_byte()?); }
            Key::Ch(std::str::from_utf8(&utf8).ok().and_then(|s| s.chars().next()).unwrap_or('?'))
        }
    })
}

pub struct Terminal { saved: String }
impl Terminal {
    pub fn enter() -> io::Result<Self> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(io::Error::other("Epoxite requires an interactive TTY; use --inspect or --dump-rust in scripts"));
        }
        let saved = Command::new("stty").arg("-g").stdin(std::process::Stdio::inherit()).output()?;
        if !saved.status.success() { return Err(io::Error::other("stty -g failed")); }
        let state = String::from_utf8_lossy(&saved.stdout).trim().to_string();
        let status = Command::new("stty").args(["raw", "-echo", "-ixon"]).status()?;
        if !status.success() { return Err(io::Error::other("stty raw failed")); }
        print!("\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J\x1b[H");
        io::stdout().flush()?;
        Ok(Self { saved: state })
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        print!("\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l");
        let _ = io::stdout().flush();
        let _ = Command::new("stty").arg(&self.saved).status();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell { c: char, fg: u8, bg: u8 }

pub struct Screen {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
}
#[derive(Clone, Copy, Debug)]
pub struct Rect { pub x: usize, pub y: usize, pub w: usize, pub h: usize }

impl Screen {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, cells: vec![Cell { c: ' ', fg: 252, bg: 234 }; width.saturating_mul(height)] }
    }
    fn set(&mut self, x: usize, y: usize, cell: Cell) {
        if x < self.width && y < self.height {
            self.cells[y * self.width + x] = cell;
        }
    }
    pub fn fill(&mut self, rect: Rect, bg: u8) {
        for y in rect.y..rect.y.saturating_add(rect.h).min(self.height) {
            for x in rect.x..rect.x.saturating_add(rect.w).min(self.width) {
                self.set(x, y, Cell { c: ' ', fg: 252, bg });
            }
        }
    }
    pub fn put(&mut self, x: usize, y: usize, text: &str, fg: u8, bg: u8, limit: usize) {
        for (i, c) in text.chars().take(limit).enumerate() {
            let c = if c == '\t' { ' ' } else if c.is_control() { '?' } else { c };
            self.set(x + i, y, Cell { c, fg, bg });
        }
    }
    pub fn highlight(&mut self, x: usize, y: usize, fg: u8, bg: u8) {
        if x < self.width && y < self.height {
            let idx = y * self.width + x;
            self.cells[idx].fg = fg;
            self.cells[idx].bg = bg;
        }
    }
    pub fn frame(&mut self, rect: Rect, title: &str, focused: bool) {
        if rect.w < 3 || rect.h < 3 { return; }
        let border_fg = if focused { 79 } else { 65 };
        let bg = if focused { 235 } else { 234 };
        self.fill(rect, bg);
        self.put(rect.x, rect.y, "┌", border_fg, bg, 1);
        self.put(rect.x + rect.w - 1, rect.y, "┐", border_fg, bg, 1);
        self.put(rect.x, rect.y + rect.h - 1, "└", border_fg, bg, 1);
        self.put(rect.x + rect.w - 1, rect.y + rect.h - 1, "┘", border_fg, bg, 1);
        for x in rect.x + 1..rect.x + rect.w - 1 {
            self.put(x, rect.y, "─", border_fg, bg, 1);
            self.put(x, rect.y + rect.h - 1, "─", border_fg, bg, 1);
        }
        for y in rect.y + 1..rect.y + rect.h - 1 {
            self.put(rect.x, y, "│", border_fg, bg, 1);
            self.put(rect.x + rect.w - 1, y, "│", border_fg, bg, 1);
        }
        let heading = format!(" {title} ");
        self.put(rect.x + 2, rect.y, &heading, if focused { 121 } else { 110 }, bg, rect.w.saturating_sub(4));
    }
    fn ansi_rows(&self) -> Vec<String> {
        let mut result = Vec::with_capacity(self.height);
        for y in 0..self.height {
            let mut line = String::with_capacity(self.width * 2);
            let mut fg = 255u8;
            let mut bg = 255u8;
            for x in 0..self.width {
                let c = self.cells[y * self.width + x];
                if c.fg != fg || c.bg != bg {
                    line.push_str(&format!("\x1b[38;5;{};48;5;{}m", c.fg, c.bg));
                    fg = c.fg; bg = c.bg;
                }
                line.push(c.c);
            }
            line.push_str("\x1b[0m");
            result.push(line);
        }
        result
    }
}

pub struct Renderer {
    before: Vec<String>,
    size: (usize, usize),
}
impl Renderer {
    pub fn new() -> Self { Self { before: Vec::new(), size: (0, 0) } }
    pub fn draw(&mut self, screen: Screen) -> io::Result<()> {
        let size = (screen.width, screen.height);
        let rows = screen.ansi_rows();
        let mut out = io::stdout().lock();
        if self.size != size { write!(out, "\x1b[2J")?; self.before.clear(); self.size = size; }
        for (n, line) in rows.iter().enumerate() {
            if self.before.get(n) != Some(line) {
                write!(out, "\x1b[{};1H{}", n + 1, line)?;
            }
        }
        out.flush()?;
        self.before = rows;
        Ok(())
    }
}
