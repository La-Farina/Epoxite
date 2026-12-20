//! Recover a bounded count-up main with one scalar helper call and one
//! printf-family call per iteration. No dependence on symbol names for the
//! helper, absolute file offsets, a canned loop count or a particular format.
use super::*;
#[path = "lift_cli.rs"]
mod cli;
use plain::E::{self, Bin, RegIn, K};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Value {
    #[default]
    Unknown,
    Number(u64),
    Address(u64),
    Index,
    Successor,
    Output,
    Computed(usize),
    Argc,
    Argv,
    Argument(usize),
    Handle,
    InputByte,
    ArgBytes(usize),
}
use Value::*;

// Reconstruct the Rust literal, escaping both Rust syntax and format braces.
// Unrecognized conversions, widths, missing arguments or invalid text fail.
fn print_statement(fmt: &str, values: &[Value]) -> Option<String> {
    format_output(fmt, values, true)
}
fn format_output(fmt: &str, values: &[Value], require_output: bool) -> Option<String> {
    let (mac, s) = if let Some(line) = fmt.strip_suffix('\n') {
        ("println", line)
    } else {
        ("print", fmt)
    };
    let mut args = values.iter();
    let mut pattern = String::new();
    let mut list = String::new();
    let mut chars = s.chars();
    let mut used = false;
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {
                pattern.push(c);
                pattern.push(c)
            }
            '%' => {
                let code = chars.next()?;
                if code == '%' {
                    pattern.push('%');
                    continue;
                }
                let arg = match args.next()? {
                    Index => "i".to_owned(),
                    Output => {
                        used = true;
                        "value".to_owned()
                    }
                    Computed(k) if !require_output => format!("value_{k}"),
                    Number(x) => format!("{}u32", *x as u32),
                    _ => return None,
                };
                pattern.push_str(match code {
                    'u' | 'd' | 'i' => "{}",
                    'x' => "{:x}",
                    'X' => "{:X}",
                    _ => return None,
                });
                list.push_str(", ");
                list.push_str(&arg);
                if matches!(code, 'd' | 'i') {
                    list.push_str(" as i32")
                }
            }
            _ => pattern.push(c),
        }
    }
    (used || !require_output).then(|| format!("{mac}!({pattern:?}{list});"))
}

#[derive(Clone)]
struct State {
    arm: bool,
    cdecl: bool,
    slots: BTreeMap<i64, Value>,
    sp: i64,
    saved: BTreeMap<i64, u8>,
    regs: [Value; 32],
}
impl State {
    fn preserved(&self, r: u8) -> bool {
        if self.arm {
            matches!(r, 19..=30)
        } else if self.cdecl {
            matches!(r, 3 | 5 | 6 | 7)
        } else {
            matches!(r, 3 | 5 | 12..=15)
        }
    }
    fn save(&mut self, addr: i64, r: u8) -> Option<()> {
        if !self.preserved(r)
            || self.saved.values().any(|&v| v == r)
            || self.saved.insert(addr, r).is_some()
        {
            return None;
        }
        Some(())
    }
    fn restore(&mut self, addr: i64, r: u8) -> Option<()> {
        if self.saved.remove(&addr) != Some(r) {
            return None;
        }
        self.regs[r as usize] = Unknown;
        Some(())
    }
    fn assign(&mut self, r: u8, v: Value) -> Option<()> {
        if (self.preserved(r) && !self.saved.values().any(|&n| n == r))
            || (self.arm && matches!(r, 18 | 30 | 31))
            || (!self.arm && r == 4)
        {
            return None;
        }
        self.regs[r as usize] = v;
        Some(())
    }
    fn eval(&self, x: &E, w: u8) -> Option<Value> {
        let v = match x {
            K(k) => Number(*k),
            RegIn(r) => self.regs[*r as usize],
            Bin(Xor, a, b) if a == b && matches!(**a, RegIn(_)) => Number(0),
            Bin(Or, a, b) if **a == K(0) => self.eval(b, w)?,
            Bin(Add | Inc, a, b) => match (self.eval(a, w)?, self.eval(b, w)?) {
                (v, Number(0)) => v,
                (Index, Number(1)) => Successor,
                (Address(base), Number(off)) if w == 64 => Address(base.checked_add(off)?),
                (Number(a), Number(b)) => Number(a.checked_add(b)?),
                _ => return None,
            },
            _ => return None,
        };
        match (w, v) {
            (_, Unknown) | (32, Address(_) | Argument(_) | Handle | Argv) => None,
            (32, Number(k)) => Some(Number(k as u32 as u64)),
            (32 | 64, _) => Some(v),
            _ => None,
        }
    }
    fn new(abi: u8) -> Self {
        Self {
            arm: abi == 0,
            cdecl: abi == 2,
            slots: BTreeMap::new(),
            sp: 0,
            saved: BTreeMap::new(),
            regs: [Unknown; 32],
        }
    }
    fn args(&self) -> Vec<Value> {
        if self.cdecl {
            return (0..8)
                .map(|k| {
                    self.slots
                        .get(&(self.sp + k * 4))
                        .copied()
                        .unwrap_or(Unknown)
                })
                .collect();
        }
        let regs: &[usize] = if self.arm {
            &[0, 1, 2, 3, 4, 5, 6, 7]
        } else {
            &[7, 6, 2, 1, 8, 9]
        };
        regs.iter().map(|&r| self.regs[r]).collect()
    }
    fn stack_arg(&mut self, push: bool, value: Value) -> Option<()> {
        if push {
            self.sp -= 4
        }
        if self.sp >= 0 || self.sp < -4096 || self.saved.contains_key(&self.sp) {
            return None;
        }
        self.slots.insert(self.sp, value);
        Some(())
    }
    fn step(&mut self, i: &Inst, body: bool, after: bool) -> Option<()> {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if self.cdecl {
            if let Some((push, x)) = i.stack_immediate {
                return self.stack_arg(push, Number(x));
            }
            match &i.action {
                Action::Push(r) if body || !self.preserved(*r) => {
                    return self.stack_arg(true, self.regs[*r as usize])
                }
                Action::Push(r) if !after => {
                    self.sp -= 4;
                    return self.save(self.sp, *r);
                }
                Action::Pop(r) if !body && after => {
                    self.restore(self.sp, *r)?;
                    self.sp += 4;
                    return Some(());
                }
                Action::Slot(0, r) => return self.stack_arg(false, self.regs[*r as usize]),
                Action::Assign(Some(4), 32, Bin(op, a, b), true) if **a == RegIn(4) => {
                    let K(n) = **b else { return None };
                    if n > 256 || n % 4 != 0 {
                        return None;
                    }
                    self.sp += match op {
                        Add => n as i64,
                        Sub => -(n as i64),
                        _ => return None,
                    };
                    if !(-4096..=0).contains(&self.sp) || self.saved.keys().any(|&a| a < self.sp) {
                        return None;
                    }
                    self.slots.retain(|&a, _| a >= self.sp);
                    return Some(());
                }
                _ => (),
            }
        }
        match &i.action {
            Action::Nop if i.text.is_empty() => (),
            Action::Save {
                load,
                regs,
                offset,
                adjust,
            } if self.arm && !body && after == *load => {
                let new = self.sp.checked_add(*adjust)?;
                if !(-4096..=0).contains(&new) || new % 16 != 0 {
                    return None;
                }
                for (idx, &r) in regs.iter().enumerate() {
                    let a = self.sp + *offset + 8 * idx as i64;
                    if a < new.min(self.sp) || a >= 0 || a % 8 != 0 {
                        return None;
                    }
                    if *load {
                        self.restore(a, r)?
                    } else {
                        self.save(a, r)?
                    }
                }
                self.sp = new
            }
            Action::Push(r) if !self.arm && !body && !after => {
                self.sp -= 8;
                self.save(self.sp, *r)?;
            }
            Action::Pop(r) if !self.arm && !body && after => {
                self.restore(self.sp, *r)?;
                self.sp += 8;
            }
            Action::Assign(Some(d), 64, Bin(op, a, b), _)
                if !body && *d == if self.arm { 31 } else { 4 } && **a == RegIn(*d) =>
            {
                let K(n) = **b else { return None };
                if n > 4096 || n % 8 != 0 || (self.arm && n % 16 != 0) {
                    return None;
                }
                self.sp += match (*op, after) {
                    (Sub, false) => -(n as i64),
                    (Add, true) => n as i64,
                    _ => return None,
                }
            }
            Action::Assign(Some(29), 64, Bin(Add, a, b), false)
                if self.arm && !body && !after && **a == RegIn(31) && matches!(**b, K(_)) =>
            {
                self.assign(29, Unknown)?
            }
            Action::Assign(Some(5), 64, RegIn(4), false) if !self.arm && !body && !after => {
                self.assign(5, Unknown)?
            }
            // On ARM only ADR/ADRP carry both a direct constant and a PC-relative fact.
            Action::Assign(Some(d), 64, K(k), false) if self.arm && i.known == Some((*d, *k)) => {
                self.assign(*d, Address(*k))?
            }
            Action::Assign(Some(d), w, e, _) => self.assign(*d, self.eval(e, *w)?)?,
            // Only a RIP-relative LEA gets this tag from the x86 decoder.
            Action::Unknown if !self.arm && i.pc_address.is_some() => {
                let (r, a) = i.pc_address?;
                self.assign(r, Address(a))?
            }
            _ => return None,
        }
        if self.sp > 0 || self.sp < -4096 || self.saved.keys().any(|&k| k < self.sp) {
            return None;
        }
        Some(())
    }
    fn kill_callers(&mut self) {
        self.slots.clear();
        for r in 0..32u8 {
            if !self.preserved(r) || (self.arm && r == 30) {
                self.regs[r as usize] = Unknown
            }
        }
    }
}

pub(super) struct Launcher {
    pub helper: String,
    pub entry: String,
    pub body: String,
    pub detail: String,
}
pub(super) fn recover(b: &BinaryInfo, plan: &Plan, f: &Function) -> Option<Launcher> {
    if f.name != "main"
        || b.raw
        || b.truncated
        || plan.abi > 2
        || f.size > 1024
        || b.funcs.iter().filter(|x| x.name == "main").count() != 1
    {
        return None;
    }
    let im = Image::new(b, plan.abi);
    if im.slots.is_empty() {
        return None;
    }
    let g = decode(&im, f).ok()?;
    if let Some(main) = cli::recover(&im, &g) {
        return Some(main);
    }
    let code: Vec<_> = g.map.iter().collect();
    if code.len() > 120
        || !matches!(code.last()?.1.flow, Flow::Return)
        || !matches!(code.last()?.1.action, Action::Nop)
        || code.windows(2).any(|p| p[0].1.next != *p[1].0)
    {
        return None;
    }
    if !code.iter().any(|(_, i)| matches!(i.flow, Flow::Branch(..))) {
        return console_main(&im, plan, &g);
    }
    let branch = code
        .iter()
        .position(|(_, i)| matches!(i.flow, Flow::Branch(..)))?;
    let Flow::Branch(cond, start) = &code[branch].1.flow else {
        return None;
    };
    if plain::condition(cond) != Some(5) || !matches!(code[branch].1.action, Action::Nop) {
        return None;
    }
    let head = code.iter().position(|(pc, _)| *pc == start)?;
    if head >= branch {
        return None;
    }
    let body = &code[head..branch];
    let cmp = body
        .iter()
        .rposition(|(_, i)| matches!(i.action, Action::Assign(None, _, _, true)))?;
    let Action::Assign(None, 32 | 64, Bin(Sub, a, bound), true) = &body[cmp].1.action else {
        return None;
    };
    let (&RegIn(compared), &K(limit)) = (&**a, &**bound) else {
        return None;
    };
    if !matches!(body[cmp].1.flow, Flow::Next) {
        return None;
    }
    // LLVM sometimes compares a temporary, then copies it back to the
    // loop counter before B.NE. Only flag-preserving moves may intervene.
    if !body[cmp + 1..].iter().all(|(_, i)| {
        matches!(i.flow, Flow::Next)
            && matches!(i.action, Action::Nop | Action::Assign(Some(_), _, _, false))
    }) {
        return None;
    }
    let arm = plan.abi == 0;
    let mut s = State::new(plan.abi);
    for (_, i) in &code[..head] {
        s.step(i, false, false)?
    }
    if (arm && !s.saved.values().any(|&r| r == 30)) || (plan.abi == 1 && s.sp.rem_euclid(16) != 8) {
        return None;
    }
    // A single initialized scalar is allowed to change across the back
    // edge. Every other loop input must be rebuilt or loop invariant.
    s.kill_callers();
    let written: BTreeSet<_> = body
        .iter()
        .flat_map(|(_, i)| i.written.iter().copied())
        .collect();
    let mut induction = None;
    for r in written {
        if let Number(first) = s.regs[r as usize] {
            if induction.replace((r, first)).is_some() {
                return None;
            }
        }
        s.regs[r as usize] = Unknown;
    }
    let (counter, first) = induction?;
    if first >= limit || limit > u32::MAX as u64 {
        return None;
    }
    s.regs[counter as usize] = Index;
    let frame = s.sp;
    let mut callee = None;
    let mut printed = None;
    for (pos, (_, i)) in body.iter().enumerate() {
        if pos == cmp {
            if s.regs[compared as usize] != Successor {
                return None;
            }
            continue;
        }
        if let Flow::Call(t) = i.flow {
            if !matches!(i.action, Action::Nop) || !i.text.is_empty() {
                return None;
            }
            let args = s.args();
            if callee.is_none() {
                if args[0] != Index || im.import_target(t, i).is_some() {
                    return None;
                }
                let func = b.funcs.iter().find(|f| f.address == t)?;
                let name = ident(func);
                if name == "main" || b.funcs.iter().filter(|x| ident(x) == name).count() != 1 {
                    return None;
                }
                let helper = clean(plan, func)?;
                let params = helper
                    .lines()
                    .next()?
                    .strip_prefix(&format!("pub fn {name}("))?
                    .strip_suffix(": u32) -> u32 {")?;
                if params.is_empty() || params.contains(',') || helper.contains("unsafe") {
                    return None;
                }
                callee = Some((name, clean_bundle(plan, b, func)?));
                s.kill_callers();
                s.regs[0] = Output;
            } else {
                if printed.is_some() || (plan.abi == 1 && s.regs[0] != Number(0)) {
                    return None;
                }
                let (import, via) = im.import_target(t, i)?;
                let idx = match import {
                    "printf" => 0,
                    "__printf_chk" if matches!(args[0], Number(0..=3)) => 1,
                    _ => return None,
                };
                let fmt = match args[idx] {
                    Address(a) => a,
                    Number(a) if read(&b.data, 16, 2) == Some(2) => a,
                    _ => return None,
                };
                let statement = print_statement(im.readonly_string(fmt)?, &args[idx + 1..])?;
                printed = Some((statement, format!("counted loop, {import}@{via} ({t:#x})")));
                s.kill_callers();
            }
        } else {
            s.step(i, true, false)?
        }
    }
    if s.sp != frame || s.regs[counter as usize] != Successor {
        return None;
    }
    let (name, helper) = callee?;
    let (statement, detail) = printed?;
    for (_, i) in &code[branch + 1..code.len() - 1] {
        s.step(i, false, true)?
    }
    if s.sp != 0 || !s.saved.is_empty() || s.regs[0] != Number(0) {
        return None;
    }
    let function = if matches!(name.as_str(), "i" | "value") {
        format!("self::{name}")
    } else {
        name
    };
    let body = format!(
        "    for i in {first}u32..{limit} {{\n        let value = {function}(i);\n        {statement}\n    }}\n"
    );
    let entry = format!("pub fn main() -> i32 {{\n{body}    0\n}}\n");
    Some(Launcher {
        helper,
        entry,
        body,
        detail,
    })
}

// Straight-line console programs. Imported functions are resolved via
// relocations. Local calls must have an independently recovered pure scalar
// body and constant or previously computed u32 arguments.
fn console_main(im: &Image, plan: &Plan, g: &Graph) -> Option<Launcher> {
    let mut s = State::new(im.abi);
    let mut body = String::new();
    let mut helper = String::new();
    let mut known = BTreeSet::new();
    let (mut output, mut computed) = (0, 0usize);
    for i in g.map.values() {
        match i.flow {
            Flow::Call(t) => {
                if !matches!(i.action, Action::Nop)
                    || !i.text.is_empty()
                    || s.arm && !s.saved.values().any(|&r| r == 30)
                    || im.abi == 1 && s.sp.rem_euclid(16) != 8
                {
                    return None;
                }
                let args = s.args();
                if let Some((name, _)) = im.import_target(t, i) {
                    let pos = match name {
                        "puts" | "printf" => 0,
                        "__printf_chk" if matches!(args[0], Number(0..=3)) => 1,
                        _ => return None,
                    };
                    let at = match args[pos] {
                        Address(p) => p,
                        Number(p) if read(&im.b.data, 16, 2) == Some(2) => p,
                        _ => return None,
                    };
                    let fmt = im.readonly_string(at)?;
                    if name == "puts" {
                        let text = fmt.replace('{', "{{").replace('}', "}}");
                        writeln!(body, "    println!({text:?});").ok()?;
                    } else {
                        if im.abi == 1 && s.regs[0] != Number(0) {
                            return None;
                        }
                        let line = format_output(fmt, &args[pos + 1..], false)?;
                        writeln!(body, "    {line}").ok()?;
                    }
                    output += 1;
                    s.kill_callers();
                } else {
                    let f = im.b.funcs.iter().find(|f| f.address == t)?;
                    let name = ident(f);
                    if name == "main" || im.b.funcs.iter().filter(|x| ident(x) == name).count() != 1
                    {
                        return None;
                    }
                    let code = clean(plan, f)?;
                    let params = code
                        .lines()
                        .next()?
                        .strip_prefix(&format!("pub fn {name}("))?
                        .strip_suffix(") -> u32 {")?;
                    let mut values = vec![];
                    if !params.is_empty() {
                        for (idx, param) in params.split(',').enumerate() {
                            if !param.trim().ends_with(": u32") {
                                return None;
                            }
                            values.push(match args.get(idx)? {
                                Number(n) => format!("{}u32", *n as u32),
                                Computed(k) => format!("value_{k}"),
                                _ => return None,
                            })
                        }
                    }
                    if code.contains("unsafe")
                        || code.contains("println!")
                        || code.contains("print!")
                        || clean_bundle(plan, im.b, f)? != code
                    {
                        return None;
                    }
                    if known.insert(t) {
                        writeln!(helper, "{code}").ok()?;
                    }
                    computed += 1;
                    writeln!(
                        body,
                        "    let value_{computed} = self::{name}({});",
                        values.join(", ")
                    )
                    .ok()?;
                    s.kill_callers();
                    s.regs[0] = Computed(computed);
                }
            }
            Flow::Return
                if s.sp == 0 && s.saved.is_empty() && s.regs[0] == Number(0) && output != 0 =>
            {
                return Some(Launcher {
                    helper,
                    entry: format!("pub fn main() -> i32 {{\n{body}    0\n}}\n"),
                    body,
                    detail: format!("{computed} scalar calls, {output} print calls"),
                })
            }
            Flow::Next => s.step(i, false, output != 0 || computed != 0)?,
            _ => return None,
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn print_formats() {
        assert_eq!(
            print_statement("%u %u\n", &[Index, Output]).unwrap(),
            r#"println!("{} {}", i, value);"#
        );
        assert_eq!(
            print_statement("{%X} %%\n", &[Output]).unwrap(),
            r#"println!("{{{:X}}} %", value);"#
        );
        assert_eq!(
            print_statement("%d", &[Output]).unwrap(),
            r#"print!("{}", value as i32);"#
        );
        for f in ["%s", "%p", "%n", "%08x", "%%", "%u%u", "%", "%f", "%ld"] {
            assert!(print_statement(f, &[Output]).is_none())
        }
    }
    // Small AArch64 ELF view with a named increment helper and printf import.
    // These are data fixtures only. No cross toolchain is needed to test them.
    fn example() -> BinaryInfo {
        let mut d = vec![0u8; 0x500];
        fn put(d: &mut [u8], at: usize, v: u64) {
            d[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        fn words(d: &mut [u8], mut at: usize, ins: &[u32]) {
            for w in ins {
                d[at..at + 4].copy_from_slice(&w.to_le_bytes());
                at += 4
            }
        }
        d[..6].copy_from_slice(b"\x7fELF\x02\x01");
        d[16] = 3;
        d[18] = 183;
        d[32] = 64;
        d[54] = 56;
        d[56] = 4;
        for (j, (kind, flags, off, va, n)) in [
            (1, 4, 0, 0, 0x300),
            (1, 5, 0x300, 0x10300, 0x100),
            (1, 6, 0x400, 0x30400, 0x100),
            (2, 4, 0x140, 0x140, 0x80),
        ]
        .into_iter()
        .enumerate()
        {
            let at = 64 + 56 * j;
            d[at] = kind;
            d[at + 4] = flags;
            put(&mut d, at + 8, off);
            put(&mut d, at + 16, va);
            put(&mut d, at + 32, n);
        }
        for (j, (tag, value)) in [
            (23, 0x268),
            (2, 24),
            (20, 7),
            (6, 0x200),
            (11, 24),
            (5, 0x250),
            (10, 8),
        ]
        .into_iter()
        .enumerate()
        {
            put(&mut d, 0x140 + 16 * j, tag);
            put(&mut d, 0x148 + 16 * j, value);
        }
        d[0x218] = 1;
        d[0x21c] = 0x12;
        d[0x250..0x258].copy_from_slice(b"\0printf\0");
        put(&mut d, 0x268, 0x304e8);
        put(&mut d, 0x270, (1 << 32) | 1026);
        d[0x2d8..0x2df].copy_from_slice(b"%u %u\n\0");
        words(
            &mut d,
            0x30c,
            &[
                0xa9be7bfd, 0x910003fd, 0xa90153f3, 0x52800073, 0x90ffff94, 0x910b6294, 0xd503201f,
                0x2a1303e0, 0x94000011, 0x2a0003e2, 0x2a1303e1, 0xaa1403e0, 0x11000673, 0x94000024,
                0x71002e7f, 0x54ffff01, 0xa94153f3, 0x52800000, 0xa8c27bfd, 0xd65f03c0,
            ],
        );
        words(&mut d, 0x370, &[0x11000400, 0xd65f03c0]);
        words(
            &mut d,
            0x3d0,
            &[0x90000110, 0xf9427611, 0x9113a210, 0xd61f0220],
        );
        BinaryInfo {
            path: "test".into(),
            format: "ELF64".into(),
            arch: "aarch64".into(),
            entry: 0x1030c,
            base: 0,
            raw: false,
            truncated: false,
            funcs: vec![
                Function {
                    name: "main".into(),
                    address: 0x1030c,
                    offset: 0x30c,
                    size: 80,
                },
                Function {
                    name: "increment".into(),
                    address: 0x10370,
                    offset: 0x370,
                    size: 8,
                },
            ],
            data: d,
        }
    }
    #[test]
    fn dynamic_loop() {
        let b = example();
        let text = simple_program(&b).unwrap();
        assert!(text.contains("for i in 3u32..11 {"));
        assert!(text.contains("let value = increment(i);"));
        assert!(text.contains("fn main() {"));
        assert!(select_mode(&b, "main", false, true)
            .unwrap()
            .contains("pub fn increment"));
        assert!(recover_mode(&b, false, true)
            .unwrap()
            .report
            .contains("\tmain\treadable\tcounted loop"));
        assert!(recover_mode(&b, true, false)
            .unwrap()
            .report
            .contains("external call to printf@plt"));
    }
    #[test]
    fn invalid_loop() {
        for (at, value) in [
            (0x251, b'z'), // different import
            (0x2d9, b's'), // string conversion
            (0x268, 0xf0), // different GOT slot
            (0x3d9, 0xa6), // PLT offset mismatch
            (0x33d, 10),   // stride two
            (0x348, 0),    // wrong branch condition
            (0x350, 0x20), // nonzero exit
            (0x354, 0xff), // unbalanced frame
            (0x44, 6),     // writable format string
        ] {
            let mut b = example();
            b.data[at] = value;
            assert!(simple_program(&b).is_none(), "accepted change at {at:#x}");
        }
    }
    #[test]
    fn unresolved_indirect_branch() {
        let b = crate::machine::input(
            std::path::Path::new("unit.raw"),
            Some("aarch64"),
            0,
            Some(&[0x00, 0x02, 0x1f, 0xd6]),
        )
        .unwrap();
        assert!(recover(&b, &Plan::build(&b, None), &b.funcs[0]).is_none());
        assert!(super::super::recover(&b, true)
            .unwrap()
            .report
            .contains("unresolved indirect br x16"));
    }
}
