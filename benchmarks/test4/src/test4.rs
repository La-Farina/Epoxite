use std::io::{self, Read};

struct Summary {
    bins: [u64; 8],
    count: u64,
    runs: u64,
    longest: u64,
    current: u64,
    previous: Option<u8>,
    hash: u32,
}

impl Summary {
    fn add(&mut self, byte: u8) {
        self.bins[usize::from(byte >> 5)] += 1;
        if self.previous == Some(byte) {
            self.current += 1;
        } else {
            self.runs += 1;
            self.current = 1;
        }
        self.previous = Some(byte);
        self.longest = self.longest.max(self.current);
        self.count += 1;
        self.hash = (self.hash ^ u32::from(byte)).rotate_left(5).wrapping_add(0x9e3779b9);
    }
}

fn main() -> io::Result<()> {
    let mut s = Summary {
        bins: [0; 8], count: 0, runs: 0, longest: 0, current: 0,
        previous: None, hash: 0x243f6a88,
    };
    let mut input = io::stdin().lock();
    let mut buf = [0; 4096];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 { break; }
        for &byte in &buf[..n] { s.add(byte); }
    }
    print!("{} {} {} {:08x}", s.count, s.runs, s.longest, s.hash);
    for value in s.bins { print!(" {value}"); }
    println!();
    Ok(())
}
