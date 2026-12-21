//! Shared integer lifting and control-flow recovery. Machine addresses never
//! become host pointers. Both decoders build the same bounded block representation.
use crate::binary::{BinaryInfo, Function};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::{self, Write as IoWrite};
use std::process::{Command, Stdio};
#[path = "lift_arm.rs"]
mod arm;
#[path = "lift_discover.rs"]
mod discovery;
#[path = "lift_flat.rs"]
pub(crate) mod flat;
pub(crate) use discovery::{discover, frames};
pub(crate) fn filter_runtime(b: &mut BinaryInfo) {
    let roles = Plan::scan(b, None).0;
    b.funcs
        .retain(|f| !matches!(roles.get(&f.address), Some(&"runtime" | &"rust-library")));
}
#[path = "lift_diff.rs"]
pub(crate) mod diff;
#[path = "lift_imports.rs"]
mod imports;
#[path = "lift_insight.rs"]
pub(crate) mod insight;
#[path = "lift_launcher.rs"]
mod launcher;
#[path = "lift_plain.rs"]
mod plain;
#[path = "lift_report.rs"]
pub(crate) mod report;
#[path = "lift_strings.rs"]
mod strings;
#[path = "lift_x86.rs"]
mod x86;
use plain::Action;
#[path = "lift_style.rs"]
pub(crate) mod style;

#[derive(Clone, Debug)]
enum Place {
    Reg(u8),
    Mem(String),
    Discard,
}
use Place::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Math {
    Add,
    Sub,
    Mul,
    And,
    Or,
    Xor,
    Inc,
    Dec,
}
use Math::*;
#[derive(Default, Debug)]
enum Flow {
    #[default]
    Next,
    Return,
    Stop(String),
    Jump(u64),
    Branch(String, u64),
    Call(u64),
}
#[derive(Clone, Copy, Debug)]
struct Load {
    base: u8,
    index: Option<(u8, u64)>,
    offset: i64,
    post: i64,
    bits: u8,
    dst: u8,
    pair: Option<u8>,
    op: Option<Math>,
}
#[derive(Clone, Copy, Debug)]
enum LaneOp {
    Load(u8, u8, i64),
    Add(u8, u8, u8),
    Shuffle(u8, u8, u8),
    Low(u8, u8),
    Zero(u8),
    Ones(u8),
    Subtract(u8, u8, u8),
    Logic(u8, u8, u8, Math),
    LogicPair(u8, u8, u8, Math),
    XorLanes(u8, u8, u8, bool),
    Invert(u8, u8),
    HighPair(u8, u8),
    ToPair(u8, u8),
    Indexed(u8, u8, u8, u64, i64),
    Pair(u8, u8, u8, i64, i64),
    Advance(u8, u8, i64),
    Horizontal(u8, u8),
    Insert(u8, u8),
    FromWord(u8, u8),
    CountBytes(u8, u8),
    SumBytes(u8, u8),
}
#[derive(Default, Debug)]
struct Inst {
    // Additional operands for bounded high-level recovery. Keep machine emission independent.
    byte_copy: Option<(u8, u8)>,
    byte_constant: Option<(u8, u8)>,
    or16: Option<(u8, u8)>,
    stack_read: Option<Load>,
    stack_push: Option<i64>,
    pair_write: Option<(u8, i64, u8, u8)>,
    store: Option<(u8, i64, u8, plain::E)>,
    tested_bits: Option<(u8, u64)>,
    indexed_cmp: Option<(u8, u8, u64, i64, u8, u64)>,
    lea_step: Option<(u8, u8, i64, u8)>,
    cmp_mem: Option<(u8, i64, u8, u64)>,
    compare_if_equal: Option<(u8, u8, u8)>,
    const_vector: Option<(u8, u64)>,
    save_vector: Option<(u8, u8, i64)>,
    table_jump: bool,
    table: Option<(u8, u64, u8, u8)>, // index, read-only base, element bits, destination
    slot: Option<u64>,
    indirect: Option<u8>,
    vector: Option<LaneOp>,
    stack_immediate: Option<(bool, u64)>,
    predicate: Option<(u8, u8)>,
    load: Option<Load>,
    action: Action,
    text: String,
    flow: Flow,
    next: u64,
    // Address facts used only for statically resolved constants and calls.
    known: Option<(u8, u64)>,
    pc_address: Option<(u8, u64)>,
    via_got: bool,
    written: Vec<u8>,
}
fn imm(x: u64) -> String {
    format!("{x}u64")
}
fn reg(k: u8) -> String {
    format!("s.r[{k}]")
}
fn narrow(v: &str, w: u8) -> String {
    if w == 64 {
        v.to_owned()
    } else {
        format!("(({v}) as u{w} as u64)")
    }
}
fn offset(x: &str, d: i64) -> String {
    if d == 0 {
        x.into()
    } else if d > 0 {
        format!("({x}).wrapping_add({d})")
    } else {
        format!("({x}).wrapping_sub({})", d.unsigned_abs())
    }
}
impl Place {
    fn read(&self, w: u8) -> String {
        match self {
            Reg(k) => narrow(&reg(*k), w),
            Mem(a) => format!("s.load({a},{w})?"),
            Discard => "0u64".into(),
        }
    }
}
impl Inst {
    fn line(&mut self, s: String) {
        self.action = Action::Unknown;
        writeln!(self.text, "                {s}").unwrap()
    }
    fn put(&mut self, d: &Place, w: u8, v: String) {
        let action = if self.text.is_empty() {
            Action::write(d, w, &v)
        } else {
            Action::Unknown
        };
        let e = narrow(&v, w);
        match d {
            Reg(r) => {
                self.written.push(*r);
                if w < 32 {
                    self.line(format!("s.r[{r}] = (s.r[{r}] & !mask({w})) | {e};"))
                } else {
                    self.line(format!("s.r[{r}] = {e};"))
                }
            }
            Mem(a) => self.line(format!("s.store({a}, {e}, {w})?;")),
            Discard => self.line(format!("let _ = {e};")),
        }
        self.action = action;
    }
    fn calc(&mut self, op: Math, d: &Place, w: u8, x: String, y: String, flags: bool) {
        let action = if self.text.is_empty() {
            Action::math(op, d, w, &x, &y, flags)
        } else {
            Action::Unknown
        };
        let e = match op {
            Add | Inc => "a.wrapping_add(b)",
            Sub | Dec => "a.wrapping_sub(b)",
            Mul => "a.wrapping_mul(b)",
            And => "a & b",
            Or => "a | b",
            Xor => "a ^ b",
        };
        self.line(format!("let (a,b) = ({x}, {y});"));
        self.line(format!("let value = {e};"));
        if flags {
            let k = match op {
                Add => 0,
                Sub => 1,
                Inc => 3,
                Dec => 4,
                Mul => 5,
                _ => 2,
            };
            if matches!(op, Mul) {
                self.line("s.valid = 0;".into())
            } else {
                self.line(format!("s.flags(a,b,value,{w},{k});"))
            }
        }
        if !matches!(d, Discard) {
            self.put(d, w, "value".into())
        }
        self.action = action;
    }
}
fn abi(b: &BinaryInfo) -> Option<u8> {
    match b.arch.as_str() {
        "arm64" | "aarch64" => Some(0),
        "x86_64" => Some(1),
        "x86" | "i386" => Some(2),
        _ => None,
    }
}
fn read(data: &[u8], at: usize, n: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(n)?)?;
    let mut b = [0; 8];
    b.get_mut(..n)?.copy_from_slice(bytes);
    Some(u64::from_le_bytes(b))
}
struct Image<'a> {
    b: &'a BinaryInfo,
    abi: u8,
    ranges: Vec<(u64, &'a [u8], u32)>,
    writable: Vec<std::ops::Range<u64>>,
    slots: BTreeMap<u64, String>,
    relocations: BTreeMap<u64, u64>,
    unlinked: BTreeSet<usize>,
}
impl<'a> Image<'a> {
    fn new(b: &'a BinaryInfo, abi: u8) -> Self {
        let mut im = Self {
            b,
            abi,
            ranges: vec![],
            writable: vec![],
            slots: BTreeMap::new(),
            relocations: BTreeMap::new(),
            unlinked: BTreeSet::new(),
        };
        let d = &b.data;
        if b.raw && b.format == "Flat ROM" {
            im.ranges.push((b.base, d, 5));
        }
        if b.raw || !d.starts_with(b"\x7fELF") {
            return im;
        }
        im.read_relocations();
        let (p, e, n, w, size, off) = if abi == 2 {
            (28, 42, 44, 4, 16, 4)
        } else {
            (32, 54, 56, 8, 32, 8)
        };
        let base = read(d, p, w).unwrap_or(0) as usize;
        let stride = read(d, e, 2).unwrap_or(0) as usize;
        if stride < size + w {
            return im;
        }
        let mut dynamic = None;
        for i in 0..read(d, n, 2).unwrap_or(0).min(1024) as usize {
            let a = base.saturating_add(i * stride);
            if a.saturating_add(stride) > d.len() {
                break;
            }
            let kind = read(d, a, 4);
            if !matches!(kind, Some(1 | 2)) {
                continue;
            }
            let va = read(d, a + off + w, w).unwrap();
            let start = read(d, a + off, w).unwrap() as usize;
            let len = read(d, a + size, w).unwrap() as usize;
            if let Some(slice) = d.get(start..start.saturating_add(len)) {
                if kind == Some(2) {
                    dynamic = Some(slice);
                } else {
                    if read(d, a + if abi == 2 { 24 } else { 4 }, 4).unwrap_or(0) & 7 == 6 {
                        if let Some(end) = read(d, a + size + w, w).and_then(|n| va.checked_add(n))
                        {
                            im.writable.push(va..end);
                        }
                    }
                    im.ranges.push((
                        va,
                        slice,
                        read(d, a + if abi == 2 { 24 } else { 4 }, 4).unwrap_or(0) as u32,
                    ))
                }
            }
        }
        if let Some(seg) = dynamic {
            im.slots = im.imports(seg).unwrap_or_default();
        }
        im
    }
    // PIE references are image-relative, with an artificial load bias of zero.
    // Unlinked object-file relocations are exclusions, never guessed addresses.
    fn read_relocations(&mut self) {
        let d = &self.b.data;
        let small = self.abi == 2;
        let obj = read(d, 16, 2) == Some(1);
        let (p, h, w) = if small { (32, 46, 4) } else { (40, 58, 8) };
        let base = read(d, p, w).unwrap_or(0) as usize;
        let stride = read(d, h, 2).unwrap_or(0) as usize;
        if stride < (if small { 40 } else { 64 }) {
            return;
        }
        let num = read(d, h + 2, 2).unwrap_or(0).min(8192) as usize;
        let mut budget = 100_000;
        for i in 0..num {
            let at = base.saturating_add(i * stride);
            if at.saturating_add(stride) > d.len() {
                break;
            }
            let kind = read(d, at + 4, 4).unwrap();
            if !matches!(kind, 4 | 9) {
                continue;
            }
            let off = at + if small { 16 } else { 24 };
            let start = read(d, off, w).unwrap() as usize;
            let size = read(d, off + w, w).unwrap() as usize;
            let step = w * if kind == 4 { 3 } else { 2 };
            let Some(data) = d.get(start..start.saturating_add(size)) else {
                continue;
            };
            let section = read(d, at + if small { 28 } else { 44 }, 4).unwrap() as usize;
            let mut section_start = 0;
            if obj {
                if section >= num {
                    continue;
                }
                let pos = base.saturating_add(section * stride + off - at);
                let Some(v) = read(d, pos, w) else { continue };
                section_start = v as usize;
            }
            for entry in data.chunks_exact(step) {
                if budget == 0 {
                    return;
                }
                budget -= 1;
                let addr = read(entry, 0, w).unwrap();
                if obj {
                    self.unlinked
                        .insert(section_start.saturating_add(addr as usize));
                    continue;
                }
                let info = read(entry, w, w).unwrap();
                if info == if self.abi == 0 { 1027 } else { 8 } && kind == 4 {
                    self.relocations
                        .insert(addr, read(entry, w * 2, w).unwrap());
                }
            }
        }
    }
    fn literal(&self, addr: u64, n: usize) -> Option<u64> {
        if n == if self.abi == 2 { 4 } else { 8 } {
            if let Some(&v) = self.relocations.get(&addr) {
                return Some(v);
            }
        }
        self.ranges.iter().find_map(|(base, data, _)| {
            read(data, usize::try_from(addr.checked_sub(*base)?).ok()?, n)
        })
    }
    fn constant(&self, addr: u64, size: usize) -> Option<u64> {
        if (self.b.raw && self.b.format != "Flat ROM") || self.b.truncated {
            return None;
        }
        self.ranges.iter().find_map(|&(base, bytes, flags)| {
            if flags & 6 != 4 {
                return None;
            }
            read(bytes, usize::try_from(addr.checked_sub(base)?).ok()?, size)
        })
    }
    fn vector(&self, addr: u64) -> Option<String> {
        let mut v = [0u32; 4];
        for (i, x) in v.iter_mut().enumerate() {
            *x = self.literal(addr.checked_add(4 * i as u64)?, 4)? as u32;
        }
        Some(format!("{v:?}"))
    }
}
struct Unit {
    structured: Option<String>,
    linked: bool,
    pretty: Option<String>,
    body: String,
    calls: BTreeSet<u64>,
    blocks: usize,
    guard: Option<String>,
}
struct Graph {
    map: BTreeMap<u64, Inst>,
    heads: BTreeSet<u64>,
    start: u64,
    cost: usize,
}
impl Graph {
    // At least one statically reachable exit is required. A caller may use an
    // incomplete callee, but its coverage must then be marked partial as well.
    fn has_exit(&self, ready: &BTreeSet<u64>) -> bool {
        let mut todo = vec![self.start];
        let mut seen = BTreeSet::new();
        while let Some(at) = todo.pop() {
            if !seen.insert(at) {
                continue;
            }
            let Some(ins) = self.map.get(&at) else {
                continue;
            };
            match ins.flow {
                Flow::Return => return true,
                Flow::Stop(_) => continue,
                Flow::Call(t) if !ready.contains(&t) => continue,
                Flow::Jump(t) => {
                    if self.heads.contains(&t) {
                        todo.push(t)
                    } else if ready.contains(&t) {
                        return true;
                    }
                    continue;
                }
                Flow::Branch(_, t) => todo.push(t),
                _ => {}
            }
            todo.push(ins.next)
        }
        false
    }
    fn reason(&self, im: &Image, ready: &BTreeSet<u64>) -> Option<String> {
        self.map.values().find_map(|i| match &i.flow {
            Flow::Stop(msg) => Some(msg.clone()),
            Flow::Call(t) | Flow::Jump(t)
                if (matches!(i.flow, Flow::Call(_)) || !self.heads.contains(t))
                    && !ready.contains(t) =>
            {
                Some(match im.import_target(*t, i) {
                    Some((name, via)) => format!("external call to {name}@{via} ({t:#x})"),
                    None => format!("unresolved call to {t:#x}"),
                })
            }
            _ => None,
        })
    }
}
type Facts = [Option<u64>; 32];
fn copied_pointer(action: &Action, abi: u8, known: &Facts) -> Option<(u8, u64)> {
    use plain::E::{Bin, RegIn, K};
    let Action::Assign(Some(dst), width, expr, false) = action else {
        return None;
    };
    if *width != if abi == 2 { 32 } else { 64 } {
        return None;
    }
    let reg = match expr {
        RegIn(r) => r,
        Bin(Math::Or, x, y) if abi == 0 && **x == K(0) => {
            let RegIn(r) = &**y else { return None };
            r
        }
        _ => return None,
    };
    Some((*dst, (*known.get(*reg as usize)?)?))
}
fn decode(im: &Image, f: &Function) -> Result<Graph, String> {
    let start = f.address;
    if f.size == 0 || f.size > 65536 {
        return Err("function size outside 1..65536".into());
    }
    let end = start.checked_add(f.size as u64).ok_or("address overflow")?;
    let data =
        im.b.data
            .get(f.offset..f.offset.saturating_add(f.size))
            .ok_or("missing bytes")?;
    let mut map: BTreeMap<u64, Inst> = BTreeMap::new();
    let mut pending = vec![(start, [None; 32])];
    let mut heads = BTreeSet::from([start]);

    let mut cost = 0usize;
    while let Some((mut pc, mut known)) = pending.pop() {
        while !map.contains_key(&pc) {
            if pc < start || pc >= end {
                return Err(format!("fallthrough out of range at {pc:#x}"));
            }
            if map.len() >= 4096 || cost > 512 * 1024 {
                return Err("per-function IR budget".into());
            }
            let index = (pc - start) as usize;
            let tail = &data[index..];
            let mut ins = if im.abi == 0 {
                arm::one(im, pc, tail, &known)
            } else {
                x86::one(im, pc, tail, &known)
            }
            .unwrap_or_else(|| Inst {
                flow: Flow::Stop(format!(
                    "unsupported at +{:#x} {:02x?}",
                    pc - start,
                    &tail[..tail.len().min(4)]
                )),
                next: pc + 1,
                ..Inst::default()
            });
            if ins.next <= pc || ins.next > end {
                return Err("invalid length".into());
            }
            if im
                .unlinked
                .range((f.offset + index)..(f.offset + (ins.next - start) as usize))
                .next()
                .is_some()
            {
                return Err("unlinked relocation, supply a linked ELF".into());
            }
            if ins.next == end && matches!(ins.flow, Flow::Call(_) | Flow::Next) {
                ins.flow = Flow::Stop(format!("no return at {pc:#x}"));
                ins.text.clear();
            }
            // Preserve a full pointer through register moves, never through
            // truncation or arithmetic. Indirect transfers retain their guard.
            if ins.known.is_none() {
                ins.known = copied_pointer(&ins.action, im.abi, &known);
            }
            for r in &ins.written {
                known[*r as usize] = None
            }
            if let Some((r, a)) = ins.known {
                known[r as usize] = Some(a)
            }
            let stop = match &ins.flow {
                Flow::Next => false,
                Flow::Call(_) => {
                    known = [None; 32];
                    false
                }
                Flow::Return | Flow::Stop(_) => true,
                Flow::Jump(t) | Flow::Branch(_, t) => {
                    if *t >= start && *t < end {
                        heads.insert(*t);
                        pending.push((*t, known))
                    } else if !matches!(ins.flow, Flow::Jump(_)) {
                        return Err(format!("branch outside function to {t:#x}"));
                    }
                    matches!(ins.flow, Flow::Jump(_))
                }
            };
            let next = ins.next;
            cost += ins.text.len();
            map.insert(pc, ins);
            if stop {
                break;
            }
            pc = next;
        }
    }
    let mut last = start;
    for (&at, ins) in &map {
        if last > at {
            return Err("overlapping instructions".into());
        }
        last = ins.next;
    }
    let mut g = Graph {
        map,
        heads,
        start,
        cost,
    };
    if g.map.values().any(|i| i.table.is_some()) {
        plain::tables(im, &mut g, end)
    }
    Ok(g)
}
fn compile(im: &Image, graph: &Graph, ready: &BTreeSet<u64>) -> Result<Unit, String> {
    let guard = graph.reason(im, ready);
    let pretty = if guard.is_none() {
        plain::enhanced(im, graph).or_else(|| plain::recover(graph, im.abi))
    } else {
        None
    };
    let Graph { map, heads, .. } = graph;
    let mut calls = BTreeSet::new();
    let mut body = String::new();

    let mut block = false;
    for (&at, ins) in map {
        if !block {
            writeln!(body, "            {at:#x} => {{").unwrap();
            block = true;
        }
        body.push_str(&ins.text);
        match &ins.flow {
            Flow::Return => body.push_str("                return Ok(());\n"),
            Flow::Stop(_) => writeln!(
                body,
                "                return Err(\"unsupported instruction at {at:#x}\");"
            )
            .unwrap(),
            Flow::Jump(t) if !heads.contains(t) => {
                if ready.contains(t) {
                    calls.insert(*t);
                    writeln!(body, "                return f_{t:x}(s,depth+1);").unwrap()
                } else {
                    writeln!(
                        body,
                        "                return Err(\"unresolved tail call to {t:#x}\");"
                    )
                    .unwrap()
                }
            }
            Flow::Jump(t) => writeln!(body, "                pc = {t:#x};").unwrap(),
            Flow::Branch(cond, t) => writeln!(
                body,
                "                pc = if {cond} {{ {t:#x} }} else {{ {:#x} }};",
                ins.next
            )
            .unwrap(),
            Flow::Next | Flow::Call(_) => {
                if let Flow::Call(t) = ins.flow {
                    if !ready.contains(&t) {
                        writeln!(
                            body,
                            "                return Err(\"unresolved call to {t:#x}\");"
                        )
                        .unwrap();
                        // Start a new block if there are additional instructions following
                        // this call. They can still be reachable via another branch.
                        body.push_str("            }\n");
                        block = false;
                        continue;
                    }
                    calls.insert(t);
                    if im.abi == 0 {
                        writeln!(body, "                s.r[30] = {:#x};", ins.next).unwrap()
                    } else {
                        let w = if im.abi == 1 { 8 } else { 4 };
                        writeln!(body,"                s.r[4] = s.r[4].wrapping_sub({w}); s.store(s.r[4],{:#x},{})?;",ins.next,w*8).unwrap()
                    }
                    writeln!(body, "                f_{t:x}(s,depth+1)?;").unwrap();
                    if im.abi != 0 {
                        writeln!(
                            body,
                            "                s.r[4] = s.r[4].wrapping_add({});",
                            if im.abi == 1 { 8 } else { 4 }
                        )
                        .unwrap()
                    }
                }
                if !heads.contains(&ins.next) {
                    continue;
                }
                writeln!(body, "                pc = {:#x};", ins.next).unwrap();
            }
        }
        body.push_str("            }\n");
        block = false;
    }
    if block {
        return Err("unclosed control flow".into());
    }
    Ok(Unit {
        structured: if im.b.raw && guard.is_none() {
            flat::structure(graph)
        } else {
            None
        },
        linked: false,
        pretty,
        body,
        calls,
        blocks: heads.len(),
        guard,
    })
}

fn ident(f: &Function) -> String {
    crate::decompile_aarch64_cfg::source_name(&f.name, f.address)
}
fn names(src: &str) -> BTreeSet<&str> {
    src.lines()
        .filter_map(|line| {
            let l = line.trim_start().strip_prefix("pub ")?;
            let l = l.strip_prefix("unsafe ").unwrap_or(l);
            l.strip_prefix("fn ")?.split('(').next()
        })
        .collect()
}
struct Model {
    signature: String,
    note: &'static str,
    helpers: BTreeSet<u64>,
}
impl Model {
    fn new(signature: String, note: &'static str) -> Self {
        Self {
            signature,
            note,
            helpers: BTreeSet::new(),
        }
    }
}
struct Plan {
    models: BTreeMap<u64, Model>,
    roles: BTreeMap<u64, &'static str>,
    units: BTreeMap<u64, Unit>,
    errors: BTreeMap<u64, String>,
    abi: u8,
}
impl Plan {
    // Runtime filtering needs the call graph, but no expression reconstruction or Rust emission.
    fn scan(
        b: &BinaryInfo,
        only: Option<u64>,
    ) -> (
        BTreeMap<u64, &'static str>,
        BTreeMap<u64, Graph>,
        BTreeMap<u64, String>,
        Image<'_>,
    ) {
        let mode = abi(b).unwrap_or(255);
        let im = Image::new(b, mode);
        let mut graphs = BTreeMap::new();
        let mut errors = BTreeMap::new();
        let mut budget = 8_000_000usize;
        let index: BTreeMap<_, _> = b.funcs.iter().map(|f| (f.address, f)).collect();
        let mut todo: Vec<_> = if let Some(addr) = only {
            vec![addr]
        } else {
            index.keys().copied().rev().collect()
        };
        while let Some(addr) = todo.pop() {
            if graphs.contains_key(&addr) || errors.contains_key(&addr) {
                continue;
            }
            let Some(&f) = index.get(&addr) else { continue };
            let why = if mode == 255 {
                Some("unsupported architecture")
            } else if b.truncated {
                Some("input truncated")
            } else if f.name.starts_with('.') {
                Some("no reliable function boundary")
            } else if budget == 0 {
                Some("IR budget reached")
            } else {
                None
            };
            if let Some(msg) = why {
                errors.insert(f.address, msg.into());
                continue;
            }
            match decode(&im, f) {
                Ok(u) => {
                    if only.is_some() {
                        for ins in u.map.values() {
                            match ins.flow {
                                Flow::Call(t) => todo.push(t),
                                Flow::Jump(t) if !u.heads.contains(&t) => todo.push(t),
                                _ => {}
                            }
                        }
                    }
                    budget = budget.saturating_sub(u.cost + u.map.len() * 64 + 250);
                    graphs.insert(f.address, u);
                }
                Err(e) => {
                    errors.insert(f.address, e);
                }
            }
        }
        let roles = discovery::roles(b, &im, &graphs);
        (roles, graphs, errors, im)
    }
    fn build(b: &BinaryInfo, only: Option<u64>) -> Self {
        let (roles, graphs, mut errors, im) = Self::scan(b, only);
        let mode = im.abi;
        let mut ready = BTreeSet::new();
        // Compute a least fixed point. Pure call cycles never count as recovery.
        for _ in 0..64 {
            let last = ready.len();
            for (&addr, g) in &graphs {
                if !ready.contains(&addr) && g.has_exit(&ready) {
                    ready.insert(addr);
                }
            }
            if last == ready.len() {
                break;
            }
        }
        let mut inlined = plain::inline_pure(&graphs, mode);
        let mut units = BTreeMap::new();
        let mut reverse: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut guarded = Vec::new();
        for (&addr, g) in &graphs {
            if !ready.contains(&addr) {
                errors.insert(
                    addr,
                    g.reason(&im, &ready)
                        .unwrap_or_else(|| "no reachable return".into()),
                );
                continue;
            }
            match compile(&im, g, &ready) {
                Ok(mut unit) => {
                    if unit.guard.is_none() && unit.pretty.is_none() {
                        unit.pretty = inlined.remove(&addr)
                    }
                    for &target in &unit.calls {
                        reverse.entry(target).or_default().push(addr)
                    }
                    if unit.guard.is_some() {
                        guarded.push(addr)
                    }
                    units.insert(addr, unit);
                }
                Err(e) => {
                    errors.insert(addr, e);
                }
            }
        }
        while let Some(t) = guarded.pop() {
            for addr in reverse.get(&t).into_iter().flatten() {
                let u = units.get_mut(addr).unwrap();
                if u.guard.is_none() {
                    u.guard = Some(format!("partial dependency at {t:#x}"));
                    guarded.push(*addr)
                }
            }
        }
        plain::advanced(b, &im, &mut units, &graphs);
        plain::connect(b, &mut units, &graphs, mode);
        let mut models = plain::models(b, &im, &units, &graphs);
        for f in &b.funcs {
            if only.is_none() || only == Some(f.address) {
                if let Some(m) = strings::model(&im, f) {
                    models.insert(f.address, m);
                }
            }
        }
        Self {
            models,
            roles,
            units,
            errors,
            abi: mode,
        }
    }
    fn emit(
        &self,
        b: &BinaryInfo,
        mut text: String,
        base: usize,
        only: Option<u64>,
    ) -> (String, usize) {
        let already = names(&text);
        let mut seen = BTreeSet::new();
        let mut pending = Vec::new();
        let mut wrappers = String::new();
        let mut count = 0;
        for f in &b.funcs {
            if only.is_some_and(|x| x != f.address) {
                continue;
            }
            if !self.units.contains_key(&f.address) {
                continue;
            }
            let mut name = ident(f);
            if already.contains(name.as_str()) {
                continue;
            }
            if name == "__epx" || !seen.insert(name.clone()) {
                name = format!("epx_{:x}", f.address)
            }
            if let Some(reason) = &self.units[&f.address].guard {
                writeln!(
                    wrappers,
                    "// PARTIAL. An unsupported path returns Err. First issue: {reason}."
                )
                .unwrap()
            }
            pending.push(f.address);
            writeln!(wrappers,"// Register-level translation at {:#x}. Pointer arguments are byte offsets in memory.\n#[allow(non_snake_case)]\npub fn {name}(args: &[u64], memory: &mut [u8]) -> Result<u64, &'static str> {{\n    __epx::run(args, memory, __epx::f_{:x})\n}}\n",f.address,f.address).unwrap();
            count += 1;
        }
        if count == 0 {
            return (text, base);
        }
        if base == 0
            && text
                .lines()
                .all(|l| l.trim().is_empty() || l.trim().starts_with("//"))
        {
            text.clear()
        }
        text.push_str("\n// The following functions use a checked, register-level ABI.\n");
        text.push_str(&wrappers);
        text.push_str("#[allow(dead_code,unused_variables,unused_parens,unused_mut,unused_assignments,non_snake_case)]\nmod __epx {\n");
        text.push_str(include_str!("lift_runtime.in"));
        writeln!(text,"pub(super) fn run(args:&[u64], mem:&mut [u8], f:fn(&mut Cpu<'_>,u32)->R<()>) -> R<u64> {{\n    let mut cpu=Cpu::new(args,mem,{})?;\n    f(&mut cpu,0)?;\n    Ok(cpu.r[0])\n}}",self.abi).unwrap();
        let mut emitted = BTreeSet::new();
        while let Some(t) = pending.pop() {
            if !emitted.insert(t) {
                continue;
            }
            let u = &self.units[&t];
            pending.extend(u.calls.iter().copied());
            if let Some(simple) = &u.structured {
                writeln!(text,"pub(super) fn f_{t:x}(s:&mut Cpu<'_>,depth:u32)->R<()> {{\n    if depth>=64 {{return Err(\"call depth exceeded\")}}\n{simple}\n}}").unwrap();
                continue;
            }
            writeln!(text,"pub(super) fn f_{t:x}(s:&mut Cpu<'_>,depth:u32)->R<()> {{\n    if depth>=64 {{return Err(\"call depth exceeded\")}}\n    let mut pc={t:#x}u64;\n    loop {{\n        s.tick(1)?;\n        match pc {{\n{}            _=>return Err(\"bad block\"),\n        }}\n    }}\n}}",u.body).unwrap()
        }
        text.push_str("}\n");
        (text, base + count)
    }
}
pub fn typecheck(src: &str) -> io::Result<()> {
    let mut child = Command::new("rustc")
        .args([
            "--crate-name",
            "epoxite_check",
            "--edition=2021",
            "--crate-type=lib",
            "--emit=metadata=-",
            "--error-format=short",
            "-Awarnings",
            "-",
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| io::Error::other(format!("Rust validation requires rustc: {e}")))?;
    let mut pipe = child.stdin.take().unwrap();
    let result = std::thread::scope(|scope| {
        let writer = scope.spawn(move || pipe.write_all(src.as_bytes()));
        let result = child.wait_with_output()?;
        let write = writer
            .join()
            .map_err(|_| io::Error::other("rustc pipe failed"))?;
        if result.status.success() {
            write?
        }
        Ok::<_, io::Error>(result)
    })?;
    if result.status.success() {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&result.stderr)
        .chars()
        .take(1200)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    Err(io::Error::other(format!(
        "rustc rejected generated code: {msg}"
    )))
}
pub struct Output {
    pub source: String,
    pub count: usize,
    pub report: String,
}
// Rank source-level candidates separately from the checked machine fallback.
// A standalone function must also type-check independently of other exports.
fn clean(p: &Plan, f: &Function) -> Option<String> {
    if let Some(model) = p.models.get(&f.address) {
        return Some(format!("pub fn {}{}", ident(f), model.signature));
    }
    let u = p.units.get(&f.address)?;
    if u.guard.is_some() {
        return None;
    }
    Some(format!("pub fn {}{}", ident(f), u.pretty.as_ref()?))
}
fn clean_bundle(p: &Plan, b: &BinaryInfo, f: &Function) -> Option<String> {
    let mut pending = vec![f.address];
    let mut seen = BTreeSet::new();
    let mut src = String::new();
    while let Some(a) = pending.pop() {
        if !seen.insert(a) {
            continue;
        }
        if seen.len() > 128 || src.len() > 256 * 1024 {
            return None;
        }
        if let Some(model) = p.models.get(&a) {
            pending.extend(&model.helpers);
        } else if let Some(u) = p.units.get(&a).filter(|u| u.linked) {
            pending.extend(&u.calls)
        }
        let func = if a == f.address {
            f
        } else {
            b.funcs.iter().find(|x| x.address == a)?
        };
        if !src.is_empty() {
            src.push('\n')
        }
        src.push_str(&clean(p, func)?);
    }
    Some(src)
}
fn structured(src: &str) -> bool {
    [
        "&Record",
        ".clamp(",
        ".abs_diff(",
        " -> bool {",
        " -> &'static str {",
        "match ",
        "&[u",
        "&mut [u",
        "for &",
        "for j in ",
        "while ",
        "else if ",
    ]
    .iter()
    .any(|k| src.contains(k))
}
fn score(src: &str) -> usize {
    if structured(src) {
        return src.len() / 8;
    }
    src.len() + src.matches(" as ").count() * 10 + src.matches("unsafe").count() * 24
}
// Keep a helper's exact checked signature when the matching entry point
// needs it. A stand-alone legacy leaf can otherwise win on character count.
fn align_helper(src: &mut String, helper: &str) -> bool {
    if src.contains(helper.trim_end()) {
        return true;
    }
    let Some((head, _)) = helper.split_once('(') else {
        return false;
    };
    let Some(name) = head.strip_prefix("pub fn ") else {
        return false;
    };
    if src.matches(&format!("{name}(")).count() != 1 {
        return false;
    }
    let Some(start) = src.find(&format!("{head}(")) else {
        return false;
    };
    if start != 0 && !src[..start].ends_with('\n') {
        return false;
    }
    let Some(end) = src[start..].find("\n}\n") else {
        return false;
    };
    if src[start..start + end].contains("\npub ") {
        return false;
    }
    src.replace_range(start..start + end + 3, helper);
    true
}
fn add_clean(b: &BinaryInfo, p: &Plan, src: &mut String, count: &mut usize) {
    let mut required = BTreeSet::new();
    for (&addr, model) in &p.models {
        required.insert(addr);
        required.extend(&model.helpers);
    }
    for (&addr, u) in &p.units {
        if u.linked {
            required.insert(addr);
            required.extend(&u.calls)
        }
    }
    if !required.is_empty() && src.len() < 1024 * 1024 {
        for f in b.funcs.iter().filter(|f| required.contains(&f.address)) {
            if let Some(code) = clean(p, f) {
                align_helper(src, &code);
            }
        }
    }
    let mut existing: BTreeSet<String> = names(src).into_iter().map(str::to_owned).collect();
    for f in &b.funcs {
        let Some(code) = clean(p, f) else { continue };
        let name = ident(f);
        if existing.insert(name.clone()) {
            if *count == 0
                && src
                    .lines()
                    .all(|l| l.trim().is_empty() || l.trim().starts_with("//"))
            {
                src.clear()
            }
            src.push_str(&code);
            src.push('\n');
            *count += 1;
        } else if src.len() < 256 * 1024 {
            // Leave multi-function references and specialized entry points intact.
            let prefix = format!("pub fn {name}(");
            if name == "main" || src.matches(&format!("{name}(")).count() != 1 {
                continue;
            }
            let Some(start) = src.find(&prefix) else {
                continue;
            };
            if start > 0 && !src[..start].ends_with('\n') {
                continue;
            }
            let Some(len) = src[start..].find("\n}\n") else {
                continue;
            };
            let end = start + len + 3;
            if score(&code) < score(&src[start..end]) {
                src.replace_range(start..end, &code)
            }
        }
    }
}
#[cfg(test)]
fn select(b: &BinaryInfo, key: &str) -> io::Result<String> {
    select_mode(b, key, false, false)
}
pub fn select_mode(b: &BinaryInfo, key: &str, machine: bool, strict: bool) -> io::Result<String> {
    let addr = key
        .strip_prefix("0x")
        .and_then(|v| u64::from_str_radix(v, 16).ok());
    let mut found = b
        .funcs
        .iter()
        .filter(|f| Some(f.address) == addr || key == f.name || key == ident(f));
    let f = found
        .next()
        .ok_or_else(|| io::Error::other("function not found, use epoxite functions FILE"))?;
    if found.next().is_some() {
        return Err(io::Error::other("ambiguous name, use the 0x address"));
    }
    if !machine && f.name == "main" {
        if let Some(code) = report::standalone(b) {
            return Ok(code);
        }
    }
    let p = Plan::build(b, Some(f.address));
    if !machine {
        let mut choices = Vec::new();
        if let Some(main) = launcher::recover(b, &p, f) {
            choices.push(
                format!("{}\n{}", main.helper, main.entry)
                    .trim_start()
                    .to_owned(),
            );
        }
        if let Some(s) = clean_bundle(&p, b, f) {
            if p.models.contains_key(&f.address) && typecheck(&s).is_ok() {
                return Ok(s);
            }
            choices.push(s)
        }
        if b.raw {
            if let Some(s) = crate::linear::emit(b) {
                choices.push(s)
            }
        }
        if let Some(s) = b.source_for(f) {
            if names(&s).contains(ident(f).as_str()) {
                choices.push(s)
            }
        }
        choices.sort_by_key(|s| score(s));
        for candidate in choices {
            if typecheck(&candidate).is_ok() {
                return Ok(candidate);
            }
        }
    }
    if let Some(reason) = p.errors.get(&f.address) {
        return Err(io::Error::other(reason.clone()));
    }
    if strict {
        return Err(io::Error::other(
            "No standalone readable translation. Omit --readable-only for register recovery.",
        ));
    }
    let (src, n) = p.emit(b, String::new(), 0, Some(f.address));
    if n == 0 {
        return Err(io::Error::other("no translation for function"));
    }
    typecheck(&src)?;
    Ok(src)
}
// For a standalone program a known zero exit status is Rust's default.
pub(crate) fn simple_program(b: &BinaryInfo) -> Option<String> {
    let f = b.funcs.iter().find(|f| f.name == "main")?;
    let p = Plan::build(b, Some(f.address));
    let main = launcher::recover(b, &p, f)?;
    let source = format!("{}\nfn main() {{\n{}}}\n", main.helper, main.body)
        .trim_start()
        .to_owned();
    typecheck(&source).ok()?;
    Some(source)
}
pub fn recover(b: &BinaryInfo, uniform: bool) -> io::Result<Output> {
    recover_mode(b, uniform, false)
}
pub fn recover_mode(b: &BinaryInfo, uniform: bool, strict: bool) -> io::Result<Output> {
    let mut note = String::new();
    let (mut original, mut count) = if uniform {
        (String::new(), 0)
    } else {
        b.generated_source()
    };
    let special = original.starts_with(crate::linear::MARKER)
        || original.starts_with(crate::finale_decoder::BANNER)
        || original.starts_with(crate::finale_revisions::BANNER)
        || original.starts_with(crate::finale_routes::BANNER)
        || original.starts_with(crate::finale_tail::BANNER)
        || original.starts_with(crate::finale_tail::REPORT);
    let p = if special {
        Plan {
            models: BTreeMap::new(),
            roles: BTreeMap::new(),
            units: BTreeMap::new(),
            errors: BTreeMap::new(),
            abi: 255,
        }
    } else {
        Plan::build(b, None)
    };
    let mut main_detail = None;
    if !uniform && !special {
        add_clean(b, &p, &mut original, &mut count);
        if !names(&original).contains("main") {
            if let Some(program) = report::app(b, Some(&p), false) {
                if let Some((_, _, _, entry)) = program.items.last() {
                    let code = format!("{original}\n{entry}");
                    if typecheck(&code).is_ok() {
                        original = code;
                        count += 1;
                        main_detail = Some(
                            "file or stdin, five helper calls and formatted output (inferred)"
                                .into(),
                        );
                    }
                }
            }
        }
        if !names(&original).contains("main") {
            if let Some(main) = b
                .funcs
                .iter()
                .find(|f| f.name == "main")
                .and_then(|f| launcher::recover(b, &p, f))
            {
                if align_helper(&mut original, &main.helper)
                    || main
                        .helper
                        .lines()
                        .filter(|s| s.starts_with("pub fn "))
                        .all(|s| original.lines().any(|l| l == s))
                {
                    if count == 0
                        && original
                            .lines()
                            .all(|l| l.trim().is_empty() || l.trim().starts_with("//"))
                    {
                        original.clear()
                    } else {
                        original.push('\n')
                    }
                    original.push_str(&main.entry);
                    main_detail = Some(main.detail);
                    count += 1;
                }
            }
        }
    }
    let mut high: BTreeSet<String> = names(&original).into_iter().map(str::to_string).collect();
    let (mut source, mut total) = if strict {
        (original.clone(), count)
    } else {
        p.emit(b, original.clone(), count, None)
    };
    if total != 0 {
        if let Err(e) = typecheck(&source) {
            if uniform || special || strict {
                return Err(e);
            }
            note = format!("# Combined output failed validation: {e}\n");
            let alt = p.emit(b, String::new(), 0, None);
            if alt.1 > 0 && typecheck(&alt.0).is_ok() {
                source = alt.0;
                total = alt.1;
                high.clear();
            } else if count > 0 && typecheck(&original).is_ok() {
                source = std::mem::take(&mut original);
                total = count;
            } else {
                return Err(e);
            }
            source = format!(
                "// Partial recovery. See --coverage for validation diagnostics.\n{source}"
            );
        }
    }
    let emitted = names(&source);
    let mut report = format!(
        "# {} ranges, {} generated, rustc metadata: {}\n{note}address\tname\tstatus\tdetails\trole\n",
        b.funcs.len(),
        total,
        if total == 0 { "no output" } else { "pass" }
    );
    for f in &b.funcs {
        let name = ident(f);
        let (kind, info) = if high.contains(&name) {
            (
                "readable",
                if name == "main" {
                    main_detail.clone().unwrap_or_default()
                } else if let Some(model) = p.models.get(&f.address) {
                    if model.helpers.is_empty() {
                        model.note.to_owned()
                    } else {
                        format!(
                            "{}, calls {}",
                            model.note,
                            model
                                .helpers
                                .iter()
                                .map(|t| format!("{t:#x}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                } else if let Some(unit) = p.units.get(&f.address).filter(|u| u.linked) {
                    format!(
                        "direct calls to {}",
                        unit.calls
                            .iter()
                            .map(|t| format!("{t:#x}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else {
                    String::new()
                },
            )
        } else if emitted.contains(name.as_str()) && p.units.contains_key(&f.address) {
            let u = &p.units[&f.address];
            if let Some(reason) = &u.guard {
                ("partial", reason.clone())
            } else {
                (
                    "register",
                    format!("{} blocks, {} direct dependencies", u.blocks, u.calls.len()),
                )
            }
        } else {
            (
                "skipped",
                p.errors
                    .get(&f.address)
                    .cloned()
                    .unwrap_or_else(|| "not emitted individually".into()),
            )
        };
        writeln!(
            report,
            "{:#x}\t{}\t{kind}\t{info}\t{}",
            f.address,
            f.name.escape_default(),
            p.roles.get(&f.address).copied().unwrap_or("unknown")
        )
        .unwrap();
    }
    if total == 0 && source.is_empty() {
        source = "// No supported function. Use --coverage for details.\n".into()
    }
    let statuses = |kind: &str| {
        report
            .lines()
            .filter(|line| line.split('\t').nth(2) == Some(kind))
            .count()
    };
    let (readable, register, partial, skipped) = (
        statuses("readable"),
        statuses("register"),
        statuses("partial"),
        statuses("skipped"),
    );
    report = report.replacen(
        " generated, rustc",
        &format!(" generated ({readable} readable, {register} register, {partial} partial), {skipped} skipped, rustc"),
        1,
    );
    Ok(Output {
        source,
        count: total,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn raw(arch: &str, bytes: &[u8]) -> BinaryInfo {
        crate::machine::input(std::path::Path::new("unit.raw"), Some(arch), 0, Some(bytes)).unwrap()
    }
    fn pretty_hex(hex: &str) -> Option<String> {
        let bytes = crate::machine::parse(hex, false).unwrap();
        let b = crate::machine::input(
            std::path::Path::new("x.raw"),
            Some("x86_64"),
            0x800,
            Some(&bytes),
        )
        .unwrap();
        Plan::build(&b, None).units.get(&0x800)?.pretty.clone()
    }
    // Perturb one instruction in each optimized kernel. A partial match must
    // never produce the same high-level algorithm as the original.
    #[test]
    fn guard_rec() {
        let hex = "85ff74155389f8d1e889fb89c7e8eeffffffc1c00531d85bc3b807000000c3";
        let good = pretty_hex(hex).expect("supported optimized kernel");
        assert_ne!(pretty_hex(&hex.replacen("d1e8", "9090", 1)), Some(good));
    }
    #[test]
    fn guard_fields() {
        let hex = "0fb74f02034f040fb60731c8c3";
        let good = pretty_hex(hex).expect("supported optimized kernel");
        assert_ne!(
            pretty_hex(&hex.replacen("0fb74f02", "0fb74f03", 1)),
            Some(good)
        );
    }
    #[test]
    fn guard_total() {
        let hex = "4885f6740c4883fe08730931c031c9eb5731c0c34889f14883e1f8660fefc031c0660fefc966662e0f1f840000000000f30f6f1487660ffecaf30f6f548710660ffec24883c0084839c175e4660ffec1660f70c8ee660ffec8660f70c155660ffec1660f7ec0eb0603048f48ffc14839ce75f5c3";
        let good = pretty_hex(hex).expect("supported optimized kernel");
        assert_ne!(
            pretty_hex(&hex.replacen("4883c008", "4883c004", 1)),
            Some(good)
        );
    }
    #[test]
    fn guard_nested() {
        let hex = "85ff0f84a300000089f183e10389f283e2fc4531c0b807000000eb100f1f400041ffc04139f80f847e00000085f674f04531c983fe04724d4531c90f1f4400004589cac1c0054531c14101c141c1c105418d42014431c04401c8c1c005458d5a024531c34101c3458d4a0441c1c3054183c2034531c24489d04401d84139d175bf85c9749b4189ca0f1f840000000000458d5901c1c0054531c14401c84589d941ffca75ebe976ffffffc3b807000000c3";
        let good = pretty_hex(hex).expect("supported optimized kernel");
        assert_ne!(pretty_hex(&hex.replacen("c1c005", "c1c006", 1)), Some(good));
    }
    #[test]
    fn guard_digest() {
        let hex = "4885f6741489f183e1034883fe04730fb80700000031d2eb6cb807000000c34883e6fcb80700000031d2660f1f4400004189c041c1e0054101c00fb604174431c04189c041c1e0054101c00fb64417014431c04189c041c1e0054101c00fb64417024431c04189c041c1e0054101c00fb64417034883c2044431c04839d675b04885c974204801d731d2660f1f44000089c6c1e60501c60fb6041731f048ffc24839d175ebc3";
        let good = pretty_hex(hex).expect("supported optimized kernel");
        assert_ne!(
            pretty_hex(&hex.replacen("41c1e005", "41c1e006", 1)),
            Some(good)
        );
    }
    fn typed_hex(arch: &str, hex: &str) -> Option<String> {
        let bytes = crate::machine::parse(hex, false).unwrap();
        let b = raw(arch, &bytes);
        let plan = Plan::build(&b, None);
        clean(&plan, &b.funcs[0])
    }
    #[test]
    fn slice_query_rejects_mismatched_guards_and_steps() {
        for (arch, name, from, to, marker) in [
            ("x86_64", "any", "488d4801", "488d4802", "contains("),
            ("aarch64", "over", "091100d1", "090500d1", ".any("),
            ("x86_64", "suffix", "fe02", "fe01", "ends_with("),
            ("aarch64", "suffix", "3f0800f1", "3f0400f1", "ends_with("),
            ("aarch64", "found", "21040091", "21080091", ".position("),
            ("x86_64", "found", "48ffc2", "48ffca", ".position("),
            ("x86_64", "fourth", "0fb65703", "0fb65704", ".get(3)"),
            ("x86", "at_end", "5410ff", "5410fe", ".last()"),
            ("aarch64", "at_end", "08f15f38", "08e15f38", ".last()"),
            ("x86_64", "bits", "f6c7", "f6c6", "x & 0x1f"),
        ] {
            let code = include_str!("../examples/query.tsv")
                .lines()
                .find_map(|s| s.strip_prefix(&format!("{arch}\t{name}\t")))
                .unwrap();
            let changed = code.replacen(from, to, 1);
            assert_ne!(changed, code);
            assert!(
                typed_hex(arch, code).unwrap().contains(marker),
                "{arch} {name}"
            );
            assert!(
                !typed_hex(arch, &changed).is_some_and(|s| s.contains(marker)),
                "{arch} {name}"
            );
        }
    }

    #[test]
    fn clean_keeps_calls_and_all_restores_independent_helpers() {
        let mut b = raw("x86_64", &[0xc3; 6]);
        b.raw = false;
        b.funcs = (0..6)
            .map(|i| Function {
                name: if i == 5 {
                    "user_value".into()
                } else {
                    format!("sub_{i}_frame")
                },
                address: i,
                offset: i as usize,
                size: 1,
            })
            .collect();
        let code="pub fn recovered_0(x: u32) -> u32 {\n    x.wrapping_add(recovered_1())\n}\n\n\
                  pub fn recovered_1() -> u32 {\n    7u32\n}\n\n\
                  pub fn recovered_2() -> u32 {\n    1u32\n}\n\n\
                  pub fn recovered_3(x: u64) -> u64 {\n    x\n}\n\n\
                  pub fn recovered_4() -> &'static str {\n    \"description() is deprecated; use Display\"\n}\n\n\
                  pub fn user_value() -> u32 {\n    42u32\n}\n";
        let report = "0x1\tname\treadable\t\truntime\n0x2\tname\treadable\t\trust-library\n";
        let clean =
            style::render(&b, code.into(), style::View::Clean, report, false, false).unwrap();
        assert_eq!(clean.omitted.lines().count(), 4, "{}", clean.omitted);
        assert!(clean.code.contains("user_value()") && clean.code.contains("7u32"));
        assert!(!clean.code.contains("deprecated"));
        let all = style::render(&b, code.into(), style::View::Clean, report, true, false).unwrap();
        assert_eq!(all.omitted.lines().count(), 1);
        assert_eq!(all.names.lines().count(), 7);
        assert!(all.code.contains("deprecated"));
    }

    #[test]
    fn option_tag_and_payload_on_three_architectures() {
        for (arch, hex) in [
            ("aarch64", "1fc80071e103002ae0279f1ac0035fd6"),
            ("x86", "8b4c240431c083f9320f92c089cac3"),
            ("x86_64", "31c083ff320f92c089fac3"),
        ] {
            let code = typed_hex(arch, hex).unwrap();
            assert!(
                code.contains("Option<u32>") && code.contains("then_some(x)"),
                "{code}"
            );
        }
    }

    #[test]
    fn direct_byte_payload_survives_partial_register_writes() {
        for (arch, hex) in [
            (
                "aarch64",
                "5f0001eb820000540168623820008052c0035fd6e0031f2ac0035fd6",
            ),
            (
                "x86",
                "8b44240c3b442408730e8b4c24040fb61401b801000000c331c0c3",
            ),
            ("x86_64", "4839f273038a0c174839f20f92c089cac3"),
        ] {
            let code = typed_hex(arch, hex).unwrap();
            assert!(
                code.contains("Option<u8>") && code.contains("data.get(index)"),
                "{code}"
            );
        }
        let first = typed_hex("x86_64", "4885f674048a17eb004885f60f95c0c3").unwrap();
        assert!(first.contains("data.first().copied()"), "{first}");
    }

    #[test]
    fn option_checked_overflow_requires_the_correct_flag() {
        let good = typed_hex("x86_64", "31c083eff70f92c188c889fac3").unwrap();
        assert!(good.contains("x.checked_add(9)"), "{good}");
        let changed = "31c083eff70f92c188c889fac3".replace("92c1", "93c1");
        assert_ne!(typed_hex("x86_64", &changed), Some(good));
    }

    #[test]
    fn llvm_shared_remainder() {
        let hex="85ff741389f983e10783ff08730cba0100000031f6eb2e31c0c383e7f8ba0100000031f66666662e0f1f84000000000001d601f201d601f201d601f201d601f283c7f875eb89f085c974110f1f44000089d089f201c289c6ffc975f4c3";
        let code = typed_hex("x86_64", hex).unwrap();
        assert!(
            code.contains("for _ in 0..n") && code.contains("wrapping_add(b)"),
            "{code}"
        );
        assert_ne!(
            typed_hex("x86_64", &hex.replacen("83e107", "83e103", 1)),
            Some(code)
        );
    }

    #[test]
    fn alternate_accumulator_needs_equal_tail() {
        let hex="4885f6741589f183e1034883fe047310ba090000004531c0eb66b809000000c34883e6fcba090000004531c00f1f4000420fb604074189d141c1e1044101d14131c1420fb64407014489cac1e2044401ca31c2420fb64407024189d141c1e1044101d14131c1420fb64407034489cac1e2044401ca31c24983c0044c39c675b089d04885c974204c01c731f689d06690440fb60437c1e00401d04431c048ffc689c24839f175e9c3";
        let code = typed_hex("x86_64", hex).unwrap();
        assert!(
            code.contains("wrapping_mul(17)") && code.contains("9u32"),
            "{code}"
        );
        assert_ne!(
            typed_hex("x86_64", &hex.replace("c1e004", "c1e003")),
            Some(code)
        );
    }

    #[test]
    fn every_vector_lane_and_the_tail_use_the_same_operation() {
        for (hex,op) in [("4885f6740c4883fe08730931c031c9eb5f31c0c34889f14883e1f8660fefc031c0660fefc966662e0f1f840000000000f30f6f1487660fefc2f30f6f548710660fefca4883c0084839c175e4660fefc8660f70c1ee660fefc1660f70c855660fefc8660f7ec84839f174100f1f44000033048f48ffc14839ce75f5c3","^"),("4885f6740f4883fe08730fb8ffffffff31c9eb5cb8ffffffffc34889f14883e1f8660f76c031c0660f76c90f1f440000f30f6f1487660fdbc2f30f6f548710660fdbca4883c0084839c175e4660fdbc8660f70c1ee660fdbc1660f70c855660fdbc8660f7ec84839f174100f1f44000023048f48ffc14839ce75f5c3","&"),("4885f6740c4883fe08730931c031c9eb5f31c0c34889f14883e1f8660fefc031c0660fefc966662e0f1f840000000000f30f6f1487660febc2f30f6f548710660febca4883c0084839c175e4660febc8660f70c1ee660febc1660f70c855660febc8660f7ec84839f174100f1f4400000b048f48ffc14839ce75f5c3","|")] {
            let code=typed_hex("x86_64",hex).unwrap();
            assert!(code.contains(&format!("acc {op} item")),"{code}");
            assert_ne!(typed_hex("x86_64",&hex.replace("4883c008","4883c004")),Some(code));
        }
        assert!(typed_hex("x86_64",&"4885f6740c4883fe08730931c031c9eb5f31c0c34889f14883e1f8660fefc031c0660fefc966662e0f1f840000000000f30f6f1487660fefc2f30f6f548710660fefca4883c0084839c175e4660fefc8660f70c1ee660fefc1660f70c855660fefc8660f7ec84839f174100f1f44000033048f48ffc14839ce75f5c3".replace("33048f","03048f"))
            .is_none_or(|s|!s.contains("acc ^ item")));
    }

    #[test]
    fn mapped_sse_reduction_checks_scalar_tail() {
        let hex="4885f6740c4883fe08730931c031c9eb6f31c0c34889f14883e1f8660fefc031c0660f76d2660fefc90f1f8000000000f30f6f1c87660ffec3f30f6f5c8710660ffecb660ffac2660ffaca4883c0084839c175dc660ffec8660f70c1ee660ffec1660f70c855660ffec8660f7ec84839f1741c666666662e0f1f8400000000008b148f01d0ffc048ffc14839ce75f1c3";
        let code = typed_hex("x86_64", hex).unwrap();
        assert!(code.contains("item.wrapping_add(1)"), "{code}");
        assert_ne!(
            typed_hex("x86_64", &hex.replace("ffc048ff", "909048ff")),
            Some(code)
        );
    }

    #[test]
    fn recursion_must_decrease_without_underflow() {
        let hex = "b80100000083ff0176115389fb8d7bffe8ebffffffc1c00531d85bc3";
        let code = typed_hex("x86_64", hex).unwrap();
        assert!(
            code.contains("n < 2") && code.contains("rotate_left(5)"),
            "{code}"
        );
        assert!(typed_hex("x86_64", &hex.replace("8d7bff", "8d7bfd"))
            .is_none_or(|s| !s.contains("n - 3")));
    }

    #[test]
    fn folded_recursion_preserves_both_steps() {
        let hex="55535089fb31ed83ff02721631ed66908d7bffe8e8ffffff83c3fe01c583fb0177ee01dd89e84883c4085b5dc3";
        let code = typed_hex("x86_64", hex).unwrap();
        assert!(
            code.contains("while n >= 2") && code.contains("n -= 2"),
            "{code}"
        );
        assert!(typed_hex("x86_64", &hex.replace("83c3fe", "83c3fd"))
            .is_none_or(|s| !s.contains("while n")));
    }

    #[test]
    fn indirect_jump_retains_a_guard_after_full_pointer_copy() {
        let hex = "48b800100000000000004989c341ffe3";
        let b = raw("x86_64", &crate::machine::parse(hex, false).unwrap());
        let g = decode(&Image::new(&b, 1), &b.funcs[0]).unwrap();
        let last = g.map.values().last().unwrap();
        assert!(matches!(last.flow, Flow::Jump(0x1000)) && last.indirect == Some(11));
        assert!(!last.text.is_empty());
        let mut known = [None; 32];
        known[0] = Some(0x1_0000_1000);
        let short = Action::Assign(Some(11), 32, plain::E::RegIn(0), false);
        assert!(copied_pointer(&short, 1, &known).is_none());
    }
    #[test]
    fn neon_pair_logic_requires_the_same_scalar_operation() {
        for (vector, scalar, op) in [(0x4ea11c00, 0x2a090100, "|"), (0x4e211c00, 0x0a090100, "&")] {
            // LDP two vectors, combine, fold their high/low pairs, then two words.
            let mut words: [u32; 8] = [
                0xad400400,
                vector,
                0x5e180401,
                vector & !0x40000000,
                0x9e660008,
                0xd360fd09,
                scalar,
                0xd65f03c0,
            ];
            let fold = |words: &[u32]| {
                let bytes = words
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>();
                let b = raw("aarch64", &bytes);
                clean(&Plan::build(&b, None), &b.funcs[0])
            };
            let code = fold(&words).expect("NEON word fold");
            assert!(
                code.contains("[u32; 8]") && code.contains(&format!("acc {op} item")),
                "{code}"
            );
            words[6] = 0x4a090100;
            assert!(fold(&words).is_none());
        }
    }

    #[test]
    fn arm64_deferred_result_tag() {
        // cmp w0,#25; mov w9,#500; cset w8,hi; csel w1,w9,w0,hi;
        // mov w0,w8; ret. The conditional select still reads the original w0.
        let hex = "1f640071893e8052e8979f1a2181801ae003082ac0035fd6";
        let code = typed_hex("aarch64", hex).unwrap();
        assert!(code.contains("-> Result<u32, u32>"), "{code}");
        assert!(
            code.contains("if x <= 25 { Ok(x) } else { Err(500u32) }"),
            "{code}"
        );
        // Use different constants and different scratch registers.
        let other = "1f1c0071aa0f8052eb979f1a4181801ae0030b2ac0035fd6";
        let code = typed_hex("aarch64", other).unwrap();
        assert!(
            code.contains("if x <= 7 { Ok(x) } else { Err(125u32) }"),
            "{code}"
        );
    }

    #[test]
    fn arm64_deferred_tag_has_to_reach_the_return() {
        let hex = "1f640071893e8052e8979f1a2181801ae003082ac0035fd6";
        for changed in [
            hex.replace("e003082a", "e003092a"), // different source register
            hex.replace("2181801a", "2101801a"), // unrelated selector
            hex.replace("e003082a", "08008052e003082a"), // overwrite the saved tag
        ] {
            assert!(typed_hex("aarch64", &changed).is_none_or(|s| !s.contains("Result<")));
        }
    }

    #[test]
    fn arm64_saved_condition_survives_another_compare() {
        let hex = "1f640071893e8052e8979f1a2181801a1f100071e003082ac0035fd6";
        let code = typed_hex("aarch64", hex).unwrap();
        assert!(
            code.contains("if x <= 25 { Ok(x) } else { Err(500u32) }"),
            "{code}"
        );
    }

    #[test]
    fn arm64_carry_guard_controls_checked_add() {
        for hex in [
            "1f24003101240011e8279f1ae003082ac0035fd6",
            "1f240031e8279f1a01240011e00308aac0035fd6",
            "01240031e0279f1ac0035fd6",
        ] {
            let code = typed_hex("aarch64", hex).unwrap();
            assert!(code.contains("checked_add(9"), "{code}");
            assert!(typed_hex("aarch64", &hex.replace("279f1a", "379f1a"))
                .is_none_or(|s| !s.contains("checked_add(")));
        }
        let different = "1f240031011c0011e8279f1ae003082ac0035fd6";
        assert!(typed_hex("aarch64", different).is_none_or(|s| !s.contains("checked_add(")));
    }

    #[test]
    fn arm64_shared_return_with_uninitialized_none_payload() {
        for (hex, expr) in [
            (
                "610000b408004039010000143f0000f1e103082ae0079f1ac0035fd6",
                "data.first()",
            ),
            (
                "5f0001eb42000054086862385f0001ebe103082ae0279f1ac0035fd6",
                "data.get(index)",
            ),
            (
                "610000b408004039010000143f0000f1e0079f1ae10308aac0035fd6",
                "data.first()",
            ),
            (
                "5f0001eb42000054086862385f0001ebe0279f1ae10308aac0035fd6",
                "data.get(index)",
            ),
        ] {
            let code = typed_hex("aarch64", hex).unwrap();
            assert!(code.contains("Option<u8>") && code.contains(expr), "{code}");
        }
        // Never allow an undefined scratch value on the Some path.
        let invalid = "5f0001eb42000054086862385f0001ebe103092ae0279f1ac0035fd6";
        assert!(typed_hex("aarch64", invalid).is_none_or(|s| !s.contains("data.get(index)")));
    }

    #[test]
    fn aarch64_lookup_model() {
        let code = typed_hex(
            "aarch64",
            "5f0001eb82000054017862b820008052c0035fd6e0031f2ac0035fd6",
        )
        .unwrap();
        assert!(code.contains("data.get(index).copied()"), "{code}");
    }
    #[test]
    fn aarch64_checked_model() {
        let code = typed_hex(
            "aarch64",
            "680c80521f90007109200311e0979f1a0181891ac0035fd6",
        )
        .unwrap();
        assert!(code.contains("Result<u32, u32>"), "{code}");
    }
    #[test]
    fn aarch64_maybe_model() {
        let code = typed_hex("aarch64", "0804000b1f8c0171e0279f1a01050011c0035fd6").unwrap();
        assert!(code.contains("Option<u32>"), "{code}");
    }
    #[test]
    fn aarch64_starts_model() {
        let code=typed_hex("aarch64","3f0c00f10301005408084039090040791fbd0171c8ec8d522001487ae0179f1ac0035fd6e0031f2ac0035fd6").unwrap();
        assert!(code.contains("data.starts_with"), "{code}");
    }
    #[test]
    fn aarch64_parse_value_model() {
        let code=typed_hex("aarch64","3f0800f18200005420008052a1008052c0035fd608044039490180520a004039e0031f2a0129091bc0035fd6").unwrap();
        assert!(code.contains("Err(5"), "{code}");
    }
    #[test]
    fn aarch64_details_model() {
        let code = typed_hex(
            "aarch64",
            "680f80521fec0171290180520830881a1f2400710980891a1fc800710081891ac0035fd6",
        )
        .unwrap();
        assert!(code.contains("x.clamp(9, 123)"), "{code}");
    }
    #[test]
    fn aarch64_spill_model() {
        let code=typed_hex("aarch64","ff4300d1e00f00b9e10b00b9e80f40b9e90b40b92801080be80700b9e80740b9e90b40b92001084aff430091c0035fd6").unwrap();
        assert!(code.contains("wrapping_add"), "{code}");
    }
    #[test]
    fn i686_lookup_model() {
        let code = typed_hex(
            "x86",
            "8b44240c3b442408730d8b4c24048b1481b801000000c331c0c3",
        )
        .unwrap();
        assert!(code.contains("data.get(index).copied()"), "{code}");
    }
    #[test]
    fn i686_checked_model() {
        let code = typed_hex(
            "x86",
            "568b4c240831c0ba6300000083f9258db1c80000000f93c00f42d65ec3",
        )
        .unwrap();
        assert!(code.contains("Result<u32, u32>"), "{code}");
    }
    #[test]
    fn i686_maybe_model() {
        let code = typed_hex("x86", "8b4c240431c083f9638d5449010f92c0c3").unwrap();
        assert!(code.contains("Option<u32>"), "{code}");
    }
    #[test]
    fn i686_starts_model() {
        let code = typed_hex(
            "x86",
            "837c240803721b8b4424040fb7080fb6400281f1666f000083f06f6609c80f94c0c331c0c3",
        )
        .unwrap();
        assert!(code.contains("data.starts_with"), "{code}");
    }
    #[test]
    fn i686_parse_value_model() {
        let code = typed_hex(
            "x86",
            "837c240802730bb801000000ba05000000c38b4424040fb6080fb640018d04808d144131c0c3",
        )
        .unwrap();
        assert!(code.contains("Err(5"), "{code}");
    }
    #[test]
    fn i686_details_model() {
        let code = typed_hex(
            "x86",
            "8b4c240483f932760c83f97bb87b0000000f42c1c383f90ab8090000000f43c1c3",
        )
        .unwrap();
        assert!(code.contains("x.clamp(9, 123)"), "{code}");
    }
    #[test]
    fn i686_spill_model() {
        let code = typed_hex(
            "x86",
            "83ec0c8b4c24108b442414894c24088904248b442408030424894424048b44240433042483c40cc3",
        )
        .unwrap();
        assert!(code.contains("wrapping_add"), "{code}");
    }
    #[test]
    fn x86_64_lookup_model() {
        let code = typed_hex("x86_64", "4839f273098b1497b801000000c331c0c3").unwrap();
        assert!(code.contains("data.get(index).copied()"), "{code}");
    }
    #[test]
    fn x86_64_checked_model() {
        let code = typed_hex("x86_64", "8d8fc800000031c083ff250f93c0ba630000000f42d1c3").unwrap();
        assert!(code.contains("Result<u32, u32>"), "{code}");
    }
    #[test]
    fn x86_64_maybe_model() {
        let code = typed_hex("x86_64", "31c083ff630f92c08d147fffc2c3").unwrap();
        assert!(code.contains("Option<u32>"), "{code}");
    }
    #[test]
    fn x86_64_starts_model() {
        let code = typed_hex(
            "x86_64",
            "4883fe0372160fb70735666f00000fb64f0283f16f6609c10f94c0c331c0c3",
        )
        .unwrap();
        assert!(code.contains("data.starts_with"), "{code}");
    }
    #[test]
    fn x86_64_parse_value_model() {
        let code = typed_hex(
            "x86_64",
            "4883fe02730bb801000000ba05000000c30fb6070fb64f018d0c898d144831c0c3",
        )
        .unwrap();
        assert!(code.contains("Err(5"), "{code}");
    }
    #[test]
    fn x86_64_details_model() {
        let code = typed_hex(
            "x86_64",
            "83ff32760c83ff7bb87b0000000f42c7c383ff0ab8090000000f43c7c3",
        )
        .unwrap();
        assert!(code.contains("x.clamp(9, 123)"), "{code}");
    }
    #[test]
    fn x86_64_spill_model() {
        let code = typed_hex(
            "x86_64",
            "897c24fc897424f48b4424fc034424f4894424f88b4424f8334424f4c3",
        )
        .unwrap();
        assert!(code.contains("wrapping_add"), "{code}");
    }
    #[test]
    fn x86_64_lookup_changed_instruction() {
        let hex = "4839f273098b1497b801000000c331c0c3".replacen("7309", "7709", 1);
        assert!(typed_hex("x86_64", &hex).is_none_or(|s| !s.contains("data.get(index)")));
    }
    #[test]
    fn aarch64_starts_changed_instruction() {
        let hex="3f0c00f10301005408084039090040791fbd0171c8ec8d522001487ae0179f1ac0035fd6e0031f2ac0035fd6".replacen("3f0c00f1","3f0800f1",1);
        assert!(typed_hex("aarch64", &hex).is_none_or(|s| !s.contains("data.starts_with")));
    }
    #[test]
    fn i686_parse_value_changed_instruction() {
        let hex = "837c240802730bb801000000ba05000000c38b4424040fb6080fb640018d04808d144131c0c3"
            .replacen("240802", "240801", 1);
        assert!(typed_hex("x86", &hex).is_none_or(|s| !s.contains("Result<u32, u32>")));
    }
    #[test]
    fn x86_64_spill_changed_instruction() {
        let hex = "897c24fc897424f48b4424fc034424f4894424f88b4424f8334424f4c3"
            .replacen("8b4424fc", "8b4424f0", 1);
        assert!(typed_hex("x86_64", &hex).is_none_or(|s| !s.contains("wrapping_add")));
    }
    #[test]
    fn aarch64_spill_changed_instruction() {
        let hex="ff4300d1e00f00b9e10b00b9e80f40b9e90b40b92801080be80700b9e80740b9e90b40b92001084aff430091c0035fd6".replacen("ff430091","ff230091",1);
        assert!(typed_hex("aarch64", &hex).is_none_or(|s| !s.contains("wrapping_add")));
    }
    #[test]
    fn x86_64_details_changed_instruction() {
        let hex = "83ff32760c83ff7bb87b0000000f42c7c383ff0ab8090000000f43c7c3".replacen(
            "b809000000",
            "b814000000",
            1,
        );
        assert!(typed_hex("x86_64", &hex).is_none_or(|s| !s.contains(".clamp(")));
    }
    #[test]
    fn x86_64_starts_changed_instruction() {
        let hex = "4883fe0372160fb70735666f00000fb64f0283f16f6609c10f94c0c331c0c3"
            .replacen("83fe03", "83fe02", 1);
        assert!(typed_hex("x86_64", &hex).is_none_or(|s| !s.contains("starts_with")));
    }
    #[test]
    fn no_byte_payload_without_extra_register() {
        let code = typed_hex("x86_64", "31c083ff630f92c0c3").unwrap();
        assert!(!code.contains("Option<"));
    }
    #[test]
    fn unreadable_is_not_a_function() {
        for bytes in [
            &[0x0f, 0x0b, 0xc3][..],
            &[0xeb, 0xfe],
            &[0xe8, 2, 0, 0, 0, 0xc3],
            &[0xff],
            &[0x48, 0xb8, 1, 2],
        ] {
            let b = raw("x86_64", bytes);
            let result = recover(&b, true).unwrap();
            assert_eq!(result.count, 0);
            assert!(result.report.contains("\tskipped\t"));
        }
    }
    #[test]
    fn reject_wrap_and_truncation() {
        let mut b = raw("x86", &[0xc3]);
        b.funcs[0].address = u64::MAX;
        assert!(Plan::build(&b, None).units.is_empty());
        b.funcs[0].address = 0;
        b.truncated = true;
        assert!(Plan::build(&b, None).units.is_empty());
    }
    #[test]
    fn one_supported_path() {
        let b = raw(
            "x86_64",
            &[0x85, 0xff, 0x74, 2, 0x0f, 0x0b, 0xb8, 42, 0, 0, 0, 0xc3],
        );
        let result = recover(&b, true).unwrap();
        assert_eq!(result.count, 1);
        assert!(result.report.contains("\tpartial\tunsupported at +0x4"));
        assert!(result
            .source
            .contains("return Err(\"unsupported instruction"));
    }
    #[test]
    fn no_guessed_cycle() {
        let b = raw("x86_64", &[0xe8, 0xfb, 0xff, 0xff, 0xff, 0xc3]);
        assert_eq!(recover(&b, true).unwrap().count, 0);
    }
    #[test]
    fn safe_cdecl_reads() {
        let b = [0x8b, 0x44, 0x24, 4, 0x03, 0x44, 0x24, 8, 0xc3];
        let (expr, n) = crate::decompile::recover_i386(&b).unwrap();
        assert_eq!(n, 2);
        assert!(expr.contains("wrapping_add"));
        for code in [
            &[0x8b, 0x44, 0x24, 0, 0xc3][..],
            &[0x8b, 0x44, 0x24, 5, 0xc3],
            &[0x89, 0x44, 0x24, 4, 0xc3],
            &[0x48, 0x8b, 0x44, 0x24, 4, 0xc3],
        ] {
            assert!(crate::decompile::recover_i386(code).is_none());
        }
    }
    #[test]
    fn symbol_path_and_aliases() {
        use crate::decompile_aarch64_cfg::source_name;
        assert_eq!(
            source_name("_RNvCs5cWHcCivPWY_6native6choose", 0x10),
            "rust_native_choose_10"
        );
        assert_eq!(
            source_name("_ZN3foo3bar17h0123456789abcdefE", 2),
            "rust_foo_bar_2"
        );
        assert_eq!(
            source_name("_RNvC999999999999999999999999a", 3),
            "_RNvC999999999999999999999999a"
        );
    }
    #[test]
    fn transitive_status_and_selection() {
        let mut b = raw(
            "x86_64",
            &[
                0xe8, 1, 0, 0, 0, 0xc3, 0x85, 0xff, 0x74, 2, 0x0f, 0x0b, 0x89, 0xf8, 0xc3,
            ],
        );
        b.funcs[0].size = 6;
        b.funcs.push(Function {
            name: "callee".into(),
            address: 6,
            offset: 6,
            size: 9,
        });
        let p = Plan::build(&b, None);
        assert!(p.units[&0]
            .guard
            .as_ref()
            .unwrap()
            .contains("partial dependency"));
        let src = select(&b, "0x0").unwrap();
        assert!(src.contains("fn f_6("));
        assert!(!src.contains("pub fn callee("));
        assert!(select(&b, "bogus").is_err());
    }
    #[test]
    fn validated_output() {
        assert!(typecheck("pub fn bad() -> u64 { false }").is_err());
        assert!(typecheck("pub fn ok() -> u64 { 5 }").is_ok());
    }
    #[test]
    fn bounded_random_prefixes() {
        let mut n = 43u32;
        for arch in ["x86", "x86_64", "aarch64"] {
            for _ in 0..512 {
                let mut data = [0u8; 24];
                for x in &mut data {
                    n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                    *x = (n >> 24) as u8
                }
                data[20..].copy_from_slice(&0xd65f03c0u32.to_le_bytes());
                let b = raw(arch, &data);
                let _ = Plan::build(&b, None);
            }
        }
    }
}

#[cfg(test)]
#[path = "lift_frontier_tests.rs"]
mod frontier_tests;
