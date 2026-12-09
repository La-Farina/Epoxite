// Shared Test 4 byte-summary algorithm recovered by Epoxite.
#[derive(Default)]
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
    fn new() -> Self {
        Self { hash: 0x243f6a88, previous: None, ..Self::default() }
    }

    fn add(&mut self, byte: u8) {
        let bin = &mut self.bins[usize::from(byte >> 5)];
        *bin = bin.wrapping_add(1);
        self.count = self.count.wrapping_add(1);
        if self.previous == Some(byte) {
            self.current = self.current.wrapping_add(1);
        } else {
            self.runs = self.runs.wrapping_add(1);
            self.current = 1;
        }
        self.previous = Some(byte);
        self.longest = self.longest.max(self.current);
        self.hash = (self.hash ^ u32::from(byte)).rotate_left(5).wrapping_add(0x9e3779b9);
    }
}

use std::io::{self, Read, Write};

fn summarize() -> io::Result<Summary> {
    let mut state = Summary::new();
    let mut buffer = [0u8; 4096];
    let mut input = io::stdin().lock();
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return Ok(state),
            Ok(n) => {
                for &byte in &buffer[..n] { state.add(byte); }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

fn write_summary(state: &Summary) -> io::Result<()> {
    let mut out = io::stdout().lock();
    write!(out, "{} {} {} {:08x}", state.count, state.runs, state.longest, state.hash)?;
    for bin in state.bins { write!(out, " {bin}")?; }
    writeln!(out)?;
    out.flush()
}

fn main() -> io::Result<()> {
    write_summary(&summarize()?)
}
