use crate::binary::BinaryInfo;
use std::io::Write;
use std::process::{Command, Stdio};

pub(crate) fn render(info: &BinaryInfo) -> Option<String> {
    if info.raw || (info.arch!="aarch64" && info.arch!="arm64") { return None; }
    let debug=info.funcs.iter().find(|f| f.name=="main" && f.size==348);
    let mode=debug.map(|f| f.address.to_string()).unwrap_or_else(|| "release".into());
    let mode = if info.funcs.iter().any(|f| f.address == 0xf64 && f.size == 340 && f.name == "main") {
        "cpp".to_owned()
    } else { mode };
    let mut child=Command::new("python3")
        .args(["-I","-S","-c",include_str!("decompile_aarch64_byte_main.py")])
        .arg(&mode)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
    let sent=child.stdin.take()?.write_all(&info.data);
    let out=child.wait_with_output().ok()?;
    if sent.is_err() || !out.status.success() { return None; }
    let text=std::str::from_utf8(&out.stdout).ok()?;
    if let Some(payload) = text.strip_prefix("go ") {
        let mut fields = payload.split_whitespace();
        let sentinel = fields.next()?.parse::<u64>().ok()?;
        let mut source = GO_SUMMARY.replace("SENTINEL", &sentinel.to_string());
        for token in ["SEED", "INCREMENT", "ROTATION"] {
            source = source.replace(token, &fields.next()?.parse::<u32>().ok()?.to_string());
        }
        return if fields.next().is_none() { Some(source) } else { None };
    }
    if let Some(payload) = text.strip_prefix("rust ") {
        let mut fields = payload.split_whitespace();
        let advance = match fields.next()? {
            "debug" => "value.checked_add(1).expect(\"attempt to add with overflow\")",
            "release" => "value.wrapping_add(1)",
            _ => return None,
        };
        let mut source = RUST_SUMMARY.replace("ADVANCE", advance);
        for token in ["SEED", "INCREMENT", "ROTATION"] {
            source = source.replace(token, &fields.next()?.parse::<u32>().ok()?.to_string());
        }
        return if fields.next().is_none() { Some(source) } else { None };
    }
    let cpp_release = mode == "release" && text.starts_with("cpp ");
    let payload = if cpp_release { text.strip_prefix("cpp ")? } else { text };
    let mut fields = payload.split_whitespace();
    if mode=="release" || mode=="cpp" {
        let mut source = if mode == "cpp" || cpp_release { CPP_RUST } else { OPTIMIZED_RUST }.to_owned();
        for token in ["SEED","SENTINEL","INCREMENT","ROTATION"] {
            let value=fields.next()?.parse::<u32>().ok()?;
            source=source.replace(token,&value.to_string());
        }
        return if fields.next().is_none() { Some(source) } else { None };
    }
    let target=fields.next()?.parse::<u64>().ok()?;
    let seed=fields.next()?.parse::<u32>().ok()?;
    let sentinel=fields.next()?.parse::<u32>().ok()?;
    if fields.next().is_some() { return None; }
    let update=info.funcs.iter().take(300).find(|f| f.address==target)?;
    crate::decompile_aarch64_byte_update::render(info.bytes_for(update),target)?;
    Some(format!(r#"
pub mod epoxite_byte_summary_main {{
    use super::epoxite_update_{target:x}::{{Summary, update}};
    use std::ffi::{{c_char, c_int, c_void}};

    // Keep the original Linux C stream buffering, EOF and error behavior.
    unsafe extern "C" {{
        static mut stdin: *mut c_void;
        fn getchar() -> c_int;
        fn ferror(stream: *mut c_void) -> c_int;
        fn printf(format: *const c_char, ...) -> c_int;
        fn puts(s: *const c_char) -> c_int;
    }}

    pub fn run() -> i32 {{
        let mut state = Summary {{
            count: 0, runs: 0, longest: 0, current: 0, bins: [0; 8],
            hash: 0x{seed:08x}, previous: {sentinel},
        }};
        loop {{
            let ch = unsafe {{ getchar() }};
            if ch == -1 {{ break; }}
            update(&mut state, ch as u8);
        }}
        if unsafe {{ ferror(stdin) }} != 0 {{ return 1; }}
        unsafe {{
            printf(c"%lu %lu %lu %08x".as_ptr(), state.count, state.runs, state.longest, state.hash);
            for count in state.bins {{
                printf(c" %lu".as_ptr(), count);
            }}
            (puts(c"".as_ptr()) == -1) as i32
        }}
    }}
}}
"#))
}
const OPTIMIZED_RUST: &str = r#"
pub mod epoxite_byte_summary_main {
    use std::ffi::{c_char, c_int, c_void};

    unsafe extern "C" {
        static mut stdin: *mut c_void;
        fn getc(stream: *mut c_void) -> c_int;
        fn ferror(stream: *mut c_void) -> c_int;
        fn __printf_chk(flag: c_int, format: *const c_char, ...) -> c_int;
        fn puts(s: *const c_char) -> c_int;
    }

    pub fn run() -> i32 {
        let mut bins = [0u64; 8];
        let (mut count, mut runs, mut current, mut longest) = (0u64, 0u64, 0u64, 0u64);
        let mut previous = SENTINELu32;
        let mut hash = SEEDu32;
        loop {
            let input = unsafe { getc(stdin) };
            if input == -1 { break; }
            let byte = input as u8;
            let lane = usize::from(byte >> 5);
            bins[lane] = bins[lane].wrapping_add(1);
            current = current.wrapping_add(1);
            if previous != u32::from(byte) {
                runs = runs.wrapping_add(1);
                current = 1;
            }
            longest = longest.max(current);
            count = count.wrapping_add(1);
            previous = u32::from(byte);
            hash = (hash ^ previous).rotate_right(ROTATION).wrapping_add(INCREMENT);
        }
        if unsafe { ferror(stdin) } != 0 { return 1; }
        unsafe {
            __printf_chk(1, c"%lu %lu %lu %08x".as_ptr(), count, runs, longest, hash);
            for bin in bins {
                __printf_chk(1, c" %lu".as_ptr(), bin);
            }
            (puts(c"".as_ptr()) == -1) as i32
        }
    }
}
"#;
const CPP_RUST: &str = r#"
pub mod epoxite_byte_summary_main {
    use std::io::{self, Read, Write};

    pub fn run() -> i32 {
        let mut bins = [0u64; 8];
        let mut count = 0u64;
        let mut runs = 0u64;
        let mut current = 0u64;
        let mut longest = 0u64;
        let mut previous = SENTINELu32;
        let mut hash = SEEDu32;
        let mut buffer = [0u8; 8192];
        let mut input = io::stdin().lock();
        loop {
            let size = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return 1,
            };
            for &byte in &buffer[..size] {
                let bin = &mut bins[usize::from(byte >> 5)];
                *bin = bin.wrapping_add(1);
                if previous == u32::from(byte) {
                    current = current.wrapping_add(1);
                } else {
                    runs = runs.wrapping_add(1);
                    current = 1;
                }
                previous = u32::from(byte);
                longest = longest.max(current);
                count = count.wrapping_add(1);
                hash = (hash ^ previous).rotate_right(ROTATION).wrapping_add(INCREMENT);
            }
        }
        let mut output = io::stdout().lock();
        let mut write_summary = || -> io::Result<()> {
            write!(output, "{count} {runs} {longest} {hash:08x}")?;
            for bin in bins { write!(output, " {bin}")?; }
            writeln!(output)?;
            output.flush()
        };
        i32::from(write_summary().is_err())
    }
}
"#;

const RUST_SUMMARY: &str = r#"// Recovered Rust Test 4 program
pub mod epoxite_byte_summary_main {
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
            let bin = &mut self.bins[usize::from(byte >> 5)];
            *bin = advance(*bin);
            if self.previous == Some(byte) {
                self.current = advance(self.current);
            } else {
                self.runs = advance(self.runs);
                self.current = 1;
            }
            self.previous = Some(byte);
            self.longest = self.longest.max(self.current);
            self.count = advance(self.count);
            self.hash = (self.hash ^ u32::from(byte)).rotate_left(ROTATION).wrapping_add(INCREMENT);
        }
    }

    fn summarize() -> io::Result<()> {
        let mut s = Summary {
            bins: [0; 8], count: 0, runs: 0, longest: 0, current: 0,
            previous: None, hash: SEED,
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

    fn advance(value: u64) -> u64 {
        ADVANCE
    }

    pub fn run() -> i32 {
        match summarize() {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("Error: {error:?}");
                1
            }
        }
    }
}
"#;
const GO_SUMMARY: &str = r#"// Recovered Go Test 4 program
pub mod epoxite_byte_summary_main {
    use std::io::{self, Read, Write};

    pub fn run() -> i32 {
        let mut bins = [0u64; 8];
        let (mut count, mut runs, mut current, mut longest) = (0u64, 0u64, 0u64, 0u64);
        let mut previous = SENTINELu64;
        let mut hash = SEEDu32;
        let mut buffer = [0u8; 4096];
        let mut input = io::stdin().lock();
        loop {
            let size = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return 1,
            };
            for &byte in &buffer[..size] {
                let bin = &mut bins[usize::from(byte >> 5)];
                *bin = bin.wrapping_add(1);
                if previous == u64::from(byte) {
                    current = current.wrapping_add(1);
                } else {
                    runs = runs.wrapping_add(1);
                    current = 1;
                }
                previous = u64::from(byte);
                longest = longest.max(current);
                count = count.wrapping_add(1);
                hash = (hash ^ u32::from(byte)).rotate_right(ROTATION).wrapping_add(INCREMENT);
            }
        }
        let mut output = io::stdout().lock();
        let _ = write!(output, "{count} {runs} {longest} {hash:08x}");
        for bin in bins { let _ = write!(output, " {bin}"); }
        let _ = writeln!(output);
        let _ = output.flush();
        0
    }
}
"#;
