//! Epoxite v0.4: conservative AArch64 loop / basic-block lifting.
//!
//! This is an instruction-semantics preserving lowering, not high-level
//! source reconstruction. Supports bounded, reachable A64 integer CFGs.
//! Unrecognized instructions, unsupported stack layouts, and calls abort.
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

const MAX_BYTES: usize = 2048;
const MAX_INSTRUCTIONS: usize = 400;
const MAX_STATES: usize = 10_000;

#[derive(Clone, Copy, Debug)]
enum Op {
    Ret,
    Nop,
    Jump(usize),
    Branch { target: usize, cond: u8 },
    Cb { target: usize, rn: usize, bits: u8, nonzero: bool },
    Sp(i64),
    Fp(i64),
    Mem { load: bool, rt: usize, rn: usize, bits: u8, offset: i64 },
    Arith { rd: usize, rn: usize, rm: Option<usize>, imm: u64, bits: u8, subtract: bool, flags: bool },
    Logic { rd: usize, rn: usize, rm: usize, bits: u8, op: u8 },
    Mul { rd: usize, rn: usize, rm: usize, bits: u8 },
    Wide { rd: usize, bits: u8, kind: u8, shift: u32, imm: u64 },
    Shift { rd: usize, rn: usize, bits: u8, shift: u32, kind: u8 },
}

fn signed(value: u32, bits: u32) -> i64 {
    ((value as i64) << (64 - bits)) >> (64 - bits)
}
fn branch_target(pc: usize, off: i64, size: usize) -> Option<usize> {
    let t = (pc as i64).checked_add(off)?;
    if t < 0 || t % 4 != 0 || t >= size as i64 { return None; }
    Some(t as usize)
}
fn decode(w: u32, pc: usize, size: usize) -> Option<Op> {
    if w == 0xd65f_03c0 { return Some(Op::Ret); }
    if matches!(w, 0xd503_201f | 0xd503_245f | 0xd503_249f) { return Some(Op::Nop); }
    if w & 0xff00_0010 == 0x5400_0000 {
        let cond = (w & 15) as u8;
        if !matches!(cond, 0 | 1 | 2 | 3 | 8 | 9 | 10 | 11 | 12 | 13) { return None; }
        return Some(Op::Branch { target: branch_target(pc, signed((w >> 5) & 0x7ffff, 19) * 4, size)?, cond });
    }
    if w & 0x7e00_0000 == 0x3400_0000 {
        return Some(Op::Cb {
            target: branch_target(pc, signed((w >> 5) & 0x7ffff, 19) * 4, size)?,
            rn: (w & 31) as usize, bits: if (w >> 31) != 0 { 64 } else { 32 },
            nonzero: w & 0x0100_0000 != 0,
        });
    }
    // BL/calls intentionally not modeled. Only the unconditional B opcode.
    if w & 0xfc00_0000 == 0x1400_0000 {
        return Some(Op::Jump(branch_target(pc, signed(w & 0x03ff_ffff, 26) * 4, size)?));
    }
    let load_store = w & 0xffc0_0000;
    let mem = match load_store {
        0xb900_0000 => Some((false, 32, 4_i64)),
        0xb940_0000 => Some((true, 32, 4_i64)),
        0xf900_0000 => Some((false, 64, 8_i64)),
        0xf940_0000 => Some((true, 64, 8_i64)),
        _ => None,
    };
    if let Some((load, bits, scale)) = mem {
        return Some(Op::Mem { load, rt: (w & 31) as usize, rn: ((w >> 5) & 31) as usize,
            bits, offset: (((w >> 10) & 0xfff) as i64) * scale });
    }
    let unscaled = w & 0xffe0_0c00;
    if matches!(unscaled, 0xb800_0000 | 0xb840_0000 | 0xf800_0000 | 0xf840_0000) {
        return Some(Op::Mem { load: unscaled == 0xb840_0000 || unscaled == 0xf840_0000,
            rt: (w & 31) as usize, rn: ((w >> 5) & 31) as usize,
            bits: if (w >> 31) != 0 { 64 } else { 32 },
            offset: signed((w >> 12) & 0x1ff, 9) });
    }
    // ADD/SUB immediate (including CMP and stack pointer adjustment).
    if w & 0x1f00_0000 == 0x1100_0000 {
        let bits = if (w >> 31) != 0 { 64 } else { 32 };
        let sub = w & 0x4000_0000 != 0;
        let flags = w & 0x2000_0000 != 0;
        let rn = ((w >> 5) & 31) as usize;
        let rd = (w & 31) as usize;
        let immediate = (((w >> 10) & 0xfff) as u64) << (if w & 0x0040_0000 != 0 { 12 } else { 0 });
        if !flags && rn == 31 && rd == 31 && bits == 64 {
            return Some(Op::Sp(if sub { -(immediate as i64) } else { immediate as i64 }));
        }
        if !flags && rn == 31 && rd == 29 && bits == 64 && !sub {
            return Some(Op::Fp(immediate as i64));
        }
        if rn == 31 || (flags && !sub) || (rd == 31 && !flags) { return None; }
        return Some(Op::Arith { rd, rn, rm: None, imm: immediate, bits, subtract: sub, flags });
    }
    // ADD/SUB (shifted register), but only with zero shift for now.
    if w & 0x1f20_0000 == 0x0b00_0000 {
        if w & 0x00c0_fc00 != 0 { return None; }
        let bits = if (w >> 31) != 0 { 64 } else { 32 };
        let sub = w & 0x4000_0000 != 0;
        let flags = w & 0x2000_0000 != 0;
        let rd = (w & 31) as usize;
        if (flags && !sub) || (rd == 31 && !flags) { return None; }
        return Some(Op::Arith { rd, rn: ((w >> 5) & 31) as usize,
            rm: Some(((w >> 16) & 31) as usize), imm: 0, bits, subtract: sub, flags });
    }
    // AND, ORR (including MOV alias), EOR, but not ANDS/flag-changing forms.
    if w & 0x1f00_0000 == 0x0a00_0000 {
        if w & 0x00e0_fc00 != 0 { return None; }
        let op = ((w >> 29) & 3) as u8;
        if op == 3 { return None; }
        return Some(Op::Logic { rd: (w & 31) as usize, rn: ((w >> 5) & 31) as usize,
            rm: ((w >> 16) & 31) as usize, bits: if (w >> 31) != 0 { 64 } else { 32 }, op });
    }
    // MUL is MADD with Ra = zero.
    if w & 0x1fe0_8000 == 0x1b00_0000 && ((w >> 10) & 31) == 31 {
        return Some(Op::Mul { rd: (w & 31) as usize, rn: ((w >> 5) & 31) as usize,
            rm: ((w >> 16) & 31) as usize, bits: if (w >> 31) != 0 { 64 } else { 32 } });
    }
    // MOVZ, MOVN and MOVK.
    let wide = w & 0x7f80_0000;
    if matches!(wide, 0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
        let bits = if (w >> 31) != 0 { 64 } else { 32 };
        let shift = ((w >> 21) & 3) * 16;
        if shift >= bits as u32 { return None; }
        return Some(Op::Wide { rd: (w & 31) as usize, bits,
            kind: if wide == 0x5280_0000 { 0 } else if wide == 0x1280_0000 { 1 } else { 2 },
            shift, imm: ((w >> 5) & 0xffff) as u64 });
    }
    // Common UBFM/SBFM aliases for LSL, LSR and ASR.
    let kind = w & 0x7f80_0000;
    if kind == 0x5300_0000 || kind == 0x1300_0000 {
        let bits = if (w >> 31) != 0 { 64 } else { 32 };
        let n = (w >> 22) & 1;
        if n != (if bits == 64 { 1 } else { 0 }) { return None; }
        let immr = (w >> 16) & 63;
        let imms = (w >> 10) & 63;
        let (shift, shift_kind) = if kind == 0x5300_0000 && imms + 1 == immr && immr != 0 {
            (bits as u32 - immr, 0)
        } else if imms == bits as u32 - 1 {
            (immr, if kind == 0x5300_0000 { 1 } else { 2 })
        } else { return None; };
        if shift >= bits as u32 { return None; }
        return Some(Op::Shift { rd: (w & 31) as usize, rn: ((w >> 5) & 31) as usize, bits, shift, kind: shift_kind });
    }
    None
}

impl Op {
    fn successors(self, pc: usize) -> Vec<usize> {
        match self {
            Op::Ret => vec![],
            Op::Jump(t) => vec![t],
            Op::Branch { target, .. } | Op::Cb { target, .. } => vec![target, pc + 4],
            _ => vec![pc + 4],
        }
    }
    fn terminal(self) -> bool {
        matches!(self, Op::Ret | Op::Jump(_) | Op::Branch { .. } | Op::Cb { .. })
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Frame { sp: i64, fp: Option<i64> }
impl Frame {
    fn after(mut self, op: Op) -> Option<Self> {
        match op {
            Op::Sp(delta) => self.sp = self.sp.checked_add(delta)?,
            Op::Fp(delta) => self.fp = Some(self.sp.checked_add(delta)?),
            _ => (),
        }
        if !(-16384..=16384).contains(&self.sp) { return None; }
        Some(self)
    }
    fn slot(&self, rn: usize, offset: i64) -> Option<i64> {
        let start = match rn { 31 => self.sp, 29 => self.fp?, _ => return None };
        let addr = start.checked_add(offset)?;
        if !(-16384..=16384).contains(&addr) { return None; }
        Some(addr)
    }
}

struct Cfg {
    ops: BTreeMap<usize, Op>,
    frames: BTreeMap<usize, Frame>,
    slots: BTreeMap<(i64, u8), usize>,
    args: usize,
    unsafe_memory: bool,
}
fn gather(bytes: &[u8]) -> Option<Cfg> {
    if bytes.len() < 4 || bytes.len() > MAX_BYTES || bytes.len() % 4 != 0 { return None; }
    let mut ops = BTreeMap::new();
    let mut todo = vec![0_usize];
    while let Some(pc) = todo.pop() {
        if ops.contains_key(&pc) { continue; }
        if ops.len() >= MAX_INSTRUCTIONS { return None; }
        let w = u32::from_le_bytes(bytes.get(pc..pc.checked_add(4)?)?.try_into().ok()?);
        let op = decode(w, pc, bytes.len())?;
        for dest in op.successors(pc) {
            if dest >= bytes.len() { return None; }
            todo.push(dest);
        }
        ops.insert(pc, op);
    }
    if !ops.values().any(|op| matches!(op, Op::Ret)) { return None; }
    // Resolve stack and frame-pointer layouts along every reachable edge.
    // Reject divergent SP offsets at a basic-block merge.
    let mut frames = BTreeMap::new();
    let mut queue = VecDeque::from([(0_usize, Frame { sp: 0, fp: None })]);
    while let Some((pc, frame)) = queue.pop_front() {
        if let Some(old) = frames.get(&pc) {
            if *old != frame { return None; }
            continue;
        }
        let op = *ops.get(&pc)?;
        if matches!(op, Op::Ret) && frame.sp != 0 { return None; }
        frames.insert(pc, frame);
        let out = frame.after(op)?;
        for next in op.successors(pc) { queue.push_back((next, out)); }
    }
    let mut locations: BTreeSet<(i64, u8)> = BTreeSet::new();
    let mut unsafe_memory = false;
    for (&pc, &op) in &ops {
        if let Op::Mem { rn, bits, offset, .. } = op {
            if rn == 31 || rn == 29 {
                locations.insert((frames.get(&pc)?.slot(rn, offset)?, bits));
            } else { unsafe_memory = true; }
        }
    }
    if locations.len() > 96 { return None; }
    let mut last_end = i64::MIN;
    for &(off, bits) in &locations {
        if off < last_end { return None; } // no overlapping stack accesses in v0.4
        last_end = off.checked_add((bits / 8) as i64)?;
    }
    let slots: BTreeMap<(i64, u8), usize> = locations.iter().copied().enumerate()
        .map(|(i, slot)| (slot, i)).collect();

    // Path-sensitive definite-assignment checks on register and stack reads.
    // Unknown incoming registers (x8..x30) or uninitialized locals reject.
    let mut seen: HashSet<(usize, u32, u128, bool)> = HashSet::new();
    let mut work = vec![(0_usize, 0_u32, 0_u128, false)];
    let mut args = 0;
    while let Some((pc, mut regs, mut defined_stack, mut flags)) = work.pop() {
        if !seen.insert((pc, regs, defined_stack, flags)) { continue; }
        if seen.len() > MAX_STATES { return None; }
        let op = *ops.get(&pc)?;
        let mut read = |r: usize| -> Option<()> {
            if r == 31 { return Some(()); }
            if regs & (1u32 << r) == 0 {
                if r > 7 { return None; }
                args = args.max(r + 1);
            }
            Some(())
        };
        let mut written = None;
        match op {
            Op::Ret => read(0)?,
            Op::Nop | Op::Jump(_) | Op::Sp(_) | Op::Fp(_) => (),
            Op::Branch { .. } => if !flags { return None; },
            Op::Cb { rn, .. } => read(rn)?,
            Op::Mem { rt, rn, bits, offset, load } => {
                if rn != 31 && rn != 29 { read(rn)?; }
                if let Some(address) = frames.get(&pc)?.slot(rn, offset) {
                    let bit = 1u128 << *slots.get(&(address, bits))?;
                    if load {
                        if defined_stack & bit == 0 { return None; }
                    } else { read(rt)?; defined_stack |= bit; }
                } else if !load { read(rt)?; }
                if load { written = Some(rt); }
            }
            Op::Arith { rd, rn, rm, flags: updates_flags, .. } => {
                read(rn)?;
                if let Some(r) = rm { read(r)?; }
                if updates_flags { flags = true; }
                if rd != 31 { written = Some(rd); }
            }
            Op::Logic { rd, rn, rm, .. } | Op::Mul { rd, rn, rm, .. } => {
                read(rn)?; read(rm)?; written = Some(rd);
            }
            Op::Wide { rd, kind, .. } => {
                if kind == 2 { read(rd)?; }
                written = Some(rd);
            }
            Op::Shift { rd, rn, .. } => { read(rn)?; written = Some(rd); }
        }
        if let Some(rd) = written { if rd != 31 { regs |= 1u32 << rd; } }
        for dest in op.successors(pc) { work.push((dest, regs, defined_stack, flags)); }
    }
    Some(Cfg { ops, frames, slots, args, unsafe_memory })
}

fn reg(r: usize, bits: u8) -> String {
    if r == 31 { return "0_u64".into(); }
    if bits == 32 { format!("(r[{r}] as u32 as u64)") } else { format!("r[{r}]") }
}
fn assign(rd: usize, bits: u8, expr: &str) -> String {
    if rd == 31 { return String::new(); }
    if bits == 32 { format!("r[{rd}] = ({expr}) as u32 as u64;") }
    else { format!("r[{rd}] = ({expr}) as u64;") }
}
fn slot_name(location: i64) -> String {
    if location < 0 { format!("stack_m{}", -location) }
    else { format!("stack_p{location}") }
}
fn emit(op: Op, pc: usize, cfg: &Cfg) -> Option<String> {
    let line = match op {
        Op::Nop | Op::Sp(_) | Op::Fp(_) => String::new(),
        Op::Mem { load, rt, rn, bits, offset } => {
            let is_stack = rn == 31 || rn == 29;
            if is_stack {
                let address = cfg.frames.get(&pc)?.slot(rn, offset)?;
                let place = slot_name(address);
                if load { assign(rt, bits, &place) }
                else { format!("{place} = {} as {};", reg(rt, bits), if bits == 32 { "u32" } else { "u64" }) }
            } else {
                let base = reg(rn, 64);
                let address = if offset == 0 { base } else { format!("({base}).wrapping_add({offset}_i64 as u64)") };
                let ty = if bits == 32 { "u32" } else { "u64" };
                if load {
                    assign(rt, bits, &format!("unsafe {{ ({address} as usize as *const {ty}).read_unaligned() }}"))
                } else {
                    format!("unsafe {{ ({address} as usize as *mut {ty}).write_unaligned({} as {ty}); }}", reg(rt, bits))
                }
            }
        }
        Op::Arith { rd, rn, rm, imm, bits, subtract, flags } => {
            let lhs = reg(rn, bits);
            let rhs = if let Some(rm) = rm { reg(rm, bits) } else { format!("{imm}_u64") };
            let mut s = String::new();
            if flags {
                s.push_str(&format!("cmp_left = {lhs}; cmp_right = {rhs}; cmp_bits = {bits};\n"));
            }
            if rd != 31 {
                s.push_str(&assign(rd, bits,
                    &format!("({lhs}).wrapping_{}({rhs})", if subtract { "sub" } else { "add" })));
            }
            s
        }
        Op::Logic { rd, rn, rm, bits, op } => {
            let operator = match op { 0 => "&", 1 => "|", 2 => "^", _ => return None };
            assign(rd, bits, &format!("({}) {operator} ({})", reg(rn, bits), reg(rm, bits)))
        }
        Op::Mul { rd, rn, rm, bits } =>
            assign(rd, bits, &format!("({}).wrapping_mul({})", reg(rn, bits), reg(rm, bits))),
        Op::Wide { rd, bits, kind, shift, imm } => {
            let mask = if bits == 32 { "0xffff_ffff_u64" } else { "u64::MAX" };
            let expr = match kind {
                0 => format!("({imm}_u64 << {shift})"),
                1 => format!("!({imm}_u64 << {shift})"),
                2 => format!("(r[{rd}] & !(0xffff_u64 << {shift})) | ({imm}_u64 << {shift})"),
                _ => return None,
            };
            assign(rd, bits, &format!("({expr}) & {mask}"))
        }
        Op::Shift { rd, rn, bits, shift, kind } => {
            let left = reg(rn, bits);
            let expr = match kind {
                0 => format!("({left}).wrapping_shl({shift})"),
                1 => format!("({left}).wrapping_shr({shift})"),
                2 if bits == 32 => format!("(({left}) as u32 as i32 >> {shift}) as u32 as u64"),
                2 => format!("(({left}) as i64 >> {shift}) as u64"),
                _ => return None,
            };
            assign(rd, bits, &expr)
        }
        Op::Jump(_) | Op::Branch { .. } | Op::Cb { .. } | Op::Ret => return None,
    };
    Some(line)
}
fn flag_condition(cond: u8) -> Option<String> {
    let left = "cmp_left";
    let right = "cmp_right";
    let text = match cond {
        0 => format!("{left} == {right}"),
        1 => format!("{left} != {right}"),
        2 => format!("{left} >= {right}"),
        3 => format!("{left} < {right}"),
        8 => format!("{left} > {right}"),
        9 => format!("{left} <= {right}"),
        10 | 11 | 12 | 13 => {
            let op = match cond { 10 => ">=", 11 => "<", 12 => ">", 13 => "<=", _ => return None };
            format!("(if cmp_bits == 32 {{ cmp_left as u32 as i32 as i64 }} else {{ cmp_left as i64 }}) {op} (if cmp_bits == 32 {{ cmp_right as u32 as i32 as i64 }} else {{ cmp_right as i64 }})")
        }
        _ => return None,
    };
    Some(text)
}

// Detect a simple head-tested natural loop in the CFG, not by symbol name or
// instruction addresses. Emit a real Rust loop when the graph proves the shape:
// preheader -> header, header -> body/exit, body -> header, exit -> return.
fn single_loop(cfg: &Cfg, blocks: &BTreeMap<usize, Vec<usize>>) -> Option<(usize, usize, usize, usize, u8)> {
    if blocks.len() != 4 { return None; }
    let preheader = 0;
    let pre = blocks.get(&preheader)?;
    let Op::Jump(header) = *cfg.ops.get(pre.last()?)? else { return None; };
    let head = blocks.get(&header)?;
    let head_last = *head.last()?;
    let Op::Branch { target: body, cond } = *cfg.ops.get(&head_last)? else { return None; };
    let exit = head_last.checked_add(4)?;
    if !(preheader < body && body < header && header < exit) { return None; }
    let body_block = blocks.get(&body)?;
    let body_last = *body_block.last()?;
    let goes_to_header = match *cfg.ops.get(&body_last)? {
        Op::Jump(t) => t == header,
        op if !op.terminal() => body_last + 4 == header,
        _ => false,
    };
    if !goes_to_header { return None; }
    let exit_block = blocks.get(&exit)?;
    if !matches!(cfg.ops.get(exit_block.last()?)?, Op::Ret) { return None; }
    Some((preheader, body, header, exit, cond))
}
fn emit_block_instructions(out: &mut String, cfg: &Cfg, blocks: &BTreeMap<usize, Vec<usize>>,
    start: usize, indent: &str) -> Option<()> {
    let instructions = blocks.get(&start)?;
    for &pc in instructions {
        let op = *cfg.ops.get(&pc)?;
        if op.terminal() { continue; }
        let statement = emit(op, pc, cfg)?;
        for line in statement.lines() {
            if !line.is_empty() { out.push_str(&format!("{indent}{line}\n")); }
        }
    }
    Some(())
}

/// Lower a bounded, fully recognized AArch64 integer function to executable
/// Rust, using structured simple loops or an explicit basic-block fallback.
/// External memory accesses are exposed only inside an `unsafe fn`.
pub fn recover_cfg(bytes: &[u8], name: &str) -> Option<String> {
    let cfg = gather(bytes)?;
    if !cfg.ops.iter().any(|(&pc, op)| match op {
        Op::Jump(t) | Op::Branch { target: t, .. } | Op::Cb { target: t, .. } => *t <= pc,
        _ => false,
    }) { return None; } // preserve v0.3 for acyclic functions

    let mut leaders = BTreeSet::from([0_usize]);
    for (&pc, &op) in &cfg.ops {
        match op {
            Op::Jump(t) => { leaders.insert(t); }
            Op::Branch { target, .. } | Op::Cb { target, .. } => {
                leaders.insert(target); leaders.insert(pc + 4);
            }
            _ => (),
        }
    }
    let mut blocks: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &start in &leaders {
        let mut insts = Vec::new();
        let mut pc = start;
        loop {
            let op = *cfg.ops.get(&pc)?;
            insts.push(pc);
            if op.terminal() { break; }
            pc += 4;
            if leaders.contains(&pc) { break; }
        }
        blocks.insert(start, insts);
    }
    // All reachable instructions must belong to exactly one emitted block.
    let emitted = blocks.values().map(Vec::len).sum::<usize>();
    if emitted != cfg.ops.len() { return None; }

    let params = (0..cfg.args).map(|i| format!("{}: u64", ["a", "b", "c", "d", "e", "f", "g", "h"][i]))
        .collect::<Vec<_>>().join(", ");
    let mut out = format!("// AArch64 CFG recovery: machine-register semantics, not original Rust.\n");
    if cfg.unsafe_memory {
        out.push_str("// SAFETY: caller must supply valid memory addresses for external loads/stores.\n");
    }
    out.push_str(&format!("pub {}fn {name}({params}) -> u64 {{\n", if cfg.unsafe_memory { "unsafe " } else { "" }));
    out.push_str("    let mut r = [0_u64; 31];\n");
    for (i, n) in ["a", "b", "c", "d", "e", "f", "g", "h"].iter().take(cfg.args).enumerate() {
        out.push_str(&format!("    r[{i}] = {n};\n"));
    }
    for &(location, bits) in cfg.slots.keys() {
        out.push_str(&format!("    let mut {}: {} = 0;\n", slot_name(location), if bits == 32 { "u32" } else { "u64" }));
    }
    out.push_str("    let mut cmp_left = 0_u64;\n    let mut cmp_right = 0_u64;\n    let mut cmp_bits = 64_u8;\n");
    if let Some((pre, body, head, exit, cond)) = single_loop(&cfg, &blocks) {
        // Reorder only the validated loop header so its condition is tested
        // before the body, exactly matching the backwards branch semantics.
        emit_block_instructions(&mut out, &cfg, &blocks, pre, "    ")?;
        out.push_str("    loop {\n");
        emit_block_instructions(&mut out, &cfg, &blocks, head, "        ")?;
        out.push_str(&format!("        if !({}) {{ break; }}\n", flag_condition(cond)?));
        emit_block_instructions(&mut out, &cfg, &blocks, body, "        ")?;
        out.push_str("    }\n");
        emit_block_instructions(&mut out, &cfg, &blocks, exit, "    ")?;
        out.push_str("    r[0]\n}\n");
        return Some(out);
    }
    out.push_str("    let mut block = 0_usize;\n    loop {\n        match block {\n");
    for (&leader, insts) in &blocks {
        out.push_str(&format!("            {leader} => {{\n"));
        for &pc in insts {
            let op = *cfg.ops.get(&pc)?;
            if op.terminal() {
                let end_line = match op {
                    Op::Ret => "return r[0];".into(),
                    Op::Jump(t) => format!("block = {t};"),
                    Op::Branch { target, cond } => {
                        let c = flag_condition(cond)?;
                        format!("block = if {c} {{ {target} }} else {{ {} }};", pc + 4)
                    }
                    Op::Cb { target, rn, bits, nonzero } => {
                        format!("block = if {} {} 0 {{ {target} }} else {{ {} }};",
                            reg(rn, bits), if nonzero { "!=" } else { "==" }, pc + 4)
                    }
                    _ => return None,
                };
                out.push_str(&format!("                {end_line}\n"));
            } else {
                let statement = emit(op, pc, &cfg)?;
                for line in statement.lines() { if !line.is_empty() { out.push_str(&format!("                {line}\n")); } }
            }
        }
        if !cfg.ops.get(insts.last()?)?.terminal() {
            let next = *insts.last()? + 4;
            if !blocks.contains_key(&next) { return None; }
            out.push_str(&format!("                block = {next};\n"));
        }
        out.push_str("            }\n");
    }
    out.push_str("            _ => unreachable!(\"CFG block was validated\"),\n        }\n    }\n}\n");
    Some(out)
}

mod pretty {
    include!("decompile_aarch64_pretty.rs");
}
pub use pretty::{recover_pretty, recover_cfg_named, recover_readable, source_name};
mod nested {
    include!("decompile_aarch64_nested.rs");
}
pub use nested::recover_nested;

#[cfg(test)]
mod tests {
    use super::*;
    fn words(inst: &[u32]) -> Vec<u8> {
        inst.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    const FIBONACCI: [u32; 25] = [
        0xd100c3ff, 0xf90007e0, 0xf9000bff, 0xd2800020, 0xf9000fe0,
        0xf90013ff, 0x1400000c, 0xf9400be1, 0xf9400fe0, 0x8b000020,
        0xf90017e0, 0xf9400fe0, 0xf9000be0, 0xf94017e0, 0xf9000fe0,
        0xf94013e0, 0x91000400, 0xf90013e0, 0xf94013e1, 0xf94007e0,
        0xeb00003f, 0x54fffe43, 0xf9400be0, 0x9100c3ff, 0xd65f03c0,
    ];
    const CHECKSUM: [u32; 32] = [
        0xd10083ff, 0xf90007e0, 0xd28464a0, 0xf2b08440, 0xf2d39c80,
        0xf2f97e40, 0xf9000be0, 0xf9000fff, 0x14000012, 0xf9400fe0,
        0xd37ef400, 0xf94007e1, 0x8b000020, 0xb9400000, 0x2a0003e0,
        0xf9400be1, 0xca000020, 0xf9000be0, 0xf9400be1, 0xd2803660,
        0xf2c02000, 0x9b007c20, 0xf9000be0, 0xf9400fe0, 0x91000400,
        0xf9000fe0, 0xf9400fe0, 0xf1002c1f, 0x54fffda9, 0xf9400be0,
        0x910083ff, 0xd65f03c0,
    ];
    #[test]
    fn fibonacci_real_aarch64_bytes() {
        let src = recover_cfg(&words(&FIBONACCI), "fibonacci_recovered").expect("recover loop");
        assert!(src.contains("wrapping_add"));
        assert!(src.contains("loop {"));
        assert!(!src.contains("match block"));
        assert!(src.contains("stack_m"));
        assert!(!src.contains("unsafe fn"));
    }
    #[test]
    fn checksum_real_aarch64_bytes() {
        let src = recover_cfg(&words(&CHECKSUM), "checksum_recovered").expect("recover memory loop");
        assert!(src.contains("wrapping_mul"));
        assert!(src.contains("read_unaligned"));
        assert!(!src.contains("match block"));
        assert!(src.contains("unsafe fn"));
    }
    #[test]
    fn pretty_fibonacci_has_named_loop_and_legacy_entry() {
        let source = recover_pretty(&words(&FIBONACCI), "fibonacci", "recovered_ae0")
            .expect("recover structured Fibonacci");
        assert!(source.contains("pub fn fibonacci("));
        assert!(source.contains("pub fn recovered_ae0("));
        assert!(source.contains("loop {"));
        assert!(!source.contains("match block"));
        assert!(!source.contains("let mut r ="));
    }
    #[test]
    fn pretty_checksum_folds_constants() {
        let source = recover_pretty(&words(&CHECKSUM), "checksum", "recovered_c24")
            .expect("recover structured checksum");
        assert!(source.contains("unsafe fn checksum("));
        assert!(source.contains("wrapping_mul"));
        assert!(source.contains("read_unaligned"));
        assert!(source.contains("loop {"));
        assert!(!source.contains("match block"));
    }
    #[test]
    fn named_cfg_always_keeps_legacy_api() {
        let source = recover_cfg_named(&words(&FIBONACCI), "fibonacci", "recovered_ae0")
            .expect("CFG fallback");
        assert!(source.contains("pub fn fibonacci("));
        assert!(source.contains("pub fn recovered_ae0("));
    }
    #[test]
    fn reject_calls() {
        let code = [0x9400_0000, 0xd65f_03c0];
        assert!(recover_cfg(&words(&code), "bad").is_none());
    }
    #[test]
    fn reject_invalid_backwards_branch() {
        let code = [0x17ff_ffff, 0xd65f_03c0];
        assert!(recover_cfg(&words(&code), "bad").is_none());
    }
}
