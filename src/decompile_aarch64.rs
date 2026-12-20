//! Epoxite v0.3: conservative AArch64 AAPCS64 integer leaf recovery.
//!
//! No dependency on an external disassembler. The decoder deliberately
//! rejects unknown operations, unmodeled memory effects, calls, and cycles.
//! Supports a narrow, verified subset of 32/64-bit arithmetic and branches.
use std::collections::{BTreeMap, HashSet};

const MAX_INSTRUCTIONS: usize = 300;
const MAX_DEPTH: usize = 18;
const MAX_EXPR: usize = 16_384;

#[derive(Clone, Debug)]
struct Expr {
    code: String,
    arguments: usize,
    bits: u8,
    constant: Option<u64>,
}

impl Expr {
    fn new(code: String, arguments: usize, bits: u8, constant: Option<u64>) -> Option<Self> {
        if code.len() > MAX_EXPR { return None; }
        Some(Self { code, arguments, bits, constant })
    }

    fn arg(name: &str, position: usize, bits: u8) -> Self {
        Self { code: name.into(), arguments: position, bits, constant: None }
    }

    fn number(value: u64, bits: u8) -> Self {
        let value = if bits == 32 { value as u32 as i32 as i64 } else { value as i64 };
        Self { code: value.to_string(), arguments: 0, bits, constant: Some(value as u64) }
    }

    fn receiver(&self) -> String {
        if self.code.parse::<i64>().is_ok() {
            format!("{}i{}", self.code, self.bits)
        } else {
            self.code.clone()
        }
    }
    fn binary(&self, rhs: &Self, operation: &str) -> Option<Self> {
        if self.bits != rhs.bits { return None; }
        let text = match operation {
            "add" | "sub" | "mul" => format!("({}).wrapping_{}({})", self.receiver(), operation, rhs.code),
            "sdiv" => format!("if ({}) == 0 {{ 0 }} else {{ ({}).wrapping_div({}) }}", rhs.code, self.receiver(), rhs.code),
            "udiv" => {
                let (u, s) = if self.bits == 32 { ("u32", "i32") } else { ("u64", "i64") };
                format!("if ({}) == 0 {{ 0 }} else {{ (({} as {u}) / ({} as {u})) as {s} }}",
                    rhs.code, self.code, rhs.code)
            },
            "and" => format!("({}) & ({})", self.code, rhs.code),
            "or" => format!("({}) | ({})", self.code, rhs.code),
            "xor" => format!("({}) ^ ({})", self.code, rhs.code),
            _ => return None,
        };
        let value = match (self.constant, rhs.constant) {
            (Some(a), Some(b)) => Some(match operation {
                "add" => a.wrapping_add(b),
                "sub" => a.wrapping_sub(b),
                "mul" => a.wrapping_mul(b),
                "sdiv" => {
                    if b == 0 { 0 } else if self.bits == 32 {
                        (a as u32 as i32).wrapping_div(b as u32 as i32) as u32 as u64
                    } else { (a as i64).wrapping_div(b as i64) as u64 }
                },
                "udiv" => {
                    if b == 0 { 0 } else if self.bits == 32 {
                        ((a as u32) / (b as u32)) as u64
                    } else { a / b }
                },
                "and" => a & b,
                "or" => a | b,
                "xor" => a ^ b,
                _ => return None,
            } & if self.bits == 32 { 0xffff_ffff } else { u64::MAX }),
            _ => None,
        };
        Self::new(text, self.arguments.max(rhs.arguments), self.bits, value)
    }

    fn shift(&self, amount: u32, kind: &str) -> Option<Self> {
        if amount >= self.bits as u32 { return None; }
        let code = match (kind, self.bits) {
            ("lsl", _) => format!("({}).wrapping_shl({})", self.code, amount),
            ("lsr", 32) => format!("(({}) as u32 >> {}) as i32", self.code, amount),
            ("lsr", 64) => format!("(({}) as u64 >> {}) as i64", self.code, amount),
            ("asr", _) => format!("({}) >> {}", self.code, amount),
            _ => return None,
        };
        Self::new(code, self.arguments, self.bits, None)
    }
}

#[derive(Clone)]
struct State {
    w: [Option<Expr>; 31],
    x: [Option<Expr>; 31],
    stack: BTreeMap<(i64, u8), Expr>,
    sp: i64,
    fp: Option<i64>,
    saved_fp_lr: bool,
    flags: Option<(Expr, Expr)>,
    return_bits: Option<u8>,
}

impl State {
    fn new() -> Self {
        let mut result = Self {
            w: std::array::from_fn(|_| None), x: std::array::from_fn(|_| None),
            stack: BTreeMap::new(), sp: 0, fp: None, saved_fp_lr: false,
            flags: None, return_bits: None,
        };
        for (index, name) in ["a", "b", "c", "d", "e", "f", "g", "h"].iter().enumerate() {
            result.w[index] = Some(Expr::arg(name, index + 1, 32));
            result.x[index] = Some(Expr::arg(name, index + 1, 64));
        }
        result
    }

    fn reg(&self, index: usize, bits: u8) -> Option<Expr> {
        if index == 31 { return Some(Expr::number(0, bits)); }
        match bits {
            32 => self.w.get(index)?.clone(),
            64 => self.x.get(index)?.clone(),
            _ => None,
        }
    }

    fn put_reg(&mut self, index: usize, value: Expr) -> Option<()> {
        if index >= 31 { return None; }
        if value.bits == 32 {
            self.w[index] = Some(value);
            self.x[index] = None;
            if index == 0 { self.return_bits = Some(32); }
        } else if value.bits == 64 {
            self.x[index] = Some(value);
            self.w[index] = None;
            if index == 0 { self.return_bits = Some(64); }
        } else { return None; }
        Some(())
    }

    fn memory_address(&self, base: usize, relative: i64) -> Option<i64> {
        let initial = match base {
            31 => self.sp,
            29 => self.fp?,
            _ => return None,
        };
        let address = initial.checked_add(relative)?;
        if !(-65536..=65536).contains(&address) { return None; }
        Some(address)
    }

    fn store(&mut self, address: i64, bits: u8, expr: Expr) -> Option<()> {
        let size = (bits / 8) as i64;
        for &(other, width) in self.stack.keys() {
            let end = other.checked_add((width / 8) as i64)?;
            if (other, width) != (address, bits) && address < end && other < address + size {
                return None;
            }
        }
        self.stack.insert((address, bits), expr);
        Some(())
    }

    fn load(&self, address: i64, bits: u8) -> Option<Expr> {
        self.stack.get(&(address, bits)).cloned()
    }
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(offset..offset.checked_add(4)?)?.try_into().ok()?))
}

fn signed(value: u32, bits: u8) -> i64 {
    let shift = 64 - bits as u32;
    ((value as i64) << shift) >> shift
}

fn target(pc: usize, displacement: i64, length: usize) -> Option<usize> {
    let at = (pc as i64).checked_add(displacement)?;
    if at < 0 || at % 4 != 0 || at >= length as i64 { return None; }
    Some(at as usize)
}

fn flag_condition(flags: &(Expr, Expr), code: u8) -> Option<(String, usize)> {
    let (a, b) = flags;
    if a.bits != b.bits { return None; }
    let (left, right) = match code {
        2 | 3 | 8 | 9 => {
            let ty = if a.bits == 32 { "u32" } else { "u64" };
            (format!("({}) as {}", a.code, ty), format!("({}) as {}", b.code, ty))
        }
        _ => (a.code.clone(), b.code.clone()),
    };
    let operator = match code {
        0 => "==", 1 => "!=", 2 => ">=", 3 => "<", 8 => ">", 9 => "<=",
        10 => ">=", 11 => "<", 12 => ">", 13 => "<=", _ => return None,
    };
    Some((format!("({left}) {operator} ({right})"), a.arguments.max(b.arguments)))
}

fn choose(condition: &str, condition_args: usize, yes: Expr, no: Expr) -> Option<Expr> {
    if yes.bits != no.bits { return None; }
    Expr::new(
        format!("if {condition} {{ {} }} else {{ {} }}", yes.code, no.code),
        condition_args.max(yes.arguments).max(no.arguments), yes.bits, None,
    )
}

fn walk(bytes: &[u8], mut pc: usize, mut state: State,
        mut visited: HashSet<usize>, depth: usize, budget: &mut usize) -> Option<Expr> {
    if depth > MAX_DEPTH { return None; }
    for _ in 0..MAX_INSTRUCTIONS {
        if *budget == 0 { return None; }
        *budget -= 1;
        if pc >= bytes.len().min(4096) || !visited.insert(pc) { return None; }
        let inst = u32_at(bytes, pc)?;
        let next = pc.checked_add(4)?;
        // Epoxite v0.a: AArch64 3-register multiply-add/subtract, including
        // the MUL and MNEG aliases. Capture registers before writing Rd.
        let multiply_family = inst & 0x1fe0_8000;
        if multiply_family == 0x1b00_0000 || multiply_family == 0x1b00_8000 {
            let ra = ((inst >> 10) & 31) as usize;
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let multiplied = state.reg(rn, bits)?.binary(&state.reg(rm, bits)?, "mul")?;
            let addend = state.reg(ra, bits)?;
            let result = if multiply_family == 0x1b00_8000 {
                addend.binary(&multiplied, "sub")?
            } else if ra == 31 { multiplied }
            else { multiplied.binary(&addend, "add")? };
            state.put_reg(rd, result)?;
            pc = next; continue;
        }
        // Division returns zero on divisor zero; signed minimum / -1 wraps.
        let div_family = inst & 0x7fe0_fc00;
        if div_family == 0x1ac0_0800 || div_family == 0x1ac0_0c00 {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let operation = if div_family == 0x1ac0_0800 { "udiv" } else { "sdiv" };
            let result = state.reg(rn, bits)?.binary(&state.reg(rm, bits)?, operation)?;
            state.put_reg(rd, result)?;
            pc = next; continue;
        }
        if inst == 0xd65f03c0 {
            if state.sp != 0 || state.saved_fp_lr { return None; }
            return state.reg(0, state.return_bits?);
        }
        // Architecture-defined NOP, BTI and common pointer-authentication
        // prologue/epilogue markers have no integer-result side effects.
        if matches!(inst, 0xd503201f | 0xd503245f | 0xd503249f | 0xd503233f | 0xd50323bf) {
            pc = next; continue;
        }
        // Conditional branch. Each path must independently reach a supported return.
        if inst & 0xff00_0010 == 0x5400_0000 {
            let condition = flag_condition(state.flags.as_ref()?, (inst & 15) as u8)?;
            let jump = target(pc, signed((inst >> 5) & 0x7ffff, 19) * 4, bytes.len())?;
            if jump <= pc { return None; }
            let yes = walk(bytes, jump, state.clone(), visited.clone(), depth + 1, budget)?;
            let no = walk(bytes, next, state, visited, depth + 1, budget)?;
            return choose(&condition.0, condition.1, yes, no);
        }
        // CBZ / CBNZ on general integer registers.
        if inst & 0x7e00_0000 == 0x3400_0000 {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let value = state.reg((inst & 31) as usize, bits)?;
            let condition = format!("({}) {} 0", value.code, if inst & 0x0100_0000 != 0 { "!=" } else { "==" });
            let jump = target(pc, signed((inst >> 5) & 0x7ffff, 19) * 4, bytes.len())?;
            if jump <= pc { return None; }
            let yes = walk(bytes, jump, state.clone(), visited.clone(), depth + 1, budget)?;
            let no = walk(bytes, next, state, visited, depth + 1, budget)?;
            return choose(&condition, value.arguments, yes, no);
        }
        // Unconditional forward branch (BL and other call forms rejected).
        if inst & 0xfc00_0000 == 0x1400_0000 {
            let jump = target(pc, signed(inst & 0x03ff_ffff, 26) * 4, bytes.len())?;
            if jump <= pc { return None; }
            pc = jump; continue;
        }
        // Save/restore canonical x29/x30 frame pair only, on the stack.
        let pair_kind = inst & 0xffc0_0000;
        if matches!(pair_kind, 0xa980_0000 | 0xa8c0_0000 | 0xa900_0000 | 0xa940_0000) {
            let rt = (inst & 31) as usize;
            let rn = ((inst >> 5) & 31) as usize;
            let rt2 = ((inst >> 10) & 31) as usize;
            if rt != 29 || rt2 != 30 || rn != 31 { return None; }
            let offset = signed((inst >> 15) & 0x7f, 7) * 8;
            match pair_kind {
                0xa980_0000 if !state.saved_fp_lr => {
                    state.sp = state.sp.checked_add(offset)?;
                    state.saved_fp_lr = true;
                }
                0xa900_0000 if !state.saved_fp_lr => { state.saved_fp_lr = true; }
                0xa8c0_0000 if state.saved_fp_lr => {
                    state.sp = state.sp.checked_add(offset)?;
                    state.saved_fp_lr = false;
                    state.fp = None;
                }
                0xa940_0000 if state.saved_fp_lr => {
                    state.saved_fp_lr = false;
                    state.fp = None;
                }
                _ => return None,
            }
            pc = next; continue;
        }
        // AArch64 stack loads/stores: only SP- and FP-relative local slots.
        let load_store = inst & 0xffc0_0000;
        let (is_load, bits, offset, matched) = match load_store {
            0xb900_0000 => (false, 32, (((inst >> 10) & 0xfff) * 4) as i64, true),
            0xb940_0000 => (true, 32, (((inst >> 10) & 0xfff) * 4) as i64, true),
            0xf900_0000 => (false, 64, (((inst >> 10) & 0xfff) * 8) as i64, true),
            0xf940_0000 => (true, 64, (((inst >> 10) & 0xfff) * 8) as i64, true),
            _ => (false, 32, 0, false),
        };
        if matched {
            let base = ((inst >> 5) & 31) as usize;
            let reg = (inst & 31) as usize;
            let address = state.memory_address(base, offset)?;
            if is_load {
                let value = state.load(address, bits)?;
                state.put_reg(reg, value)?;
            } else {
                let value = state.reg(reg, bits)?;
                state.store(address, bits, value)?;
            }
            pc = next; continue;
        }
        // LDUR / STUR, unscaled signed 9-bit stack offsets.
        let unscaled = inst & 0xffe0_0c00;
        if matches!(unscaled, 0xb800_0000 | 0xb840_0000 | 0xf800_0000 | 0xf840_0000) {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let address = state.memory_address(((inst >> 5) & 31) as usize,
                signed((inst >> 12) & 0x1ff, 9))?;
            let reg = (inst & 31) as usize;
            if unscaled == 0xb840_0000 || unscaled == 0xf840_0000 {
                let value = state.load(address, bits)?;
                state.put_reg(reg, value)?;
            } else {
                let value = state.reg(reg, bits)?;
                state.store(address, bits, value)?;
            }
            pc = next; continue;
        }
        // ADD / SUB immediate, including frame setup and CMP immediate.
        if inst & 0x1f00_0000 == 0x1100_0000 {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let subtract = inst & 0x4000_0000 != 0;
            let set_flags = inst & 0x2000_0000 != 0;
            let rn = ((inst >> 5) & 31) as usize;
            let rd = (inst & 31) as usize;
            let shift = if inst & 0x0040_0000 != 0 { 12 } else { 0 };
            let immediate = (((inst >> 10) & 0xfff) as u64) << shift;
            if !set_flags && rn == 31 && rd == 31 && bits == 64 {
                let diff = immediate as i64;
                state.sp = state.sp.checked_add(if subtract { -diff } else { diff })?;
                if !(-65536..=65536).contains(&state.sp) { return None; }
            } else if !set_flags && rn == 31 && rd == 29 && bits == 64 && !subtract {
                state.fp = Some(state.sp.checked_add(immediate as i64)?);
            } else if rn != 31 {
                let left = state.reg(rn, bits)?;
                let right = Expr::number(immediate, bits);
                if set_flags {
                    if !subtract { return None; }
                    state.flags = Some((left.clone(), right.clone()));
                }
                if rd != 31 {
                    let value = left.binary(&right, if subtract { "sub" } else { "add" })?;
                    state.put_reg(rd, value)?;
                } else if !set_flags { return None; }
            } else { return None; }
            pc = next; continue;
        }
        // ADD / SUB shifted register, including SUBS/CMP, no shifted operands yet.
        if inst & 0x1f20_0000 == 0x0b00_0000 {
            if inst & 0x00c0_fc00 != 0 { return None; }
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let subtract = inst & 0x4000_0000 != 0;
            let set_flags = inst & 0x2000_0000 != 0;
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let lhs = state.reg(rn, bits)?;
            let rhs = state.reg(rm, bits)?;
            if set_flags {
                if !subtract { return None; }
                state.flags = Some((lhs.clone(), rhs.clone()));
            }
            if rd != 31 {
                state.put_reg(rd, lhs.binary(&rhs, if subtract { "sub" } else { "add" })?)?;
            } else if !set_flags { return None; }
            pc = next; continue;
        }
        // AND, ORR (including MOV alias), EOR, ANDS (TST alias).
        if inst & 0x1f00_0000 == 0x0a00_0000 {
            if inst & 0x00e0_fc00 != 0 { return None; }
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let op = (inst >> 29) & 3;
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let lhs = state.reg(rn, bits)?;
            let rhs = state.reg(rm, bits)?;
            let value = lhs.binary(&rhs, match op { 0 | 3 => "and", 1 => "or", 2 => "xor", _ => return None })?;
            if op == 3 {
                state.flags = Some((value.clone(), Expr::number(0, bits)));
            }
            if rd != 31 { state.put_reg(rd, value)?; }
            else if op != 3 { return None; }
            pc = next; continue;
        }
        // MADD with Ra = zero: the MUL alias.
        if inst & 0x1fe0_8000 == 0x1b00_0000 {
            let ra = ((inst >> 10) & 31) as usize;
            if ra != 31 { return None; }
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let lhs = state.reg(rn, bits)?;
            let rhs = state.reg(rm, bits)?;
            state.put_reg(rd, lhs.binary(&rhs, "mul")?)?;
            pc = next; continue;
        }
        // MOVZ / MOVN / MOVK: build integer immediates.
        let wide = inst & 0x7f80_0000;
        if matches!(wide, 0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let rd = (inst & 31) as usize;
            let shift = ((inst >> 21) & 3) * 16;
            if shift >= bits as u32 { return None; }
            let mask = if bits == 32 { 0xffff_ffffu64 } else { u64::MAX };
            let block = (((inst >> 5) & 0xffff) as u64) << shift;
            let value = match wide {
                0x5280_0000 => block,
                0x1280_0000 => (!block) & mask,
                0x7280_0000 => (state.reg(rd, bits)?.constant? & !(0xffffu64 << shift)) | block,
                _ => return None,
            };
            state.put_reg(rd, Expr::number(value & mask, bits))?;
            pc = next; continue;
        }
        // UBFM/SBFM aliases LSL, LSR and ASR with immediate shifts.
        let bitfield = inst & 0x7f80_0000;
        if bitfield == 0x5300_0000 || bitfield == 0x1300_0000 {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let n = (inst >> 22) & 1;
            if n != (if bits == 64 { 1 } else { 0 }) { return None; }
            let immr = (inst >> 16) & 63;
            let imms = (inst >> 10) & 63;
            let rn = ((inst >> 5) & 31) as usize;
            let rd = (inst & 31) as usize;
            let value = state.reg(rn, bits)?;
            let result = if bitfield == 0x5300_0000 && imms + 1 == immr && immr != 0 {
                value.shift(bits as u32 - immr, "lsl")?
            } else if imms == bits as u32 - 1 {
                value.shift(immr, if bitfield == 0x5300_0000 { "lsr" } else { "asr" })?
            } else { return None; };
            state.put_reg(rd, result)?;
            pc = next; continue;
        }
        // CSEL: common optimized if/else without a branch.
        if inst & 0x1fe0_0c00 == 0x1a80_0000 {
            let bits = if inst >> 31 != 0 { 64 } else { 32 };
            let rn = ((inst >> 5) & 31) as usize;
            let rm = ((inst >> 16) & 31) as usize;
            let rd = (inst & 31) as usize;
            let (cond, args) = flag_condition(state.flags.as_ref()?, ((inst >> 12) & 15) as u8)?;
            let yes = state.reg(rn, bits)?;
            let no = state.reg(rm, bits)?;
            state.put_reg(rd, choose(&cond, args, yes, no)?)?;
            pc = next; continue;
        }
        // All other AArch64 instructions are deliberately unsupported.
        return None;
    }
    None
}

/// Returns a Rust expression, number of integer parameters, and Rust integer type.
/// Only AAPCS64 integer leaves with fully modeled code paths are returned.
pub fn recover_aarch64(bytes: &[u8]) -> Option<(String, usize, &'static str)> {
    if bytes.len() < 4 || bytes.len() % 4 != 0 { return None; }
    let mut budget = 12_000usize;
    let result = walk(bytes, 0, State::new(), HashSet::new(), 0, &mut budget)?;
    if result.code.len() > MAX_EXPR || result.arguments > 8 { return None; }
    let ty = if result.bits == 32 { "i32" } else if result.bits == 64 { "i64" } else { return None; };
    Some((result.code, result.arguments, ty))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn madd_and_msub_preserve_three_arguments() {
        let madd = recover_aarch64(&instructions(&[0x1b01_0800, 0xd65f_03c0])).unwrap();
        let msub = recover_aarch64(&instructions(&[0x1b01_8800, 0xd65f_03c0])).unwrap();
        assert_eq!(madd.1, 3);
        assert_eq!(msub.1, 3);
        assert!(madd.0.contains("wrapping_mul") && madd.0.contains("wrapping_add"));
        assert!(msub.0.contains("wrapping_mul") && msub.0.contains("wrapping_sub"));
    }

    #[test]
    fn division_guards_zero_and_signed_overflow() {
        let ud = recover_aarch64(&instructions(&[0x1ac1_0800, 0xd65f_03c0])).unwrap();
        let sd = recover_aarch64(&instructions(&[0x1ac1_0c00, 0xd65f_03c0])).unwrap();
        assert!(ud.0.contains("== 0") && ud.0.contains("as u32"));
        assert!(sd.0.contains("== 0") && sd.0.contains("wrapping_div"));
    }


    fn instructions(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn optimized_add() {
        let out = recover_aarch64(&instructions(&[0x0b00_0020, 0xd65f_03c0])).unwrap();
        assert_eq!(out.1, 2);
        assert_eq!(out.2, "i32");
        assert!(out.0.contains("wrapping_add"));
    }

    #[test]
    fn optimized_mul() {
        let out = recover_aarch64(&instructions(&[0x1b00_7c20, 0xd65f_03c0])).unwrap();
        assert_eq!(out.1, 2);
        assert!(out.0.contains("wrapping_mul"));
    }

    #[test]
    fn optimized_max_with_csel() {
        let out = recover_aarch64(&instructions(&[0x6b01_001f, 0x1a81_c000, 0xd65f_03c0])).unwrap();
        assert_eq!(out.1, 2);
        assert!(out.0.contains("if "));
    }

    #[test]
    fn long_immediate() {
        let out = recover_aarch64(&instructions(&[0x9100_0400, 0xd65f_03c0])).unwrap();
        assert_eq!(out.2, "i64");
        assert_eq!(out.1, 1);
    }

    #[test]
    fn constant42() {
        assert_eq!(recover_aarch64(&instructions(&[0x5280_0540, 0xd65f_03c0])).unwrap(),
            ("42".into(), 0, "i32"));
    }

    #[test]
    fn o0_stack_add() {
        // Clang -O0 -target aarch64-linux-gnu; stack-local loads/stores.
        let words = [
            0xd100_43ff, 0xb900_0fe0, 0xb900_0be1, 0xb940_0fe8,
            0xb940_0be9, 0x0b09_0100, 0x9100_43ff, 0xd65f_03c0,
        ];
        let out = recover_aarch64(&instructions(&words)).unwrap();
        assert_eq!(out.1, 2);
        assert!(out.0.contains("wrapping_add"));
    }

    #[test]
    fn o0_max_conditional_branches() {
        // Clang -O0 output for `int max(int a,int b){return a>b?a:b;}`.
        let words = [
            0xd100_43ff, 0xb900_0fe0, 0xb900_0be1, 0xb940_0fe8,
            0xb940_0be9, 0x6b09_0108, 0x5400_00ad, 0x1400_0001,
            0xb940_0fe8, 0xb900_07e8, 0x1400_0004, 0xb940_0be8,
            0xb900_07e8, 0x1400_0001, 0xb940_07e0, 0x9100_43ff,
            0xd65f_03c0,
        ];
        let out = recover_aarch64(&instructions(&words)).unwrap();
        assert_eq!(out.1, 2);
        assert!(out.0.contains("if "));
    }

    #[test]
    fn optimized_if_with_csel() {
        // mov w8,#5; add w9,w0,#3; cmp w0,#0; csel w0,w8,w9,eq; ret
        let words = [0x5280_00a8, 0x1100_0c09, 0x7100_001f,
                     0x1a89_0100, 0xd65f_03c0];
        let out = recover_aarch64(&instructions(&words)).unwrap();
        assert_eq!(out.1, 1);
        assert!(out.0.contains("if "));
    }

    #[test]
    fn backwards_branch_is_not_misrepresented() {
        // b #-4: no loop recovery in this version.
        assert!(recover_aarch64(&instructions(&[0x17ff_ffff, 0xd65f_03c0])).is_none());
    }

    #[test]
    fn call_is_not_misrepresented() {
        assert!(recover_aarch64(&instructions(&[0x9400_0000, 0x5280_0000, 0xd65f_03c0])).is_none());
    }

    #[test]
    fn partial_function_is_rejected() {
        assert!(recover_aarch64(&instructions(&[0x0b00_0020])).is_none());
    }
}
