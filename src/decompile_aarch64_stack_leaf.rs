//! Epoxite v0.l: bounded, instruction-driven local-stack leaf recovery.
//!
//! No function-name or whole-function machine-code template is used.
//! Every instruction, the frame balance and every load/store must be modeled.
//! This path deliberately refuses branches, calls, external pointers, unknown
//! stack bytes, aliasing writes, vector semantics and unsupported opcodes.
use std::collections::BTreeMap;

const MAX_LEAF_WORDS: usize = 160;
const MAX_LEAF_SOURCE: usize = 16_384;

#[derive(Clone, Debug)]
struct Scalar { text: String, used: u8 }
impl Scalar {
    fn literal(n: u64) -> Self { Self { text: format!("{n}_u64"), used: 0 } }
    fn expr(text: String, used: u8) -> Option<Self> {
        (text.len() <= MAX_LEAF_SOURCE).then_some(Self { text, used })
    }
}
#[derive(Clone, Debug)]
enum Value { Unknown, Scalar(Scalar), Stack(i64) }
#[derive(Clone, Debug)]
struct StackSlot { start: i64, size: usize, value: Scalar }

struct Leaf {
    registers: [Value; 31],
    sp: i64,
    slots: BTreeMap<i64, StackSlot>,
    declarations: Vec<String>,
    serial: usize,
    mentioned: u8,
}
impl Leaf {
    fn new() -> Self {
        let mut registers = std::array::from_fn(|_| Value::Unknown);
        for (i, label) in ["a", "b", "c", "d", "e", "f", "g", "h"].iter().enumerate() {
            registers[i] = Value::Scalar(Scalar { text: (*label).into(), used: 1 << i });
        }
        Self { registers, sp: 0, slots: BTreeMap::new(), declarations: Vec::new(), serial: 0, mentioned: 0 }
    }
    fn reg(&self, n: usize, sp_allowed: bool) -> Value {
        if n == 31 {
            if sp_allowed { Value::Stack(self.sp) }
            else { Value::Scalar(Scalar::literal(0)) }
        } else { self.registers[n].clone() }
    }
    fn scalar(&self, n: usize, bits: u8) -> Option<Scalar> {
        let Value::Scalar(mut s) = self.reg(n, false) else { return None };
        if bits == 32 { s.text = format!("({} as u32 as u64)", s.text); }
        Some(s)
    }
    fn write(&mut self, n: usize, v: Value, bits: u8) -> Option<()> {
        if n == 31 { return None; }
        self.registers[n] = if bits == 32 {
            match v {
                Value::Scalar(s) => Value::Scalar(Scalar::expr(
                    format!("({} as u32 as u64)", s.text), s.used)?),
                _ => return None,
            }
        } else { v };
        Some(())
    }
    fn addr(&self, n: usize, off: i64, size: usize) -> Option<i64> {
        let Value::Stack(base) = self.reg(n, true) else { return None };
        let at = base.checked_add(off)?;
        // AAPCS64 has no red zone; only allocated local frame bytes are safe.
        if self.sp >= 0 || at < self.sp || at.checked_add(size as i64)? > 0 { return None; }
        Some(at)
    }
    fn store(&mut self, at: i64, size: usize, mut s: Scalar) -> Option<()> {
        if !matches!(size, 1 | 2 | 4 | 8) { return None; }
        // A full-width or narrower overwrite invalidates overlapping previous
        // versions. A later load from partially overwritten storage is refused.
        self.slots.retain(|start, old| {
            let end = *start + old.size as i64;
            end <= at || *start >= at + size as i64
        });
        if size < 8 {
            let mask = (1_u64 << (size * 8)) - 1;
            s.text = format!("({} & {mask}_u64)", s.text);
        }
        let suffix = if at < 0 { format!("m{}", at.unsigned_abs()) }
                     else { format!("p{at}") };
        let name = format!("stack_{suffix}_v{}", self.serial);
        self.serial += 1;
        self.mentioned |= s.used;
        self.declarations.push(format!("    let {name}: u64 = {};", s.text));
        if self.declarations.len() > MAX_LEAF_WORDS { return None; }
        self.slots.insert(at, StackSlot { start: at, size,
            value: Scalar { text: name, used: s.used } });
        Some(())
    }
    fn load(&self, at: i64, size: usize) -> Option<Scalar> {
        if !matches!(size, 1 | 2 | 4 | 8) { return None; }
        let (_, slot) = self.slots.range(..=at).next_back()?;
        if slot.start.checked_add(slot.size as i64)? < at.checked_add(size as i64)? { return None; }
        let shift = ((at - slot.start) * 8) as u32;
        let mask = if size == 8 { u64::MAX } else { (1_u64 << (size * 8)) - 1 };
        let text = if shift == 0 && size == slot.size { slot.value.text.clone() }
                   else { format!("(({} >> {shift}) & {mask}_u64)", slot.value.text) };
        Scalar::expr(text, slot.value.used)
    }
    fn change_stack(&mut self, n: u64, sub: bool) -> Option<()> {
        let delta = i64::try_from(n).ok()?;
        let next = if sub { self.sp.checked_sub(delta)? } else { self.sp.checked_add(delta)? };
        if !(-4096..=0).contains(&next) || next % 16 != 0 { return None; }
        // A popped stack frame cannot be accessed again via its old local slots.
        self.slots.retain(|start, _| *start >= next);
        self.sp = next;
        Some(())
    }
}

/// Recover a straight-line, fully modeled AArch64 integer leaf with local
/// stack spills. Never emits dereferences or unsafe Rust.
pub fn recover_stack_leaf(code: &[u8], name: &str) -> Option<String> {
    if code.len() < 8 || code.len() % 4 != 0 || code.len() / 4 > MAX_LEAF_WORDS { return None; }
    if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') { return None; }
    let mut machine = Leaf::new();
    let mut returned = None;
    for word_bytes in code.chunks_exact(4) {
        let word = u32::from_le_bytes(word_bytes.try_into().ok()?);
        let rd = (word & 31) as usize;
        let rn = ((word >> 5) & 31) as usize;
        let rm = ((word >> 16) & 31) as usize;
        let bits = if word & (1 << 31) != 0 { 64_u8 } else { 32_u8 };
        if returned.is_some() {
            if word != 0xd503_201f { return None; }
            continue;
        }
        if word == 0xd503_201f || matches!(word, 0xd503_241f | 0xd503_245f) { continue; }
        if word == 0xd65f_03c0 {
            if machine.sp != 0 { return None; }
            let Value::Scalar(result) = machine.reg(0, false) else { return None; };
            returned = Some(result);
            continue;
        }
        // Add/subtract immediate, including frame-pointer addresses and SP.
        if word & 0x1f00_0000 == 0x1100_0000 && (word & 0x2000_0000) == 0 {
            let shift = (word >> 22) & 3;
            if shift > 1 { return None; }
            let imm = (((word >> 10) & 0xfff) as u64) << (shift * 12);
            let sub = word & 0x4000_0000 != 0;
            if rd == 31 && rn == 31 && bits == 64 {
                machine.change_stack(imm, sub)?;
                continue;
            }
            let src = machine.reg(rn, bits == 64);
            let value = match src {
                Value::Stack(offset) if bits == 64 => {
                    let delta = i64::try_from(imm).ok()?;
                    Value::Stack(if sub { offset.checked_sub(delta)? } else { offset.checked_add(delta)? })
                }
                Value::Scalar(s) => {
                    let meth = if sub { "wrapping_sub" } else { "wrapping_add" };
                    Value::Scalar(Scalar::expr(format!("({}).{meth}({imm}_u64)", s.text), s.used)?)
                }
                _ => return None,
            };
            machine.write(rd, value, bits)?;
            continue;
        }
        // ADD / SUB register with an unshifted, unextended second operand.
        if word & 0x1f20_0000 == 0x0b00_0000 && (word & 0x20c0_fc00) == 0 {
            let lhs = machine.scalar(rn, bits)?;
            let rhs = machine.scalar(rm, bits)?;
            let meth = if word & 0x4000_0000 != 0 { "wrapping_sub" } else { "wrapping_add" };
            let next = Scalar::expr(format!("({}).{meth}({})", lhs.text, rhs.text), lhs.used | rhs.used)?;
            machine.write(rd, Value::Scalar(next), bits)?;
            continue;
        }
        // MOV (ORR Rd,ZR,Rm) with no shift.
        if word & 0xffe0_ffe0 == 0xaa00_03e0 || word & 0xffe0_ffe0 == 0x2a00_03e0 {
            let src = machine.scalar(rm, bits)?;
            machine.write(rd, Value::Scalar(src), bits)?;
            continue;
        }
        // MOVZ / MOVN / MOVK: only known-literal modification for MOVK.
        let family = word & 0x7f80_0000;
        if matches!(family, 0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
            let shift = ((word >> 21) & 3) * 16;
            if shift >= bits as u32 { return None; }
            let part = (((word >> 5) & 0xffff) as u64) << shift;
            let value = if family == 0x5280_0000 { Scalar::literal(part) }
                        else if family == 0x1280_0000 {
                            Scalar::literal(if bits == 64 { !part } else { !(part as u32) as u64 })
                        } else {
                            let old = machine.scalar(rd, bits)?;
                            Scalar::expr(format!("(({} & {}_u64) | {part}_u64)", old.text,
                                !(0xffff_u64 << shift)), old.used)?
                        };
            machine.write(rd, Value::Scalar(value), bits)?;
            continue;
        }
        // Scalar, unsigned-offset, non-atomic stack loads and stores. The
        // variable is local only if the base is provably a stack-relative ptr.
        let class = word & 0xffc0_0000;
        let (load, size) = match class {
            0xf900_0000 => (false,8), 0xf940_0000 => (true,8),
            0xb900_0000 => (false,4), 0xb940_0000 => (true,4),
            0x7900_0000 => (false,2), 0x7940_0000 => (true,2),
            0x3900_0000 => (false,1), 0x3940_0000 => (true,1),
            _ => (false,0),
        };
        if size != 0 {
            let off = (((word >> 10) & 0xfff) as i64) * size as i64;
            let at = machine.addr(rn, off, size)?;
            if load {
                let value = machine.load(at,size)?;
                machine.write(rd, Value::Scalar(value), if size == 8 {64} else {32})?;
            } else {
                let value = machine.scalar(rd, if size == 8 {64} else {32})?;
                machine.store(at, size, value)?;
            }
            continue;
        }
        // Unmodeled instructions (including BL, branches, SIMD, GPR pairs,
        // external memory and unallocated encodings) abort the entire lift.
        return None;
    }
    let result = returned?;
    let mut body = String::new();
    let all_used = result.used | machine.mentioned;
    let max_argument = (0..8).rev().find(|&i| all_used & (1 << i) != 0);
    // Slots used in intermediate computations may depend on arguments even
    // if later overwritten; they remain executable source declarations.
    let params = max_argument.map_or(0, |i| i + 1);
    let labels = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let args = (0..params).map(|i| format!("{}: u64", labels[i])).collect::<Vec<_>>().join(", ");
    for line in &machine.declarations { body.push_str(line); body.push('\n'); }
    body.push_str(&format!("    {}\n", result.text));
    let source = format!("/// Recovered by verified AArch64 stack-value propagation.\n\
        pub fn {name}({args}) -> u64 {{\n{body}}}\n");
    (source.len() <= MAX_LEAF_SOURCE).then_some(source)
}

#[cfg(test)]
mod stack_leaf_tests {
    use super::*;
    fn words(w: &[u32]) -> Vec<u8> { w.iter().flat_map(|x| x.to_le_bytes()).collect() }
    #[test]
    fn spill_reload_add_lifts() {
        let b = words(&[0xd100_43ff,0xf900_03e0,0xf900_07e1,0xf940_03e2,
            0xf940_07e3,0x8b03_0040,0x9100_43ff,0xd65f_03c0]);
        let r = recover_stack_leaf(&b,"raw_entry").unwrap();
        assert!(r.contains("pub fn raw_entry(a: u64, b: u64) -> u64"));
        assert!(r.contains("wrapping_add"));
        assert!(r.contains("stack_m16"));
    }
    #[test]
    fn byte_store_masks_value() {
        let b = words(&[0xd100_43ff,0x3900_0fe0,0x3940_0fe0,0x9100_43ff,0xd65f_03c0]);
        assert!(recover_stack_leaf(&b,"raw_entry").unwrap().contains("255_u64"));
    }
    #[test]
    fn refuses_outside_frame_and_uninitialized_load() {
        assert!(recover_stack_leaf(&words(&[0xf900_03e0,0xd65f_03c0]),"f").is_none());
        assert!(recover_stack_leaf(&words(&[0xd100_43ff,0xf940_03e0,0x9100_43ff,0xd65f_03c0]),"f").is_none());
    }
    #[test]
    fn refuses_opaque_and_unbalanced_frame() {
        assert!(recover_stack_leaf(&words(&[0xd100_43ff,0xf900_03e0,0xd65f_03c0]),"f").is_none());
        assert!(recover_stack_leaf(&words(&[0xd100_43ff,0xf900_03e0,0xd503_245f,0x9400_0000,
            0x9100_43ff,0xd65f_03c0]),"f").is_none());
    }
}
