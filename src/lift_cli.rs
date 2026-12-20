//! Reconstruct bounded acyclic argc/argv programs. A path is accepted only if
//! each argument access is guarded and each opened file is checked and closed.
//! This pass only examines code and read-only literals. It never opens a path.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileState {
    None,
    Pending,
    Open,
    Closed,
}
#[derive(Clone)]
struct Path {
    s: State,
    file: FileState,
    count: Option<usize>,
    read: bool,
}
#[derive(Clone, Copy)]
enum Check {
    Count(usize),
    Null,
    Eof,
}
struct Walk<'a, 'b> {
    g: &'a Graph,
    im: &'a Image<'b>,
    budget: u32,
    used: bool,
    files: bool,
}
impl Walk<'_, '_> {
    fn walk(&mut self, mut p: Path, mut pc: u64, depth: usize) -> Option<String> {
        if depth > 5 {
            return None;
        }
        let mut out = String::new();
        let mut test = None;
        loop {
            self.budget = self.budget.checked_sub(1)?;
            let i = self.g.map.get(&pc)?;
            let s = &mut p.s;
            match &i.flow {
                Flow::Next => match &i.action {
                    Action::Assign(None, 32, Bin(Sub, a, b), true) if matches!(**a,RegIn(r) if s.regs[r as usize]==Argc) =>
                    {
                        let K(n @ 1..=64) = **b else { return None };
                        test = Some(Check::Count(n as usize))
                    }
                    // x86-64 uses CMP -1. AArch64 normally uses CMN #1.
                    Action::Assign(None, 32, Bin(op, a, b), true) if matches!(**a,RegIn(r) if s.regs[r as usize]==InputByte) =>
                    {
                        let K(n) = **b else { return None };
                        if !matches!((op, n as u32), (Sub, u32::MAX) | (Add, 1)) {
                            return None;
                        }
                        test = Some(Check::Eof);
                    }
                    // A discarded push reserves one slot for SysV call alignment.
                    Action::Push(0) if !s.arm && s.sp >= -4088 => {
                        s.sp -= 8;
                    }
                    Action::Assign(None, 64, Bin(And, a, b), true)
                        if a == b && matches!(**a,RegIn(r) if s.regs[r as usize]==Handle) =>
                    {
                        test = Some(Check::Null)
                    }
                    _ if i.load.is_some() && !matches!(i.action, Action::Save { .. }) => {
                        let l = i.load?;
                        if s.regs[l.base as usize] != Argv
                            || l.bits != 64
                            || l.post != 0
                            || l.index.is_some()
                            || l.op.is_some()
                            || l.pair.is_some()
                            || l.offset < 0
                            || l.offset % 8 != 0
                        {
                            return None;
                        }
                        let index = l.offset as usize / 8;
                        if index >= p.count? {
                            return None;
                        }
                        s.assign(l.dst, Argument(index))?;
                        self.used = true
                    }
                    _ => {
                        if matches!(i.action, Action::Assign(_, _, _, true)) {
                            test = None
                        }
                        let after = matches!(i.action,Action::Assign(_,64,Bin(Add,_,_),_) if i.written.contains(&if s.arm{31}else{4}))
                            || matches!(i.action, Action::Pop(_) | Action::Save { load: true, .. });
                        s.step(i, false, after)?;
                    }
                },
                Flow::Jump(t)
                    if i.indirect.is_none()
                        && *t > pc
                        && matches!(i.action, Action::Nop)
                        && i.text.is_empty() =>
                {
                    pc = *t;
                    test = None;
                    continue;
                }
                Flow::Branch(c, t) if *t > pc => {
                    let (check, equal) = match i.action {
                        Action::Zero(r, 64, eq) if s.regs[r as usize] == Handle => {
                            (Check::Null, eq)
                        }
                        Action::Nop => (
                            test?,
                            match plain::condition(c)? {
                                4 => true,
                                5 => false,
                                _ => return None,
                            },
                        ),
                        _ => return None,
                    };
                    let (yes, no) = if equal { (*t, i.next) } else { (i.next, *t) };
                    let mut bad = p.clone();
                    let (guard, fail, success) = match check {
                        Check::Count(n) if p.count.is_none() => {
                            p.count = Some(n);
                            (format!("args.len() != {n}"), no, yes)
                        }
                        Check::Eof if p.read => ("byte == -1".into(), yes, no),
                        Check::Null if p.file == FileState::Pending => {
                            bad.file = FileState::Closed;
                            p.file = FileState::Open;
                            ("file.is_err()".into(), yes, no)
                        }
                        _ => return None,
                    };
                    let failure = self.walk(bad, fail, depth + 1)?;
                    let success = self.walk(p, success, depth + 1)?;
                    writeln!(out, "if {guard} {{").ok()?;
                    for line in failure.lines() {
                        writeln!(out, "    {line}").ok()?;
                    }
                    writeln!(out, "}}").ok()?;
                    out.push_str(&success);
                    return Some(out);
                }
                Flow::Call(t) => {
                    if !matches!(i.action, Action::Nop)
                        || !i.text.is_empty()
                        || s.arm && !s.saved.values().any(|r| *r == 30)
                        || !s.arm && s.sp.rem_euclid(16) != 8
                    {
                        return None;
                    }
                    let args = s.args();
                    let (name, _) = self.im.import_target(*t, i)?;
                    let mut result = Unknown;
                    match name {
                        "fopen" | "fopen64" if p.file == FileState::None => {
                            let Argument(k) = args[0] else { return None };
                            let Address(text) = args[1] else { return None };
                            if !matches!(self.im.readonly_string(text)?, "r" | "rb") {
                                return None;
                            }
                            writeln!(out, "let file = std::fs::File::open(&args[{k}]);").ok()?;
                            p.file = FileState::Pending;
                            self.files = true;
                            result = Handle;
                        }
                        "strlen" => {
                            let Argument(k) = args[0] else { return None };
                            result = ArgBytes(k);
                        }
                        "fgetc" | "getc"
                            if args[0] == Handle && p.file == FileState::Open && !p.read =>
                        {
                            // The null guard has already exited on open failure.
                            // Preserve fgetc's -1 on either EOF or a read error.
                            out.push_str("let mut buf = [0u8; 1];\nlet mut input = file.as_ref().unwrap();\n");
                            out.push_str("let byte = match std::io::Read::read(&mut input, &mut buf) {\n    Ok(1) => i32::from(buf[0]),\n    _ => -1,\n};\n");
                            p.read = true;
                            result = InputByte;
                        }
                        "putchar" if args[0] == InputByte && p.read => {
                            out.push_str("let _ = std::io::Write::write_all(&mut std::io::stdout(), &[byte as u8]);\n");
                        }
                        "fclose" if args[0] == Handle && p.file == FileState::Open => {
                            writeln!(out, "drop(file);").ok()?;
                            p.file = FileState::Closed;
                        }
                        "puts" => match args[0] {
                            Argument(k) => {
                                writeln!(out,"let _ = std::io::Write::write_all(&mut std::io::stdout(), args[{k}].as_encoded_bytes());").ok()?;
                                writeln!(out,"let _ = std::io::Write::write_all(&mut std::io::stdout(), b\"\\n\");").ok()?;
                            }
                            Address(at) => {
                                let txt = self.im.readonly_string(at)?;
                                writeln!(out, "println!(\"{{}}\", {txt:?});").ok()?;
                            }
                            _ => return None,
                        },
                        _ => return None,
                    }
                    s.kill_callers();
                    s.regs[0] = result;
                    test = None;
                }
                Flow::Return
                    if s.sp == 0
                        && s.saved.is_empty()
                        && matches!(p.file, FileState::None | FileState::Closed)
                        && matches!(i.action, Action::Nop) =>
                {
                    match s.regs[0] {
                        Number(n) => writeln!(out, "return {};", n as i32).ok()?,
                        InputByte if p.read => writeln!(out, "return byte;").ok()?,
                        ArgBytes(k) => {
                            writeln!(out, "return args[{k}].as_encoded_bytes().len() as i32;")
                                .ok()?
                        }
                        _ => return None,
                    }
                    return Some(out);
                }
                _ => return None,
            }
            pc = i.next;
        }
    }
}
pub(super) fn recover(im: &Image, g: &Graph) -> Option<Launcher> {
    if im.abi > 1
        || g.map.len() > 120
        || !g
            .map
            .values()
            .any(|i| i.load.is_some() && matches!(i.flow, Flow::Next))
    {
        return None;
    }
    let mut s = State::new(im.abi);
    s.regs[if s.arm { 0 } else { 7 }] = Argc;
    s.regs[if s.arm { 1 } else { 6 }] = Argv;
    let mut walk = Walk {
        g,
        im,
        budget: 256,
        used: false,
        files: false,
    };
    let path = Path {
        s,
        file: FileState::None,
        count: None,
        read: false,
    };
    let code = walk.walk(path, g.start, 0)?;
    if !walk.used {
        return None;
    }
    let mut body = String::from("    let args: Vec<_> = std::env::args_os().collect();\n");
    for l in code.lines() {
        writeln!(body, "    {l}").ok()?;
    }
    let entry = format!("pub fn main() -> i32 {{\n{body}}}\n");
    let nested = body
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    Some(Launcher {
        helper: String::new(),
        body: format!("    fn run() -> i32 {{\n{nested}    }}\n    std::process::exit(run());\n"),
        entry,
        detail: if walk.files {
            "checked arguments and read-only file access"
        } else {
            "checked arguments and console output"
        }
        .into(),
    })
}
