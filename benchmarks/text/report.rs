#[allow(unused_imports)]
use std::io::{self, Read};

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Mode {
    Short = 1,
    Full = 2,
}

#[repr(C)]
pub struct Limits {
    pub width: u32,
    pub mode: Mode,
}

#[no_mangle]
#[inline(never)]
pub fn exceeds(limit: &Limits, actual: u32) -> bool {
    limit.mode as u8 == 2 && actual > limit.width
}

#[no_mangle]
#[inline(never)]
pub fn longest_line(s: &str) -> usize {
    s.lines().map(str::len).max().unwrap_or_default()
}
#[no_mangle]
#[inline(never)]
pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}
#[no_mangle]
#[inline(never)]
pub fn count_tabs(s: &[u8]) -> usize {
    s.iter().filter(|&&b| b == b'\t').count()
}
#[no_mangle]
#[inline(never)]
pub fn guarded(n: u32) -> u32 {
    if n > 10000 {
        return 77;
    }
    let mut total = 7u32;
    for _ in 0..n {
        total = total.rotate_left(5) ^ 123;
    }
    total
}
fn main() -> io::Result<()> {
    let mut s = String::new();
    if let Some(path) = std::env::args_os().nth(1) {
        s = std::fs::read_to_string(path)?
    } else {
        io::stdin().read_to_string(&mut s)?;
    }
    let width = longest_line(&s);
    let limit = Limits {
        width: 80,
        mode: Mode::Full,
    };
    let tabs = count_tabs(s.as_bytes());
    println!(
        "{} {} {} {} {}",
        width,
        word_count(&s),
        tabs,
        exceeds(&limit, width as u32),
        guarded(tabs as u32)
    );
    Ok(())
}
