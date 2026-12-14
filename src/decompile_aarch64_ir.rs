//! Epoxite v0.e: bounded, instruction-driven symbolic IR for AArch64 integer functions.
//!
//! Unlike a whole-function byte-template recognizer, this module decodes and
//! symbolically evaluates supported instructions in arbitrary order. Registers
//! refer to typed IR nodes, which are simplified and rendered only after every
//! reachable execution path has been checked. The analysis rejects loops,
//! calls, external memory, and unsupported operations rather than guessing.
use std::collections::{BTreeMap, HashSet};

const MAX_INSTRUCTIONS: usize = 512;
const MAX_NODES: usize = 4096;
const MAX_RENDER: usize = 16_384;
const MAX_DEPTH: usize = 22;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Val { id: usize, bits: u8 }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op { Add, Sub, Mul, And, Or, Xor, Shl, Lsr, Asr, Ror, UDiv, SDiv }
#[derive(Clone, Copy, Debug)]
enum Predicate {
    Compare { lhs: Val, rhs: Val, cond: u8 },
    Zero { value: Val, nonzero: bool },
    Bit { value: Val, bit: u8, nonzero: bool },
}
#[derive(Clone, Debug)]
enum Kind {
    Arg(usize), Num(u64), Not(Val), Trunc(Val), Extend(Val),
    Bin(Op, Val, Val), Select(Predicate, Val, Val),
}

struct Arena {
    nodes: Vec<Kind>,
    args: [u8; 8], // 0=unused; 32/64=observed width; 255=contradiction
}
impl Arena {
    fn new() -> Self { Self { nodes: Vec::new(), args: [0; 8] } }
    fn node(&mut self, bits: u8, kind: Kind) -> Option<Val> {
        if !matches!(bits, 32 | 64) || self.nodes.len() >= MAX_NODES { return None; }
        let id = self.nodes.len();
        self.nodes.push(kind);
        Some(Val { id, bits })
    }
    fn kind(&self, v: Val) -> &Kind { &self.nodes[v.id] }
    fn constant(&self, v: Val) -> Option<u64> {
        if let Kind::Num(value) = self.kind(v) { Some(*value) } else { None }
    }
    fn mask(bits: u8) -> u64 { if bits == 32 { u32::MAX as u64 } else { u64::MAX } }
    fn num(&mut self, bits: u8, value: u64) -> Option<Val> {
        self.node(bits, Kind::Num(value & Self::mask(bits)))
    }
    fn arg(&mut self, index: usize, bits: u8) -> Option<Val> {
        if index >= 8 { return None; }
        match self.args[index] {
            0 => self.args[index] = bits,
            x if x == bits => (),
            _ => { self.args[index] = 255; return None; }
        }
        self.node(bits, Kind::Arg(index))
    }
    fn convert(&mut self, value: Val, bits: u8) -> Option<Val> {
        if value.bits == bits { return Some(value); }
        if let Some(n) = self.constant(value) { return self.num(bits, n); }
        match (value.bits, bits) {
            (64, 32) => self.node(32, Kind::Trunc(value)),
            (32, 64) => self.node(64, Kind::Extend(value)),
            _ => None,
        }
    }
    fn not(&mut self, v: Val) -> Option<Val> {
        if let Some(n) = self.constant(v) { return self.num(v.bits, !n); }
        self.node(v.bits, Kind::Not(v))
    }
    fn bin(&mut self, op: Op, a: Val, b: Val) -> Option<Val> {
        if a.bits != b.bits { return None; }
        let bits = a.bits;
        let mask = Self::mask(bits);
        let x = self.constant(a);
        let y = self.constant(b);
        if let (Some(x), Some(y)) = (x, y) {
            let shift = (y as u32) & (bits as u32 - 1);
            let z = match op {
                Op::Add => x.wrapping_add(y), Op::Sub => x.wrapping_sub(y),
                Op::Mul => x.wrapping_mul(y), Op::And => x & y,
                Op::Or => x | y, Op::Xor => x ^ y,
                Op::Shl => x.wrapping_shl(shift), Op::Lsr => x >> shift,
                Op::Asr => if bits == 32 { ((x as u32 as i32) >> shift) as u32 as u64 }
                    else { ((x as i64) >> shift) as u64 },
                Op::Ror => if bits == 32 { (x as u32).rotate_right(shift) as u64 }
                    else { x.rotate_right(shift) },
                Op::UDiv => if y == 0 { 0 } else { x / y },
                Op::SDiv => if y == 0 { 0 } else if bits == 32 {
                    (x as u32 as i32).wrapping_div(y as u32 as i32) as u32 as u64
                } else { (x as i64).wrapping_div(y as i64) as u64 },
            };
            return self.num(bits, z & mask);
        }
        if y == Some(0) {
            match op {
                Op::Add | Op::Sub | Op::Or | Op::Xor | Op::Shl | Op::Lsr | Op::Asr | Op::Ror => return Some(a),
                Op::And | Op::Mul => return self.num(bits, 0),
                Op::UDiv | Op::SDiv => return self.num(bits, 0),
            }
        }
        if y == Some(1) && matches!(op, Op::Mul) { return Some(a); }
        if x == Some(0) && matches!(op, Op::Add | Op::Or | Op::Xor) { return Some(b); }
        if x == Some(0) && matches!(op, Op::Mul | Op::And) { return self.num(bits, 0); }
        if y == Some(mask) && matches!(op, Op::And) { return Some(a); }
        self.node(bits, Kind::Bin(op, a, b))
    }
    fn select(&mut self, condition: Predicate, yes: Val, no: Val) -> Option<Val> {
        if yes.bits != no.bits { return None; }
        if yes == no { return Some(yes); }
        self.node(yes.bits, Kind::Select(condition, yes, no))
    }
    fn emit(&self, value: Val) -> Option<String> {
        let mut budget = MAX_RENDER;
        self.expr(value, 0, &mut budget)
    }
    fn push_budget(budget: &mut usize, text: String) -> Option<String> {
        if text.len() > *budget { return None; }
        *budget -= text.len();
        Some(text)
    }
    fn pred(&self, condition: Predicate, depth: usize, budget: &mut usize) -> Option<String> {
        if depth > 64 { return None; }
        let code = match condition {
            Predicate::Zero {value, nonzero} => {
                let a = self.expr(value, depth + 1, budget)?;
                format!("({a}) {} 0", if nonzero { "!=" } else { "==" })
            }
            Predicate::Bit {value, bit, nonzero} => {
                let a = self.expr(value, depth + 1, budget)?;
                format!("(({a}) & (1_{} << {bit})) {} 0", if value.bits==32 {"u32"} else {"u64"},
                    if nonzero { "!=" } else { "==" })
            }
            Predicate::Compare {lhs, rhs, cond} => {
                let a = self.expr(lhs, depth + 1, budget)?;
                let b = self.expr(rhs, depth + 1, budget)?;
                let (op, signed) = match cond {
                    0 => ("==", false), 1 => ("!=", false),
                    2 => (">=", false), 3 => ("<", false),
                    8 => (">", false), 9 => ("<=", false),
                    10 => (">=", true), 11 => ("<", true),
                    12 => (">", true), 13 => ("<=", true), _ => return None,
                };
                if signed {
                    let t = if lhs.bits == 32 { "i32" } else { "i64" };
                    format!("(({a}) as {t}) {op} (({b}) as {t})")
                } else { format!("({a}) {op} ({b})") }
            }
        };
        Self::push_budget(budget, code)
    }
    fn expr(&self, value: Val, depth: usize, budget: &mut usize) -> Option<String> {
        if depth > 64 { return None; }
        let text = match self.kind(value) {
            Kind::Arg(i) => ["a", "b", "c", "d", "e", "f", "g", "h"].get(*i)?.to_string(),
            Kind::Num(n) => if *n > 4096 { format!("0x{n:x}_u{}", value.bits) }
                else { format!("{n}_u{}", value.bits) },
            Kind::Not(v) => format!("!({})", self.expr(*v, depth + 1, budget)?),
            Kind::Trunc(v) => format!("(({}) as u32)", self.expr(*v, depth + 1, budget)?),
            Kind::Extend(v) => format!("u64::from({})", self.expr(*v, depth + 1, budget)?),
            Kind::Bin(op, a, b) => {
                let x = self.expr(*a, depth + 1, budget)?;
                let y = self.expr(*b, depth + 1, budget)?;
                match op {
                    Op::Add => format!("({x}).wrapping_add({y})"),
                    Op::Sub => format!("({x}).wrapping_sub({y})"),
                    Op::Mul => format!("({x}).wrapping_mul({y})"),
                    Op::And => format!("({x}) & ({y})"),
                    Op::Or => format!("({x}) | ({y})"),
                    Op::Xor => format!("({x}) ^ ({y})"),
                    Op::Shl => format!("({x}).wrapping_shl(({y}) as u32)"),
                    Op::Lsr => format!("({x}).wrapping_shr(({y}) as u32)"),
                    Op::Asr => if value.bits == 32 {
                        format!("((({x}) as i32) >> (({y}) as u32)) as u32")
                    } else { format!("((({x}) as i64) >> (({y}) as u32)) as u64") },
                    Op::Ror => format!("({x}).rotate_right(({y}) as u32)"),
                    Op::UDiv => format!("if ({y}) == 0 {{ 0 }} else {{ ({x}) / ({y}) }}"),
                    Op::SDiv => {
                        let st = if value.bits == 32 { "i32" } else { "i64" };
                        let ut = if value.bits == 32 { "u32" } else { "u64" };
                        format!("if ({y}) == 0 {{ 0 }} else {{ (({x}) as {st}).wrapping_div(({y}) as {st}) as {ut} }}")
                    }
                }
            }
            Kind::Select(cond, yes, no) => {
                let p = self.pred(*cond, depth + 1, budget)?;
                let y = self.expr(*yes, depth + 1, budget)?;
                let n = self.expr(*no, depth + 1, budget)?;
                format!("if {p} {{ {y} }} else {{ {n} }}")
            }
        };
        Self::push_budget(budget, text)
    }
}

#[derive(Clone, Copy)]
enum Flags { Cmp(Val, Val), Zero(Val) }
#[derive(Clone)]
struct State {
    regs: [Option<Val>; 31],
    stack: BTreeMap<(i64, u8), Val>,
    sp: i64,
    fp: Option<i64>,
    saved_lr: bool,
    flags: Option<Flags>,
}
impl State {
    fn new() -> Self { Self {
        regs: [None; 31], stack: BTreeMap::new(), sp: 0, fp: None,
        saved_lr: false, flags: None,
    } }
    fn reg(&mut self, arena: &mut Arena, index: usize, bits: u8) -> Option<Val> {
        if index == 31 { return arena.num(bits, 0); }
        if index >= 31 { return None; }
        if let Some(v) = self.regs[index] { arena.convert(v, bits) }
        else if index < 8 { arena.arg(index, bits) }
        else { None }
    }
    fn set(&mut self, arena: &mut Arena, index: usize, value: Val) -> Option<()> {
        if index == 31 { return Some(()); }
        if index >= 31 { return None; }
        self.regs[index] = Some(if value.bits == 32 { arena.convert(value, 64)? } else { value });
        Some(())
    }
    fn address(&self, base: usize, offset: i64) -> Option<i64> {
        let at = match base { 31 => self.sp, 29 => self.fp?, _ => return None }.checked_add(offset)?;
        (-65536..=65536).contains(&at).then_some(at)
    }
    fn store(&mut self, addr: i64, v: Val) -> Option<()> {
        let width = (v.bits / 8) as i64;
        for (&(offset, bits), _) in &self.stack {
            let size = (bits / 8) as i64;
            if (offset, bits) != (addr, v.bits) && offset < addr + width && addr < offset + size {
                return None;
            }
        }
        self.stack.insert((addr, v.bits), v);
        Some(())
    }
    fn load(&self, addr: i64, bits: u8) -> Option<Val> { self.stack.get(&(addr, bits)).copied() }
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?))
}
fn signed(value: u32, bits: u8) -> i64 {
    let shift = 64 - bits as u32;
    ((value as i64) << shift) >> shift
}
fn destination(pc: usize, delta: i64, size: usize) -> Option<usize> {
    let offset = (pc as i64).checked_add(delta)?;
    if offset < 0 || offset % 4 != 0 || offset >= size as i64 { return None; }
    Some(offset as usize)
}
pub(crate) fn decode_mask(n: u32, immr: u32, imms: u32, bits: u8) -> Option<u64> {
    if bits == 32 && n != 0 { return None; }
    let pattern = (n << 6) | ((!imms) & 63);
    if pattern == 0 { return None; }
    let len = 31 - pattern.leading_zeros();
    if len == 0 || len > 6 { return None; }
    let esize = 1u32 << len;
    if esize > bits as u32 { return None; }
    let levels = esize - 1;
    let s = imms & levels;
    let r = immr & levels;
    if s == levels { return None; }
    let ones = if s == 63 { u64::MAX } else { (1u64 << (s + 1)) - 1 };
    let mask = if esize == 64 { u64::MAX } else { (1u64 << esize) - 1 };
    let element = if r == 0 { ones } else { ((ones >> r) | (ones << (esize - r))) & mask };
    let mut result = 0u64;
    for i in 0..(bits as u32 / esize) { result |= element << (i * esize); }
    Some(result)
}
fn cond_from_flags(flags: Option<Flags>, condition: u8) -> Option<Predicate> {
    match flags? {
        Flags::Cmp(lhs, rhs) if matches!(condition, 0|1|2|3|8|9|10|11|12|13) => {
            Some(Predicate::Compare {lhs, rhs, cond: condition})
        }
        Flags::Zero(value) if condition == 0 || condition == 1 =>
            Some(Predicate::Zero {value, nonzero: condition == 1}),
        _ => None,
    }
}
fn walk(
    bytes: &[u8], mut pc: usize, mut state: State,
    arena: &mut Arena, mut seen: HashSet<usize>, depth: usize, steps: &mut usize,
) -> Option<Val> {
    if depth > MAX_DEPTH { return None; }
    for _ in 0..MAX_INSTRUCTIONS {
        if *steps == 0 || !seen.insert(pc) { return None; }
        *steps -= 1;
        let inst = u32_at(bytes, pc)?;
        let next = pc.checked_add(4)?;
        if inst == 0xd65f03c0 {
            if state.sp != 0 || state.saved_lr { return None; }
            // A mere RET of the incoming X0 could equally be a void function.
            // Do not infer a return value without an actual write to W0/X0.
            return state.regs[0];
        }
        if matches!(inst, 0xd503201f | 0xd503245f | 0xd503249f | 0xd503233f | 0xd50323bf) {
            pc = next; continue;
        }
        // Forward branches become a typed Select node over both final values.
        if inst & 0xff00_0010 == 0x5400_0000 {
            let cond = cond_from_flags(state.flags, (inst & 15) as u8)?;
            let target = destination(pc, signed((inst >> 5) & 0x7ffff, 19) * 4, bytes.len())?;
            if target <= pc { return None; }
            let yes = walk(bytes, target, state.clone(), arena, seen.clone(), depth + 1, steps)?;
            let no = walk(bytes, next, state, arena, seen, depth + 1, steps)?;
            return arena.select(cond, yes, no);
        }
        if inst & 0x7e00_0000 == 0x3400_0000 {
            let bits = if inst & 0x8000_0000 == 0 {32} else {64};
            let value = state.reg(arena, (inst & 31) as usize, bits)?;
            let cond = Predicate::Zero {value, nonzero: inst & 0x0100_0000 != 0};
            let target = destination(pc, signed((inst >> 5) & 0x7ffff, 19) * 4, bytes.len())?;
            if target <= pc { return None; }
            let yes = walk(bytes, target, state.clone(), arena, seen.clone(), depth + 1, steps)?;
            let no = walk(bytes, next, state, arena, seen, depth + 1, steps)?;
            return arena.select(cond, yes, no);
        }
        if inst & 0x7e00_0000 == 0x3600_0000 {
            let bit = (((inst >> 31) & 1) << 5 | ((inst >> 19) & 31)) as u8;
            // TBZ tests one bit of a register; low bits are identical in Wn/Xn.
            // Track the full X register so following 64-bit uses stay consistent.
            let bits = 64;
            let value = state.reg(arena, (inst & 31) as usize, bits)?;
            let cond = Predicate::Bit {value, bit, nonzero: inst & 0x0100_0000 != 0};
            let target = destination(pc, signed((inst >> 5) & 0x3fff, 14) * 4, bytes.len())?;
            if target <= pc { return None; }
            let yes = walk(bytes, target, state.clone(), arena, seen.clone(), depth + 1, steps)?;
            let no = walk(bytes, next, state, arena, seen, depth + 1, steps)?;
            return arena.select(cond, yes, no);
        }
        if inst & 0xfc00_0000 == 0x1400_0000 {
            let target = destination(pc, signed(inst & 0x03ff_ffff, 26) * 4, bytes.len())?;
            if target <= pc { return None; }
            pc = target; continue;
        }
        // Only the canonical x29/x30 stack-frame pair is modeled.
        let pair_kind = inst & 0xffc0_0000;
        if matches!(pair_kind, 0xa980_0000|0xa8c0_0000|0xa900_0000|0xa940_0000) {
            let (rt, rn, rt2) = (inst & 31, (inst >> 5) & 31, (inst >> 10) & 31);
            if rt != 29 || rn != 31 || rt2 != 30 { return None; }
            let off = signed((inst >> 15) & 0x7f, 7) * 8;
            match pair_kind {
                0xa980_0000 if !state.saved_lr => {
                    state.sp = state.sp.checked_add(off)?;
                    state.saved_lr = true;
                }
                0xa900_0000 if !state.saved_lr => { state.saved_lr = true; }
                0xa8c0_0000 if state.saved_lr => {
                    state.sp = state.sp.checked_add(off)?;
                    state.saved_lr = false; state.fp = None;
                }
                0xa940_0000 if state.saved_lr => { state.saved_lr = false; state.fp = None; }
                _ => return None,
            }
            pc = next; continue;
        }
        // SP- or FP-relative spills and reloads, not arbitrary memory.
        let load_store = inst & 0xffc0_0000;
        if matches!(load_store, 0xb900_0000|0xb940_0000|0xf900_0000|0xf940_0000) {
            let bits = if inst >> 31 != 0 {64} else {32};
            let offset = (((inst >> 10) & 0xfff) * (bits as u32 / 8)) as i64;
            let addr = state.address(((inst >> 5) & 31) as usize, offset)?;
            let rd = (inst & 31) as usize;
            if load_store == 0xb940_0000 || load_store == 0xf940_0000 {
                let value = state.load(addr, bits)?;
                state.set(arena, rd, value)?;
            } else {
                let value = state.reg(arena, rd, bits)?;
                state.store(addr, value)?;
            }
            pc = next; continue;
        }
        let unscaled = inst & 0xffe0_0c00;
        if matches!(unscaled, 0xb800_0000|0xb840_0000|0xf800_0000|0xf840_0000) {
            let bits = if inst >> 31 != 0 {64} else {32};
            let addr = state.address(((inst >> 5) & 31) as usize,
                signed((inst >> 12) & 0x1ff, 9))?;
            let rd = (inst & 31) as usize;
            if unscaled == 0xb840_0000 || unscaled == 0xf840_0000 {
                let value = state.load(addr, bits)?;
                state.set(arena, rd, value)?;
            } else {
                let value = state.reg(arena, rd, bits)?;
                state.store(addr, value)?;
            }
            pc = next; continue;
        }
        // ADD / SUB immediate, including frame setup, CMP and ordinary arithmetic.
        if inst & 0x1f00_0000 == 0x1100_0000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let subtract = inst & 0x4000_0000 != 0;
            let set_flags = inst & 0x2000_0000 != 0;
            let rn = ((inst >> 5) & 31) as usize;
            let rd = (inst & 31) as usize;
            let shift = if inst & 0x0040_0000 != 0 {12} else {0};
            let immediate = (((inst >> 10) & 0xfff) as u64) << shift;
            if !set_flags && rn == 31 && rd == 31 && bits == 64 {
                let off = i64::try_from(immediate).ok()?;
                state.sp = state.sp.checked_add(if subtract {-off} else {off})?;
                if !(-65536..=65536).contains(&state.sp) { return None; }
            } else if !set_flags && rn == 31 && rd == 29 && bits == 64 && !subtract {
                state.fp = state.sp.checked_add(immediate as i64);
            } else if rn != 31 {
                let lhs = state.reg(arena, rn, bits)?;
                let rhs = arena.num(bits, immediate)?;
                if set_flags {
                    if !subtract { return None; } // ADDS carry is not modeled.
                    state.flags = Some(Flags::Cmp(lhs, rhs));
                }
                if rd != 31 {
                    let result = arena.bin(if subtract {Op::Sub} else {Op::Add}, lhs, rhs)?;
                    state.set(arena, rd, result)?;
                } else if !set_flags { return None; }
            } else { return None; }
            pc = next; continue;
        }
        // Shifted register ADD/SUB, including CMP.
        if inst & 0x1f20_0000 == 0x0b00_0000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let subtract = inst & 0x4000_0000 != 0;
            let sets_flags = inst & 0x2000_0000 != 0;
            let shift_kind = (inst >> 22) & 3;
            let amount = (inst >> 10) & 63;
            if shift_kind == 3 || amount >= bits as u32 { return None; }
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let lhs = state.reg(arena, rn, bits)?;
            let mut rhs = state.reg(arena, rm, bits)?;
            if amount != 0 {
                let shift_value = arena.num(bits, amount as u64)?;
                rhs = arena.bin(match shift_kind {0=>Op::Shl,1=>Op::Lsr,2=>Op::Asr,_=>return None},
                    rhs, shift_value)?;
            }
            if sets_flags {
                if !subtract { return None; }
                state.flags = Some(Flags::Cmp(lhs, rhs));
            }
            if rd != 31 {
                let result = arena.bin(if subtract {Op::Sub} else {Op::Add}, lhs, rhs)?;
                state.set(arena, rd, result)?;
            } else if !sets_flags { return None; }
            pc = next; continue;
        }
        // Logic with an immediate bitmask, e.g. AND x0,x0,#0xff.
        if inst & 0x1f80_0000 == 0x1200_0000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let opc = (inst >> 29) & 3;
            let mask = decode_mask((inst >> 22) & 1, (inst >> 16) & 63,
                (inst >> 10) & 63, bits)?;
            let lhs = state.reg(arena, ((inst >> 5) & 31) as usize, bits)?;
            let rhs = arena.num(bits, mask)?;
            let v = arena.bin(match opc {0|3=>Op::And,1=>Op::Or,2=>Op::Xor,_=>return None}, lhs, rhs)?;
            if opc == 3 { state.flags = Some(Flags::Zero(v)); }
            state.set(arena, (inst & 31) as usize, v)?;
            pc = next; continue;
        }
        // Logic with a shifted (possibly inverted) register operand.
        if inst & 0x1f00_0000 == 0x0a00_0000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let opc = (inst >> 29) & 3;
            let shift = (inst >> 22) & 3;
            let amount = (inst >> 10) & 63;
            if amount >= bits as u32 { return None; }
            let lhs = state.reg(arena, ((inst >> 5) & 31) as usize, bits)?;
            let mut rhs = state.reg(arena, ((inst >> 16) & 31) as usize, bits)?;
            if amount != 0 {
                let shift_value = arena.num(bits, amount as u64)?;
                rhs = arena.bin(match shift {0=>Op::Shl,1=>Op::Lsr,2=>Op::Asr,3=>Op::Ror,_=>return None},
                    rhs, shift_value)?;
            }
            if inst & 0x0020_0000 != 0 { rhs = arena.not(rhs)?; }
            let v = arena.bin(match opc {0|3=>Op::And,1=>Op::Or,2=>Op::Xor,_=>return None}, lhs, rhs)?;
            if opc == 3 { state.flags = Some(Flags::Zero(v)); }
            state.set(arena, (inst & 31) as usize, v)?;
            pc = next; continue;
        }
        // AArch64 3-register multiply-add/subtract, including MUL and MNEG.
        let multiply_family = inst & 0x1fe0_8000;
        if multiply_family == 0x1b00_0000 || multiply_family == 0x1b00_8000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let ra = ((inst >> 10) & 31) as usize;
            let left = state.reg(arena, rn, bits)?;
            let right = state.reg(arena, rm, bits)?;
            let accumulator = state.reg(arena, ra, bits)?;
            let product = arena.bin(Op::Mul, left, right)?;
            let result = if multiply_family == 0x1b00_8000 {
                arena.bin(Op::Sub, accumulator, product)?
            } else {
                arena.bin(Op::Add, product, accumulator)?
            };
            state.set(arena, (inst & 31) as usize, result)?;
            pc = next; continue;
        }
        let divide_family = inst & 0x7fe0_fc00;
        if divide_family == 0x1ac0_0800 || divide_family == 0x1ac0_0c00 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let lhs = state.reg(arena, ((inst >> 5) & 31) as usize, bits)?;
            let rhs = state.reg(arena, ((inst >> 16) & 31) as usize, bits)?;
            let out = arena.bin(if divide_family == 0x1ac0_0800 {Op::UDiv} else {Op::SDiv}, lhs, rhs)?;
            state.set(arena, (inst & 31) as usize, out)?;
            pc = next; continue;
        }
        // MOVZ / MOVN / MOVK constants.
        let wide = inst & 0x7f80_0000;
        if matches!(wide, 0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
            let bits = if inst >> 31 != 0 {64} else {32};
            let shift = ((inst >> 21) & 3) * 16;
            if shift >= bits as u32 { return None; }
            let piece = (((inst >> 5) & 0xffff) as u64) << shift;
            let rd = (inst & 31) as usize;
            let value = match wide {
                0x5280_0000 => piece,
                0x1280_0000 => !piece,
                0x7280_0000 => {
                    let old = state.reg(arena, rd, bits)?;
                    (arena.constant(old)? & !(0xffff_u64 << shift)) | piece
                },
                _ => return None,
            };
            let constant = arena.num(bits, value)?;
            state.set(arena, rd, constant)?;
            pc = next; continue;
        }
        // UBFM/SBFM common shift aliases.
        let bitfield = inst & 0x7f80_0000;
        if bitfield == 0x5300_0000 || bitfield == 0x1300_0000 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let n = (inst >> 22) & 1;
            if n != if bits == 64 {1} else {0} { return None; }
            let immr = (inst >> 16) & 63;
            let imms = (inst >> 10) & 63;
            let input = state.reg(arena, ((inst >> 5) & 31) as usize, bits)?;
            let (kind, amount) = if bitfield == 0x5300_0000 && imms + 1 == immr && immr != 0 {
                (Op::Shl, bits as u32 - immr)
            } else if imms == bits as u32 - 1 {
                (if bitfield == 0x5300_0000 {Op::Lsr} else {Op::Asr}, immr)
            } else { return None; };
            let shift_value = arena.num(bits, amount as u64)?;
            let output = arena.bin(kind, input, shift_value)?;
            state.set(arena, (inst & 31) as usize, output)?;
            pc = next; continue;
        }
        // Conditional select and conditional increment.
        let sel = inst & 0x1fe0_0c00;
        if sel == 0x1a80_0000 || sel == 0x1a80_0400 {
            let bits = if inst >> 31 != 0 {64} else {32};
            let cond = cond_from_flags(state.flags, ((inst >> 12) & 15) as u8)?;
            let yes = state.reg(arena, ((inst >> 5) & 31) as usize, bits)?;
            let mut no = state.reg(arena, ((inst >> 16) & 31) as usize, bits)?;
            if sel == 0x1a80_0400 {
                let one = arena.num(bits, 1)?;
                no = arena.bin(Op::Add, no, one)?;
            }
            let result = arena.select(cond, yes, no)?;
            state.set(arena, (inst & 31) as usize, result)?;
            pc = next; continue;
        }
        // Any instruction not fully modeled invalidates this recovery path.
        return None;
    }
    None
}

/// Returns the Rust expression, argument widths, and return width. No loops,
/// calls, floats, unmodeled instructions, or side-effecting external memory.
pub fn recover(bytes: &[u8]) -> Option<(String, Vec<u8>, &'static str)> {
    if bytes.len() < 4 || bytes.len() % 4 != 0 || bytes.len() > 4096 { return None; }
    let mut arena = Arena::new();
    let mut steps = 3072usize;
    let result = walk(bytes, 0, State::new(), &mut arena, HashSet::new(), 0, &mut steps)?;
    let count = arena.args.iter().rposition(|&w| w != 0).map(|p| p+1).unwrap_or(0);
    if count > 8 || arena.args.iter().any(|&w| w == 255) { return None; }
    // Reject gaps instead of inventing a missing argument type.
    if arena.args[..count].iter().any(|&w| w == 0) { return None; }
    let ret = if result.bits == 32 { "u32" } else { "u64" };
    let code = arena.emit(result)?;
    Some((code, arena.args[..count].to_vec(), ret))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(v: &[u32]) -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() }
    #[test]
    fn literal_and_simple_add() {
        let b = words(&[0x8b010000, 0xd65f03c0]); // add x0,x0,x1; ret
        let (expr, args, ty) = recover(&b).unwrap();
        assert_eq!(args, [64,64]);
        assert_eq!(ty, "u64");
        assert!(expr.contains("wrapping_add"));
    }
    #[test]
    fn tbz_branch_lifts_without_a_function_template() {
        let b = words(&[
            0x3618_0060, // tbz w0, #3, +12
            0x9100_1c00, // add x0,x0,#7
            0xd65f_03c0, // ret
            0xd280_0540, // mov x0,#42
            0xd65f_03c0, // ret
        ]);
        let (expr, args, ty) = recover(&b).expect("must model both paths");
        assert_eq!(args, [64]);
        assert_eq!(ty, "u64");
        assert!(expr.contains("wrapping_add"));
        assert!(expr.contains("42_u64"));
    }
    #[test]
    fn no_unknown_instruction_is_guessed() {
        assert!(recover(&words(&[0x9400_0000, 0xd65f03c0])).is_none()); // BL
        assert!(recover(&words(&[0x1400_0000, 0xd65f03c0])).is_none()); // self-loop
        assert!(recover(&words(&[0xf900_0000, 0xd65f03c0])).is_none()); // unknown pointer
    }
    #[test]
    fn bitmask_decoder_respects_width() {
        assert_eq!(decode_mask(0,0,7,32), Some(255));
        assert_eq!(decode_mask(0,0,7,64), Some(0x0000_00ff_0000_00ff));
        assert_eq!(decode_mask(1,0,7,64), Some(255));
    }
    #[test]
    fn cannot_infer_return_of_empty_function() {
        assert!(recover(&words(&[0xd65f03c0])).is_none());
    }
}



#[test]
fn compound_cast_compiles_and_matches_reference() {
    use std::{io::Write,process::{Command,Stdio}};
    let bytes=[0x531b6808u32,0x4b000108,0x4ac06d00,0xd65f03c0]
        .into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
    let (expr,args,ty)=recover(&bytes).expect("optimized rotate and xor");
    assert_eq!(args,[32]);
    let program=format!(r#"
fn recovered(a:u32)->{ty} {{ {expr} }}
fn main() {{
    let mut x=0u32;
    for _ in 0..65536 {{
        let expected=x.rotate_left(5)^x.wrapping_mul(31);
        assert_eq!(u64::from(recovered(x)),u64::from(expected));
        x=x.wrapping_add(0x9e3779b9);
    }}
}}"#);
    let path=std::env::current_exe().unwrap().with_file_name(format!("epoxite-cast-{}",std::process::id()));
    let mut compiler=Command::new("rustc").args(["--edition=2021","-o"]).arg(&path).arg("-")
        .stdin(Stdio::piped()).spawn().unwrap();
    compiler.stdin.take().unwrap().write_all(program.as_bytes()).unwrap();
    assert!(compiler.wait().unwrap().success());
    let result=Command::new(&path).status();
    std::fs::remove_file(path).unwrap();
    assert!(result.unwrap().success());
}
