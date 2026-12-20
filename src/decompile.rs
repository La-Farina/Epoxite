//! Epoxite 0.2: bounded symbolic decompilation of x86-64 System V integer leaves.
//!
//! This deliberately supports only operations with modeled semantics. Calls,
//! unmodeled memory, 64-bit arithmetic and cycles are rejected, not fabricated.
use std::collections::{BTreeMap, HashSet};

const MAX_INSTRUCTIONS: usize = 240;
const MAX_DEPTH: usize = 12;
const MAX_EXPRESSION: usize = 8192;

#[derive(Clone, Debug)]
struct Expr {
    text: String,
    args: usize,
}
impl Expr {
    fn new(text: impl Into<String>, args: usize) -> Self { Self { text: text.into(), args } }
    fn num(n: i32) -> Self { Self::new(n.to_string(), 0) }
    fn unary(&self, method: &str) -> Option<Self> {
        let text = format!("({}).{}()", self.receiver(), method);
        if text.len() > MAX_EXPRESSION { None } else { Some(Self::new(text, self.args)) }
    }
    fn receiver(&self) -> String {
        if self.text.parse::<i64>().is_ok() {
            format!("{}i{}", self.text, 32)
        } else {
            self.text.clone()
        }
    }
    fn binary(&self, rhs: &Self, operator: &str) -> Option<Self> {
        let text = match operator {
            "add" | "sub" | "mul" => format!("({}).wrapping_{}({})", self.receiver(), operator, rhs.text),
            "&" | "|" | "^" => format!("(({}) {} ({}))", self.text, operator, rhs.text),
            _ => return None,
        };
        if text.len() > MAX_EXPRESSION { None } else { Some(Self::new(text, self.args.max(rhs.args))) }
    }
}

#[derive(Clone)]
enum Flags { Compare(Expr, Expr), Test(Expr, Expr) }
impl Flags {
    fn condition(&self, code: u8) -> Option<Expr> {
        let (lhs, rhs, cmp) = match self {
            Self::Compare(a, b) => (a, b, true),
            Self::Test(a, b) => (a, b, false),
        };
        let args = lhs.args.max(rhs.args);
        let l = &lhs.text;
        let r = &rhs.text;
        let text = if cmp {
            match code {
                2 => format!("({l} as u32) < ({r} as u32)"),
                3 => format!("({l} as u32) >= ({r} as u32)"),
                4 => format!("({l}) == ({r})"),
                5 => format!("({l}) != ({r})"),
                6 => format!("({l} as u32) <= ({r} as u32)"),
                7 => format!("({l} as u32) > ({r} as u32)"),
                12 => format!("({l}) < ({r})"),
                13 => format!("({l}) >= ({r})"),
                14 => format!("({l}) <= ({r})"),
                15 => format!("({l}) > ({r})"),
                _ => return None,
            }
        } else {
            let bits = format!("(({l}) & ({r}))");
            match code {
                4 => format!("{bits} == 0"),
                5 => format!("{bits} != 0"),
                8 => format!("{bits} < 0"),
                9 => format!("{bits} >= 0"),
                _ => return None,
            }
        };
        if text.len() > MAX_EXPRESSION { None } else { Some(Expr::new(text, args)) }
    }
}

#[derive(Clone)]
struct State {
    regs: [Option<Expr>; 16],
    locals: BTreeMap<i32, Expr>,
    flags: Option<Flags>,
    cdecl: bool,
    pushed_rbp: bool,
    frame: bool,
}
impl State {
    fn new() -> Self {
        let mut regs: [Option<Expr>; 16] = std::array::from_fn(|_| None);
        for (reg, name, args) in [(7, "a", 1), (6, "b", 2), (2, "c", 3),
                                  (1, "d", 4), (8, "e", 5), (9, "f", 6)] {
            regs[reg] = Some(Expr::new(name, args));
        }
        Self { regs, cdecl:false, locals: BTreeMap::new(), flags: None, pushed_rbp: false, frame: false }
    }
    fn get(&self, op: &Operand) -> Option<Expr> {
        match *op {
            Operand::Arg(i) => Some(Expr::new(*["a","b","c","d","e","f"].get(i)?,i+1)),
            Operand::Reg(i) => self.regs.get(i)?.clone(),
            Operand::Local(offset) => self.locals.get(&offset).cloned(),
        }
    }
    fn set(&mut self, op: &Operand, value: Expr) -> Option<()> {
        match *op {
            Operand::Arg(_) => return None,
            Operand::Reg(i) => *self.regs.get_mut(i)? = Some(value),
            Operand::Local(offset) => {
                // Reject overlapping 32-bit slots rather than silently
                // treating byte-overlapping stores as independent variables.
                if self.locals.keys().any(|other| *other != offset && (*other as i64 - offset as i64).abs() < 4) {
                    return None;
                }
                self.locals.insert(offset, value);
            }
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
enum Operand { Arg(usize), Reg(usize), Local(i32) }

fn i32_at(bytes: &[u8], pos: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(pos..pos.checked_add(4)?)?.try_into().ok()?))
}
fn rel_target(after: usize, distance: i32, size: usize) -> Option<usize> {
    let target = (after as i64).checked_add(distance as i64)?;
    if target < 0 || target >= size as i64 { return None; }
    Some(target as usize)
}

// Decode a limited ModRM register or verified RBP-relative stack local.
// `pos` points at the ModRM byte, `rex` is the optional REX prefix byte.
fn modrm(bytes: &[u8], pos: usize, rex: u8, state: &State) -> Option<(usize, Operand, usize)> {
    let byte = *bytes.get(pos)?;
    let mode = byte >> 6;
    let reg = (((byte >> 3) & 7) as usize) + if rex & 4 != 0 { 8 } else { 0 };
    let rm_low = byte & 7;
    let rm = (rm_low as usize) + if rex & 1 != 0 { 8 } else { 0 };
    if mode == 3 { return Some((reg, Operand::Reg(rm), pos + 1)); }
    // Never invent values for pointers or globals. Only stack slots after
    // a verified `push rbp; mov rbp, rsp` frame setup are supported.
    if state.cdecl {
        // Only unmodified ESP and aligned, positive argument offsets. No
        // writes to arguments or implicit guesses about a frame pointer.
        if rm_low!=4 || *bytes.get(pos+1)?!=0x24{return None}
        let (offset,end)=match mode{
            1=>(*bytes.get(pos+2)? as i8 as i32,pos+3),
            2=>(i32_at(bytes,pos+2)?,pos+6),
            _=>return None,
        };
        if !(4..=24).contains(&offset)||offset%4!=0{return None}
        return Some((reg,Operand::Arg(offset as usize/4-1),end))
    }
    if !state.frame || rm_low != 5 || rex & 1 != 0 { return None; }
    let (offset, end) = match mode {
        1 => (*bytes.get(pos + 1)? as i8 as i32, pos + 2),
        2 => (i32_at(bytes, pos + 1)?, pos + 5),
        _ => return None,
    };
    if !(-4096..=-1).contains(&offset) { return None; }
    Some((reg, Operand::Local(offset), end))
}

// x86 LEA is arithmetic, not a dereference. Reject RIP-relative addresses
// and addresses involving stack pointers because pointer semantics differ.
fn lea(bytes: &[u8], pos: usize, rex: u8, state: &State) -> Option<(usize, Expr, usize)> {
    let m = *bytes.get(pos)?;
    let mode = m >> 6;
    if mode == 3 { return None; }
    let dst = (((m >> 3) & 7) as usize) + if rex & 4 != 0 { 8 } else { 0 };
    let rm = m & 7;
    let mut at = pos + 1;
    let (base, index, scale) = if rm == 4 {
        let sib = *bytes.get(at)?;
        at += 1;
        let scale = 1u32 << (sib >> 6);
        let index_lo = (sib >> 3) & 7;
        let index = if index_lo == 4 && rex & 2 == 0 { None }
                    else { Some(index_lo as usize + if rex & 2 != 0 { 8 } else { 0 }) };
        let base_lo = sib & 7;
        if mode == 0 && base_lo == 5 && rex & 1 == 0 { return None; }
        (base_lo as usize + if rex & 1 != 0 { 8 } else { 0 }, index, scale)
    } else {
        if mode == 0 && rm == 5 && rex & 1 == 0 { return None; }
        (rm as usize + if rex & 1 != 0 { 8 } else { 0 }, None, 1)
    };
    if base == 4 || base == 5 || base == 12 || base == 13 { return None; }
    let mut value = state.get(&Operand::Reg(base))?;
    if let Some(idx) = index {
        if idx == 4 || idx == 5 || idx == 12 || idx == 13 { return None; }
        let mut other = state.get(&Operand::Reg(idx))?;
        if scale != 1 { other = other.binary(&Expr::num(scale as i32), "mul")?; }
        value = value.binary(&other, "add")?;
    }
    let delta = match mode {
        0 => 0,
        1 => { let n = *bytes.get(at)? as i8 as i32; at += 1; n },
        2 => { let n = i32_at(bytes, at)?; at += 4; n },
        _ => return None,
    };
    if delta != 0 { value = value.binary(&Expr::num(delta), "add")?; }
    Some((dst, value, at))
}

fn execute(bytes: &[u8], mut pc: usize, mut state: State,
           mut seen: HashSet<usize>, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH { return None; }
    for _ in 0..MAX_INSTRUCTIONS {
        if pc >= bytes.len().min(4096) || !seen.insert(pc) { return None; }
        let rest = &bytes[pc..];
        if state.cdecl{
            if state.regs[4].is_some()||matches!(rest[0],0x40..=0x4f|0x55|0x5d|0xc9){return None}
            if rest.starts_with(&[0xf3,0x0f,0x1e,0xfb]){pc+=4;continue}
        }
        if rest.starts_with(&[0xf3, 0x0f, 0x1e, 0xfa]) { pc += 4; continue; }
        if rest.starts_with(&[0x66, 0x90]) { pc += 2; continue; }
        if rest.starts_with(&[0x0f, 0x1f]) { return None; } // multi-byte NOP encoding not yet decoded
        if rest.starts_with(&[0x48, 0x89, 0xe5]) && state.pushed_rbp && !state.frame {
            state.frame = true; pc += 3; continue;
        }
        if rest[0] == 0x90 { pc += 1; continue; }
        if rest[0] == 0x55 && !state.pushed_rbp && !state.frame {
            state.pushed_rbp = true; pc += 1; continue;
        }
        if rest[0] == 0x5d && state.frame {
            state.frame = false; state.pushed_rbp = false; pc += 1; continue;
        }
        if rest[0] == 0xc9 && state.frame {
            state.frame = false; state.pushed_rbp = false; pc += 1; continue;
        }
        if rest[0] == 0xc3 {
            return if !state.frame && !state.pushed_rbp { state.regs[0].clone() } else { None };
        }
        // Forward branches are transformed into Rust if-expressions, with
        // both possible return paths evaluated independently. Back edges,
        // unmodeled side effects and missing return paths are refused.
        if (0x70..=0x7f).contains(&rest[0]) {
            let cond = state.flags.as_ref()?.condition(rest[0] & 15)?;
            let after = pc + 2;
            let target = rel_target(after, *rest.get(1)? as i8 as i32, bytes.len())?;
            if target <= pc { return None; }
            let yes = execute(bytes, target, state.clone(), seen.clone(), depth + 1)?;
            let no = execute(bytes, after, state, seen, depth + 1)?;
            let text = format!("if {} {{ {} }} else {{ {} }}", cond.text, yes.text, no.text);
            if text.len() > MAX_EXPRESSION { return None; }
            return Some(Expr::new(text, cond.args.max(yes.args).max(no.args)));
        }
        if rest.starts_with(&[0x0f]) && rest.len() >= 6 && (0x80..=0x8f).contains(&rest[1]) {
            let cond = state.flags.as_ref()?.condition(rest[1] & 15)?;
            let after = pc + 6;
            let target = rel_target(after, i32_at(rest, 2)?, bytes.len())?;
            if target <= pc { return None; }
            let yes = execute(bytes, target, state.clone(), seen.clone(), depth + 1)?;
            let no = execute(bytes, after, state, seen, depth + 1)?;
            let text = format!("if {} {{ {} }} else {{ {} }}", cond.text, yes.text, no.text);
            if text.len() > MAX_EXPRESSION { return None; }
            return Some(Expr::new(text, cond.args.max(yes.args).max(no.args)));
        }
        if rest[0] == 0xeb {
            let after = pc + 2;
            let target = rel_target(after, *rest.get(1)? as i8 as i32, bytes.len())?;
            if target <= pc { return None; }
            pc = target; continue;
        }
        if rest[0] == 0xe9 {
            let after = pc + 5;
            let target = rel_target(after, i32_at(rest, 1)?, bytes.len())?;
            if target <= pc { return None; }
            pc = target; continue;
        }
        // Preserve only stack allocation/deallocation with a verified frame.
        if rest.starts_with(&[0x48, 0x83, 0xec]) || rest.starts_with(&[0x48, 0x83, 0xc4]) {
            if !state.frame { return None; }
            let _count = *rest.get(3)?;
            pc += 4; continue;
        }
        if rest.starts_with(&[0x48, 0x81, 0xec]) || rest.starts_with(&[0x48, 0x81, 0xc4]) {
            if !state.frame { return None; }
            let _count = i32_at(rest, 3)?;
            pc += 7; continue;
        }

        let mut pos = pc;
        let mut rex = 0u8;
        if (0x40..=0x4f).contains(&bytes[pos]) {
            rex = bytes[pos];
            if rex & 8 != 0 { return None; } // no 64-bit value modeling in 0.2
            pos += 1;
        }
        let op = *bytes.get(pos)?;
        pos += 1;
        // Immediate loads, all register encodings (including R8D-R15D).
        if (0xb8..=0xbf).contains(&op) {
            let reg = (op - 0xb8) as usize + if rex & 1 != 0 { 8 } else { 0 };
            let imm = i32_at(bytes, pos)?;
            state.regs[reg] = Some(Expr::num(imm));
            pc = pos + 4; continue;
        }
        // MOV, ADD, SUB, AND, OR, XOR, CMP, TEST and IMUL in register/local form.
        if matches!(op, 0x89 | 0x8b | 0x01 | 0x03 | 0x29 | 0x2b |
                           0x21 | 0x23 | 0x09 | 0x0b | 0x31 | 0x33 |
                           0x39 | 0x3b | 0x85) {
            let (reg, rm, end) = modrm(bytes, pos, rex, &state)?;
            let left = Operand::Reg(reg);
            let (dst, src) = match op {
                0x8b | 0x03 | 0x2b | 0x23 | 0x0b | 0x33 | 0x3b => (left, rm),
                _ => (rm, left),
            };
            match op {
                0x89 | 0x8b => state.set(&dst, state.get(&src)?)?,
                0x39 | 0x3b => state.flags = Some(Flags::Compare(state.get(&dst)?, state.get(&src)?)),
                0x85 => state.flags = Some(Flags::Test(state.get(&dst)?, state.get(&src)?)),
                _ => {
                    let operator = match op {
                        0x01 | 0x03 => "add", 0x29 | 0x2b => "sub",
                        0x21 | 0x23 => "&", 0x09 | 0x0b => "|",
                        0x31 | 0x33 => "^", _ => return None,
                    };
                    let value = if matches!(op, 0x31 | 0x33) && matches!((dst, src), (Operand::Reg(a), Operand::Reg(b)) if a == b) {
                        Expr::num(0)
                    } else { state.get(&dst)?.binary(&state.get(&src)?, operator)? };
                    state.set(&dst, value)?;
                    state.flags = None;
                }
            }
            pc = end; continue;
        }
        if op == 0x8d {
            let (reg, value, end) = lea(bytes, pos, rex, &state)?;
            state.regs[reg] = Some(value);
            pc = end; continue;
        }
        if op == 0x0f {
            let opcode = *bytes.get(pos)?; pos += 1;
            if (0xc8..=0xcf).contains(&opcode){
                let reg=usize::from(opcode&7)+if rex&1!=0{8}else{0};
                state.regs[reg]=Some(state.regs[reg].as_ref()?.unary("swap_bytes")?);
                pc=pos;continue;
            }
            if opcode == 0xaf {
                let (reg, rm, end) = modrm(bytes, pos, rex, &state)?;
                let value = state.regs[reg].as_ref()?.binary(&state.get(&rm)?, "mul")?;
                state.regs[reg] = Some(value);
                state.flags = None;
                pc = end; continue;
            }
            if (0x40..=0x4f).contains(&opcode) {
                let (reg, rm, end) = modrm(bytes, pos, rex, &state)?;
                let cond = state.flags.as_ref()?.condition(opcode & 15)?;
                let yes = state.get(&rm)?;
                let no = state.regs[reg].clone()?;
                let text = format!("if {} {{ {} }} else {{ {} }}", cond.text, yes.text, no.text);
                if text.len() > MAX_EXPRESSION { return None; }
                state.regs[reg] = Some(Expr::new(text, cond.args.max(yes.args).max(no.args)));
                pc = end; continue;
            }
            if (0x90..=0x9f).contains(&opcode) {
                let (regfield, rm, end) = modrm(bytes, pos, rex, &state)?;
                if regfield != 0 { return None; }
                let Operand::Reg(reg) = rm else { return None; };
                if rex==0&&reg>=4{return None}
                let prior = state.regs.get(reg)?.as_ref()?;
                if prior.text != "0" { return None; } // must know upper 24 bits are zero
                let cond = state.flags.as_ref()?.condition(opcode & 15)?;
                state.regs[reg] = Some(Expr::new(
                    format!("if {} {{ 1 }} else {{ 0 }}", cond.text), cond.args));
                pc = end; continue;
            }
            return None;
        }
        if op == 0x83 || op == 0x81 {
            let (group, rm, end) = modrm(bytes, pos, rex, &state)?;
            let imm = if op == 0x83 { *bytes.get(end)? as i8 as i32 } else { i32_at(bytes, end)? };
            let after = end + if op == 0x83 { 1 } else { 4 };
            if group == 7 { state.flags = Some(Flags::Compare(state.get(&rm)?, Expr::num(imm))); }
            else {
                let operator = match group { 0 => "add", 1 => "|", 4 => "&", 5 => "sub", 6 => "^", _ => return None };
                let updated = state.get(&rm)?.binary(&Expr::num(imm), operator)?;
                state.set(&rm, updated)?;
                state.flags = None;
            }
            pc = after; continue;
        }
        if op == 0xc7 {
            let (group, rm, end) = modrm(bytes, pos, rex, &state)?;
            if group != 0 { return None; }
            let imm = i32_at(bytes, end)?;
            state.set(&rm, Expr::num(imm))?;
            pc = end + 4; continue;
        }
        if op == 0x6b || op == 0x69 {
            let (reg, rm, end) = modrm(bytes, pos, rex, &state)?;
            let imm = if op == 0x6b { *bytes.get(end)? as i8 as i32 } else { i32_at(bytes, end)? };
            let after = end + if op == 0x6b { 1 } else { 4 };
            state.regs[reg] = Some(state.get(&rm)?.binary(&Expr::num(imm), "mul")?);
            state.flags = None;
            pc = after; continue;
        }
        if op == 0xc1 || op == 0xd1 {
            let (group, rm, end) = modrm(bytes, pos, rex, &state)?;
            let shift = if op == 0xc1 { *bytes.get(end)? } else { 1 };
            if shift > 31 { return None; }
            let updated = state.get(&rm)?;
            let text = match group {
                0 => format!("({}).rotate_left({})",updated.text,shift),
                1 => format!("({}).rotate_right({})",updated.text,shift),
                4 => format!("({}).wrapping_shl({})", updated.text, shift),
                5 => format!("((({}) as u32) >> {}) as i32", updated.text, shift),
                7 => format!("({}) >> {}", updated.text, shift),
                _ => return None,
            };
            if text.len() > MAX_EXPRESSION { return None; }
            state.set(&rm, Expr::new(text, updated.args))?;
            state.flags = None;
            pc = end + if op == 0xc1 { 1 } else { 0 }; continue;
        }
        if op == 0xf7 {
            let (group, rm, end) = modrm(bytes, pos, rex, &state)?;
            let input = state.get(&rm)?;
            let updated = match group {
                2 => Expr::new(format!("!({})", input.text), input.args),
                3 => input.unary("wrapping_neg")?,
                _ => return None,
            };
            if updated.text.len() > MAX_EXPRESSION { return None; }
            state.set(&rm, updated)?;
            state.flags = None;
            pc = end; continue;
        }
        if op == 0xff {
            let (group, rm, end) = modrm(bytes, pos, rex, &state)?;
            let input = state.get(&rm)?;
            let updated = match group {
                0 => input.binary(&Expr::num(1), "add")?,
                1 => input.binary(&Expr::num(1), "sub")?,
                _ => return None,
            };
            state.set(&rm, updated)?;
            state.flags = None;
            pc = end; continue;
        }
        return None;
    }
    None
}

/// Returns a Rust expression and argument count for a provably modeled subset.
/// Requires x86-64 System V 32-bit register arguments; no calls, unknown memory,
/// loops or external side effects. An unsupported function returns `None`.
pub fn recover_x86_64(bytes: &[u8]) -> Option<(String, usize)> {
    if bytes.is_empty() || bytes.len() > 4096 { return None; }
    let result = execute(bytes, 0, State::new(), HashSet::new(), 0)?;
    if result.args > 6 { return None; }
    Some((result.text, result.args))
}

pub fn recover_i386(bytes:&[u8])->Option<(String,usize)>{
    if bytes.is_empty() || bytes.len()>4096{return None}
    let mut state=State::new();
    state.regs.fill(None);
    state.cdecl=true;
    let v=execute(bytes,0,state,HashSet::new(),0)?;
    Some((v.text,v.args))
}

#[cfg(test)]
mod tests {
    use super::recover_x86_64;
    #[test]
    fn add_two_args() {
        let got = recover_x86_64(&[0x89, 0xf8, 0x01, 0xf0, 0xc3]).unwrap();
        assert_eq!(got.1, 2);
        assert!(got.0.contains("wrapping_add"));
    }
    #[test]
    fn stack_local_debug_build() {
        // gcc -O0: stack spills in a standard rbp frame
        let bytes = [0x55,0x48,0x89,0xe5, 0x89,0x7d,0xfc, 0x89,0x75,0xf8,
                     0x8b,0x55,0xfc, 0x8b,0x45,0xf8, 0x01,0xd0, 0x5d,0xc3];
        let got = recover_x86_64(&bytes).unwrap();
        assert_eq!(got.1, 2);
        assert!(got.0.contains("wrapping_add"));
    }
    #[test]
    fn conditional_branch() {
        let bytes = [0x39,0xf7, 0x7e,0x03, 0x89,0xf8,0xc3, 0x89,0xf0,0xc3];
        let got = recover_x86_64(&bytes).unwrap();
        assert_eq!(got.1, 2);
        assert!(got.0.contains("if "));
        assert!(got.0.contains("else"));
    }
    #[test]
    fn cmovge() {
        let bytes = [0x39,0xf7, 0x89,0xf0, 0x0f,0x4d,0xc7,0xc3];
        let got = recover_x86_64(&bytes).unwrap();
        assert!(got.0.contains("a"));
        assert!(got.0.contains("b"));
        assert!(got.0.contains("if "));
    }
    #[test]
    fn setz() {
        let bytes = [0x31,0xc0, 0x85,0xff, 0x0f,0x94,0xc0, 0xc3];
        let got = recover_x86_64(&bytes).unwrap();
        assert_eq!(got.1, 1);
        assert!(got.0.contains("== 0"));
    }
    #[test]
    fn lea_scaled() {
        let got = recover_x86_64(&[0x8d,0x44,0x7f,0x03, 0xc3]).unwrap();
        assert!(got.0.contains("wrapping_add"));
    }
    #[test]
    fn no_invented_calls_or_loops() {
        assert!(recover_x86_64(&[0xe8,0,0,0,0,0xc3]).is_none());
        assert!(recover_x86_64(&[0x83,0xef,1, 0x75,0xfb,0xc3]).is_none());
    }
    #[test]
    fn truncated_refused() {
        assert!(recover_x86_64(&[0x89,0xf8,0x01,0xf0]).is_none());
    }
}
