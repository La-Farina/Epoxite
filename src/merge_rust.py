"""Generate one standalone Rust program for matching AArch64 Test 4 inputs."""
import argparse
import hashlib
import struct
import sys
from pathlib import Path

api = {"__name__": "epoxite_analysis"}
exec(compile(sys.argv.pop(1), "<epoxite-analysis>", "exec"), api)


def c_debug(data):
    # Guard the startup and called update as well as main. Only the extracted
    # immediates, build ID and non-loaded section-table metadata may vary.
    if len(data) < 0x10010:
        return None
    image = bytearray(data[:0xd3c])
    image[40:48] = bytes(8)
    image[58:64] = bytes(6)
    note = image.find(bytes.fromhex("040000001400000003000000474e5500"), 64, 1024)
    if note < 0:
        return None
    image[note+16:note+36] = bytes(20)
    def field(pc, shift, mask):
        word, = struct.unpack_from("<I", image, pc)
        struct.pack_into("<I", image, pc, word & ~(mask << shift))
        return (word >> shift) & mask
    rotation = field(0x964 + 4*58, 10, 31)
    increment = field(0x964 + 4*59, 5, 65535) | (field(0x964 + 4*60, 5, 65535) << 16)
    for i in (18, 19, 21):
        field(0xa70 + 4*i, 5, 65535)
    signature = hashlib.sha256(image + data[0xfd50:0x10010]).hexdigest()
    if signature != "039d85d88bd8035a9e1eed533066e2a47ef286def6058b58f94ae2575646c79b":
        return None
    result = api["recover"](data, 0xa70)
    if result and result[0] == 0x964:
        _, seed, previous = result
        return seed, previous, increment, rotation


def identify(data):
    if len(data) < 64 or data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\xb7\x00":
        return None
    go = api["recover_go"](data)
    if go:
        _, previous, seed, increment, right = go
        return "go", seed, previous, increment, right
    rust = api["recover_rust"](data)
    if rust:
        _, _, seed, increment, left = rust
        return "rust", seed, 256, increment, -left % 32
    cpp = api["recover_cpp"](data) or api["recover_cpp_release"](data)
    if cpp:
        return ("cpp", *cpp)
    c = c_debug(data) or api["recover"](data, None)
    if c:
        return ("c", *c)
    return None


CORE = '''// Shared Test 4 byte-summary algorithm recovered by Epoxite.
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
        Self { hash: SEED, previous: PREVIOUS, ..Self::default() }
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
        self.hash = (self.hash ^ u32::from(byte)).rotate_left(ROTATION).wrapping_add(INCREMENT);
    }
}
'''

STREAM = '''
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
'''

C_MAIN = '''
use std::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    static mut stdin: *mut c_void;
    fn getchar() -> c_int;
    fn ferror(stream: *mut c_void) -> c_int;
    fn printf(format: *const c_char, ...) -> c_int;
    fn puts(text: *const c_char) -> c_int;
}

fn main() {
    let mut state = Summary::new();
    unsafe {
        loop {
            let input = getchar();
            if input == -1 { break; }
            state.add(input as u8);
        }
        if ferror(stdin) != 0 { std::process::exit(1); }
        printf(c"%lu %lu %lu %08x".as_ptr(), state.count, state.runs, state.longest, state.hash);
        for bin in state.bins { printf(c" %lu".as_ptr(), bin); }
        if puts(c"".as_ptr()) == -1 { std::process::exit(1); }
    }
}
'''

MAINS = {
    "rust": '''
fn main() -> io::Result<()> {
    write_summary(&summarize()?)
}
''',
    "cpp": '''
fn main() {
    if summarize().and_then(|state| write_summary(&state)).is_err() {
        std::process::exit(1);
    }
}
''',
    "go": '''
fn main() {
    let state = summarize().unwrap_or_else(|_| std::process::exit(1));
    let _ = write_summary(&state);
}
''',
}


def run():
    parser = argparse.ArgumentParser(prog="epoxite --merge-rust", description=__doc__)
    parser.add_argument("--io", choices=["rust", "c", "cpp", "go"], default="rust",
                        help="I/O convention for the shared program (default: rust)")
    parser.add_argument("-o", "--output", type=Path, help="create a new .rs file (default: stdout)")
    parser.add_argument("binaries", nargs="+", type=Path)
    args = parser.parse_args()
    if len(args.binaries) < 2:
        parser.error("supply at least two binaries")
    reference = None
    for path in args.binaries:
        try:
            result = identify(path.read_bytes())
        except (ValueError, IndexError, struct.error):
            result = None
        if result is None:
            parser.error(f"{path}: unsupported executable layout")
        _, seed, previous, increment, right = result
        key = (seed, previous if previous < 256 else None, increment, -right % 32)
        if reference is None:
            reference = key
        elif key != reference:
            fields = ("hash seed", "initial previous byte", "hash increment", "rotation")
            diff = ", ".join(name for name, a, b in zip(fields, reference, key) if a != b)
            parser.error(f"{path}: disagrees with {args.binaries[0]} on {diff}")
    seed, previous, increment, left = reference
    source = CORE.replace("SEED", f"0x{seed:08x}").replace("INCREMENT", f"0x{increment:08x}")
    source = source.replace("ROTATION", str(left)).replace("PREVIOUS", "None" if previous is None else f"Some({previous})")
    source += C_MAIN if args.io == "c" else STREAM + MAINS[args.io]
    if args.output is None:
        sys.stdout.write(source)
    else:
        with args.output.open("x", encoding="utf-8") as output:
            try:
                output.write(source)
                output.flush()
            except OSError:
                args.output.unlink(missing_ok=True)
                raise


try:
    run()
except OSError as error:
    sys.exit(f"epoxite --merge-rust: {error}")
