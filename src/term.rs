//! Dependency-free ANSI terminal renderer and basic raw key decoder.
//! `stty` is used for portability (Linux and macOS); no Rust crates are needed.
use std::io::{self, IsTerminal, Write};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Ch(char), Escape, Enter, Backspace, Delete,
    Left, Right, Up, Down, Home, End, PageUp, PageDown, CtrlC, Ctrl(char), Mouse(u16,usize,usize),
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
    fn read(fd:i32, buf:*mut std::ffi::c_void, count:usize)->isize;
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn poll(fds: *mut Pollfd, nfds: usize, timeout: i32) -> i32;
}

pub fn dimensions() -> (usize, usize) {
    let mut sz = Winsize { row: 0, col: 0, xpixel: 0, ypixel: 0 };
    let ok = unsafe { ioctl(1, TIOCGWINSZ, &mut sz) } == 0;
    if ok && sz.row > 0 && sz.col > 0 { (usize::from(sz.col).min(4096), usize::from(sz.row).min(1024)) }
    else { (100, 30) }
}

// Escape may be immediately followed by another shortcut. Only consume
// recognized terminal sequence prefixes, and queue any ordinary byte.
thread_local! {
    static LOOKAHEAD: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}
fn next_byte() -> io::Result<u8> {
    if let Some(b) = LOOKAHEAD.take() { return Ok(b); }
    let mut buf = [0u8; 1];
    // poll(2) must see every pending byte, including the rest of a mouse event.
    // SAFETY: buf has room for exactly one byte.
    match unsafe {read(0,buf.as_mut_ptr().cast(),1)} {
        1=>(),0=>return Err(io::ErrorKind::UnexpectedEof.into()),_=>return Err(io::Error::last_os_error())
    }
    Ok(buf[0])
}
fn available(timeout_ms: i32) -> bool {
    let mut fds = Pollfd { fd: 0, events: 0x001, revents: 0 };
    unsafe { poll(&mut fds, 1, timeout_ms) > 0 && fds.revents & 0x001 != 0 }
}

// Block on input and check size on timeout. Idle frames do not get redrawn.
pub fn next_event(size:(usize,usize))->io::Result<Option<Key>>{
    if LOOKAHEAD.get().is_some() { return key().map(Some); }
    loop{
        let mut fds=Pollfd{fd:0,events:1,revents:0};
        let n=unsafe { poll(&mut fds,1,200) };
        if n<0 {
            let err=io::Error::last_os_error();
            if err.kind()!=io::ErrorKind::Interrupted {return Err(err)}
        }
        if n>0 {return key().map(Some)}
        if dimensions()!=size{return Ok(None)}
    }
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
                for _ in 0..32 {
                    if !available(30) { break; }
                    let b = next_byte()?;
                    seq.push(b);
                    if (b as char).is_ascii_alphabetic() || b == b'~' { break; }
                }
                if seq.starts_with(b"<") && seq.ends_with(b"M") {
                    let nums:Vec<usize>=String::from_utf8_lossy(&seq[1..seq.len()-1]).split(';').filter_map(|s|s.parse().ok()).collect();
                    if let [b,x,y]=nums[..] {return Ok(Key::Mouse(b as u16,x.saturating_sub(1),y.saturating_sub(1)))}
                }
                if seq.starts_with(b"<"){return Ok(Key::Ctrl(' '))}
                match seq.as_slice() {
                    b"A" => Key::Up, b"B" => Key::Down,
                    b"C" => Key::Right, b"D" => Key::Left,
                    b"H" | b"1~" | b"7~" => Key::Home,
                    b"F" | b"4~" | b"8~" => Key::End,
                    b"3~" => Key::Delete,
                    b"5~" => Key::PageUp, b"6~" => Key::PageDown,
                    _ => Key::Escape,
                }
            } else { LOOKAHEAD.set(Some(intro)); Key::Escape }
        }
        b'\t' => Key::Ch('\t'),
        1..=26 => Key::Ctrl((96+b) as char),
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
        print!("\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[0m\x1b[2J\x1b[H");
        io::stdout().flush()?;
        Ok(Self { saved: state })
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        print!("\x1b[?1002l\x1b[?1006l\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l");
        let _ = io::stdout().flush();
        let _ = Command::new("stty").arg(&self.saved).status();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell { c: char, fg: u8, bg: Option<u8>, attr:u8 }

pub struct Screen {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
}
#[derive(Clone, Copy, Debug)]
pub struct Rect { pub x: usize, pub y: usize, pub w: usize, pub h: usize }

impl Screen {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, cells: vec![Cell { c: ' ', fg: 252, bg: None, attr:0 }; width.saturating_mul(height)] }
    }
    fn set(&mut self, x: usize, y: usize, cell: Cell) {
        if x < self.width && y < self.height {
            self.cells[y * self.width + x] = cell;
        }
    }
    pub fn fill(&mut self, rect: Rect, bg: Option<u8>) {
        for y in rect.y..rect.y.saturating_add(rect.h).min(self.height) {
            for x in rect.x..rect.x.saturating_add(rect.w).min(self.width) {
                self.set(x, y, Cell { c: ' ', fg: 252, bg, attr:0 });
            }
        }
    }
    pub fn put(&mut self, x: usize, y: usize, text: &str, fg: u8, bg: Option<u8>, limit: usize) {
        for (i, c) in text.chars().take(limit).enumerate() {
            let c = if c == '\t' { ' ' } else if c.is_control() { '?' } else { c };
            self.set(x + i, y, Cell { c, fg, bg, attr:0 });
        }
    }
    pub fn highlight(&mut self, x: usize, y: usize, fg: u8, bg: u8) {
        if x < self.width && y < self.height {
            let idx = y * self.width + x;
            self.cells[idx].fg = fg;
            self.cells[idx].bg = Some(bg);
        }
    }
    fn attr(&mut self, x:usize, y:usize, n:usize, style:u8) {
        if y>=self.height || x>=self.width {return}
        let a=y*self.width+x;
        for cell in &mut self.cells[a..a+n.min(self.width-x)]{cell.attr=style}
    }
    pub fn strong(&mut self, x:usize, y:usize, n:usize){self.attr(x,y,n,1)}
    pub fn italic(&mut self, x:usize, y:usize, n:usize){self.attr(x,y,n,2)}
    pub fn frame(&mut self, rect: Rect, title: &str, focused: bool) {
        if rect.w < 3 || rect.h < 3 { return; }
        let (tl,tr,bl,br,h,v)=if focused{("┏","┓","┗","┛","━","┃")}else{("╭","╮","╰","╯","─","│")};
        let right=rect.x+rect.w-1;
        let bottom=rect.y+rect.h-1;
        self.fill(rect,None);
        for (x,y,glyph) in [(rect.x,rect.y,tl),(right,rect.y,tr),(rect.x,bottom,bl),(right,bottom,br)]{
            self.put(x,y,glyph,231,None,1);
        }
        for x in rect.x+1..right{
            self.put(x,rect.y,h,231,None,1);
            self.put(x,bottom,h,231,None,1);
        }
        for y in rect.y+1..bottom{
            self.put(rect.x,y,v,231,None,1);
            self.put(right,y,v,231,None,1);
        }
        let limit=rect.w.saturating_sub(4);
        let text:String=title.chars().take(limit.saturating_sub(2)).collect();
        self.put(rect.x+2,rect.y,&format!(" {text} "),231,None,limit);
    }
    pub fn dim(&mut self){
        for c in &mut self.cells {
            c.bg=None; c.attr=0;
            if !"─│╭╮╰╯━┃┏┓┗┛".contains(c.c){c.fg=242}
        }
    }
    pub fn theme(&mut self, theme:&str, accent:u8){
        for c in &mut self.cells {
            if c.bg==Some(121) {
                // Inverted mode labels need contrast even with a custom accent.
                c.bg=Some(if theme=="paper" {24} else {accent});
                c.fg=if theme=="paper" || matches!(accent,0..=6|16..=31|52..=61|88..=96|232..=242){231}else{232};
                continue;
            }
            if c.bg.is_some(){continue}
            // Midnight is the old default. Its palette now uses the terminal background.
            if theme=="paper" {
                c.bg=Some(255);
                c.fg=match c.fg {121|117|116=>24,180|221=>130,108|151=>28,110|111|109=>25,181|183=>90,203=>124,242|243|244|245|246|247=>241,_=>234};
            }else{
                if c.fg==121 {c.fg=accent}
                else if c.fg==108 && theme=="midnight" {c.fg=109}
                else if c.fg==181 && theme=="terminal"{c.fg=183}
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn row_text(&self, y:usize)->String {
        self.cells[y*self.width..(y+1)*self.width].iter().map(|c|c.c).collect()
    }
    #[cfg(test)]
    fn ansi_row(cells:&[Cell], line:&mut String){ Self::paint_row(cells,line,false) }
    fn paint_row(cells: &[Cell], line: &mut String, rgb:bool) {
        use std::fmt::Write as _;
        let mut style = None;
        let mut attr=0;
        for c in cells {
            if attr!=c.attr {
                if attr&1 != c.attr&1 {line.push_str(if c.attr&1!=0 {"\x1b[1m"}else{"\x1b[22m"})}
                if attr&2 != c.attr&2 {line.push_str(if c.attr&2!=0 {"\x1b[3m"}else{"\x1b[23m"})}
                attr=c.attr;
            }
            if style != Some((c.fg, c.bg)) {
                if rgb {
                    fn channel(line:&mut String,layer:u8,index:u8){
                        if let Some(hex)=palette(index){
                            let (r,g,b)=(hex>>16,(hex>>8)&255,hex&255);
                            write!(line,"{layer};2;{r};{g};{b}").unwrap();
                        } else {write!(line,"{layer};5;{index}").unwrap();}
                    }
                    line.push_str("\x1b[");
                    channel(line,38,c.fg);
                    line.push(';');
                    if let Some(bg)=c.bg{channel(line,48,bg)}else{line.push_str("49")}
                    line.push('m')
                }else{
                    match c.bg {
                        Some(bg) => write!(line, "\x1b[38;5;{};48;5;{}m", c.fg, bg),
                        None => write!(line, "\x1b[38;5;{};49m", c.fg),
                    }.expect("writing to a String");
                }
                style = Some((c.fg, c.bg));
            }
            line.push(c.c);
        }
        line.push_str("\x1b[0m");
    }
}

// One palette for source text, the picker and the mode line. The underlying
// terminal canvas stays on ANSI 49. Other terminals use the 256-colour indices.
fn palette(i:u8)->Option<u32>{
    Some(match i{
        231=>0xf2f4ff, 232=>0x101521, 235=>0x1c2438, 237=>0x29354d,
        242=>0x465269, 243=>0x586884, 244=>0x697b99, 245=>0x7889a7,
        246=>0x8795b2,247=>0x94a2bc,249=>0xa2b0cd,250=>0xb3bed6,
        252=>0xc2cce2,253=>0xd5dcf2,108=>0x8997af,109=>0x85a4ba,
        110=>0x80b6d9,111=>0x88adff,117=>0x91caff,116=>0x7ad5ca,
        140=>0xad91e6,147=>0xabb9ff,153=>0xa6c8ff,151=>0xb4db92,
        180=>0xffab7b,181|183=>0xc79afa,203=>0xff828f,221=>0xf4c678,
        215=>0xf1a58b, 218=>0xf5ace4, _=>return None,
    })
}
pub struct Renderer {
    rgb:bool,
    before: Vec<Cell>,
    size: (usize, usize),
    output: String,
}
impl Renderer {
    pub fn new() -> Self {
        let rgb=std::env::var("COLORTERM").is_ok_and(|v|matches!(v.as_str(),"truecolor"|"24bit"))
            || std::env::var("TERM").is_ok_and(|v|v=="xterm-kitty" || v.ends_with("-direct"));
        Self { rgb, before: Vec::new(), size: (0, 0), output: String::new() }
    }
    fn update(&mut self, screen: Screen) {
        use std::fmt::Write as _;
        let size = (screen.width, screen.height);
        let resized = self.size != size;
        self.output.clear();
        if resized {
            self.output.push_str("\x1b[0m\x1b[2J");
        }
        for (y, row) in screen.cells.chunks(screen.width.max(1)).enumerate() {
            let start = y * screen.width;
            if !resized && self.before.get(start..start + row.len()) == Some(row) {
                continue;
            }
            write!(self.output, "\x1b[{};1H", y + 1).expect("writing to a String");
            Screen::paint_row(row, &mut self.output,self.rgb);
        }
        self.size = size;
        self.before = screen.cells;
    }
    pub fn draw(&mut self, screen: Screen) -> io::Result<()> {
        self.update(screen);
        if self.output.is_empty() { return Ok(()); }
        let mut out = io::stdout().lock();
        out.write_all(self.output.as_bytes())?;
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_shortcut_is_processed_before_polling() {
        LOOKAHEAD.set(Some(b'2'));
        assert_eq!(next_event((80,24)).unwrap(), Some(Key::Ch('2')));
        assert_eq!(LOOKAHEAD.get(), None);
    }
    #[test]
    fn unchanged_rows_emit_no_bytes_and_resize_repaints() {
        let mut renderer = Renderer::new();
        renderer.update(Screen::new(4, 2));
        renderer.update(Screen::new(4, 2));
        assert!(renderer.output.is_empty());
        let mut changed = Screen::new(4, 2);
        changed.put(0, 1, "x", 231, None, 1);
        renderer.update(changed);
        assert!(renderer.output.starts_with("\x1b[2;1H"));
        assert!(!renderer.output.contains("\x1b[1;1H"));
        renderer.update(Screen::new(2, 4));
        assert!(renderer.output.contains("\x1b[2J"));
    }

    #[test]
    fn frames_are_white_on_the_terminal_background() {
        for focused in [false, true] {
            let mut screen = Screen::new(12, 4);
            screen.frame(Rect { x: 0, y: 0, w: 12, h: 4 }, "Pane", focused);
            for cell in &screen.cells {
                assert_eq!(cell.bg, None);
                if "─│╭╮╰╯━┃┏┓┗┛".contains(cell.c) {
                    assert_eq!(cell.fg, 231);
                }
            }
            screen.highlight(1, 1, 232, 110);
            let mut row = String::new();
            Screen::ansi_row(&screen.cells[12..24], &mut row);
            assert!(row.contains("\x1b[38;5;232;48;5;110m \x1b[38;5;252;49m"));
        }
    }

    #[test]
    fn old_accent_cannot_recolor_borders(){
        for theme in ["terminal","midnight"]{
            for focused in [false,true]{
                let mut s=Screen::new(30,8);
                s.frame(Rect{x:0,y:0,w:30,h:8},"2 Rust",focused);
                s.theme(theme,121);
                assert!(s.cells.iter().all(|c|c.bg.is_none()));
                assert_eq!(s.cells[0].c,if focused{'┏'}else{'╭'});
                assert!(s.cells.iter().filter(|c|c.c!=' ').all(|c|c.fg==231));
                let mut row=String::new();
                Screen::ansi_row(&s.cells[..30],&mut row);
                assert!(row.contains("38;5;231;49m"));
                assert!(!row.contains("48;5;"));
            }
        }
    }
}


#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn styles_restore_weight_slant_and_default_background() {
        let mut s=Screen::new(4,1);
        s.put(0,0,"code",117,None,4);
        s.strong(0,0,1);s.italic(1,0,1);
        for rgb in [true,false]{
            let mut out=String::new();
            Screen::paint_row(&s.cells,&mut out,rgb);
            assert!(out.contains("\x1b[22m") && out.contains("\x1b[23m"));
            assert!(out.contains(";49m") && !out.contains(";48;"));
            assert_eq!(out.contains("38;2;"),rgb);
            assert!(out.ends_with("\x1b[0m"))
        }
    }
}
