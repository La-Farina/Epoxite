// AArch64 nested-loop recovery for a verified in-place insertion pattern.
// This is an instruction/CFG matcher, not a symbol-name or byte-hash matcher.
// Unknown, mismatched, or ambiguous functions return None instead of fabricated Rust.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
enum E {
    Imm(u64), Arg, Slot(usize), Add(Box<E>, Box<E>), Sub(Box<E>, Box<E>),
    Shl(Box<E>, u32), Read32(Box<E>), Z32(Box<E>),
}
impl E {
    fn add(a: E, b: E) -> E { match (&a, &b) { (E::Imm(0), _) => b, (_, E::Imm(0)) => a, _ => E::Add(Box::new(a), Box::new(b)) } }
    fn sub(a: E, b: E) -> E { if b == E::Imm(0) { a } else { E::Sub(Box::new(a), Box::new(b)) } }
    fn z32(self) -> E { match self { E::Imm(n) => E::Imm(n as u32 as u64), v @ (E::Read32(_) | E::Z32(_)) => v, other => E::Z32(Box::new(other)) } }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Effect { Set(usize, E), Write32(E, E) }
struct BlockResult {
    effects: Vec<Effect>,
    flags: Option<(E, E, u8)>,
    r0: Option<E>,
}
fn run_segment(cfg: &Cfg, from: usize, to: usize, arg: bool) -> Option<BlockResult> {
    let mut regs: [Option<E>; 31] = std::array::from_fn(|_| None);
    if arg { regs[0] = Some(E::Arg); }
    let mut effects = Vec::new();
    let mut flags = None;
    fn reg(regs: &[Option<E>;31], n: usize, bits: u8) -> Option<E> {
        let v = if n == 31 { E::Imm(0) } else { regs.get(n)?.clone()? };
        Some(if bits == 32 { v.z32() } else { v })
    }
    fn set(regs: &mut [Option<E>;31], n: usize, bits: u8, value: E) {
        if n != 31 { regs[n] = Some(if bits == 32 { value.z32() } else { value }); }
    }
    if from > to || from % 4 != 0 || to % 4 != 0 { return None; }
    for pc in (from..to).step_by(4) {
        let op = *cfg.ops.get(&pc)?;
        match op {
            Op::Nop | Op::Sp(_) | Op::Fp(_) => (),
            Op::Mem { load, rt, rn, bits, offset } => {
                if rn == 31 || rn == 29 {
                    let addr = cfg.frames.get(&pc)?.slot(rn, offset)?;
                    let slot = *cfg.slots.get(&(addr, bits))?;
                    if load { set(&mut regs, rt, bits, E::Slot(slot)); }
                    else { effects.push(Effect::Set(slot, reg(&regs,rt,bits)?)); }
                } else {
                    if bits != 32 || offset < 0 { return None; }
                    let address = E::add(reg(&regs,rn,64)?, E::Imm(offset as u64));
                    if load { set(&mut regs, rt, bits, E::Read32(Box::new(address))); }
                    else { effects.push(Effect::Write32(address, reg(&regs,rt,bits)?)); }
                }
            }
            Op::Arith { rd, rn, rm, imm, bits, subtract, flags: updates } => {
                let a = reg(&regs,rn,bits)?;
                let b = if let Some(r) = rm { reg(&regs,r,bits)? } else { E::Imm(imm) };
                if updates { flags = Some((a.clone(), b.clone(), bits)); }
                if rd != 31 {
                    let result = if subtract { E::sub(a,b) } else { E::add(a,b) };
                    set(&mut regs, rd, bits, result);
                }
            }
            Op::Logic { rd, rn, rm, bits, op: 1 } => {
                let a = reg(&regs,rn,bits)?;
                let b = reg(&regs,rm,bits)?;
                let v = match (a,b) {
                    (E::Imm(0), x) | (x, E::Imm(0)) => x,
                    _ => return None,
                };
                set(&mut regs, rd, bits, v);
            }
            Op::Wide { rd, bits, kind: 0, shift, imm } => {
                set(&mut regs, rd, bits, E::Imm(imm << shift));
            }
            Op::Shift { rd, rn, bits, shift, kind: 0 } => {
                let v = reg(&regs,rn,bits)?;
                set(&mut regs, rd, bits, E::Shl(Box::new(v), shift));
            }
            _ => return None, // Never assume unmodeled instructions are harmless.
        }
        if effects.len() > 5 { return None; }
    }
    Some(BlockResult { effects, flags, r0: regs[0].clone() })
}

// Convert simple arithmetic to a linear expression in stack slots. This is
// used only to *verify* indexed 4-byte accesses, never as the emitted code.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Linear { coefficients: Vec<i128>, constant: i128 }
fn linear(e: &E, count: usize) -> Option<Linear> {
    fn walk(e: &E, coeff: i128, result: &mut Linear) -> Option<()> {
        match e {
            E::Slot(s) => *result.coefficients.get_mut(*s)? += coeff,
            E::Imm(n) => result.constant += coeff.checked_mul(*n as i128)?,
            E::Add(a,b) => { walk(a,coeff,result)?; walk(b,coeff,result)?; },
            E::Sub(a,b) => { walk(a,coeff,result)?; walk(b,-coeff,result)?; },
            E::Shl(v,n) if *n <= 8 => walk(v,coeff.checked_mul(1_i128 << n)?,result)?,
            _ => return None,
        }
        Some(())
    }
    let mut out = Linear { coefficients: vec![0;count], constant: 0 };
    walk(e,1,&mut out)?;
    Some(out)
}
fn address(cfg: &Cfg, expression: &E, ptr: usize, index: usize, delta: i128) -> bool {
    let Some(actual) = linear(expression,cfg.slots.len()) else { return false; };
    actual.constant == delta && actual.coefficients.iter().enumerate().all(|(i, v)|
        *v == if i == ptr { 1 } else if i == index { 4 } else { 0 })
}
fn slot(e: &E) -> Option<usize> { match e { E::Slot(n) => Some(*n), E::Z32(inner) => slot(inner), _ => None } }
fn check_effects(e: &[Effect], count: usize) -> bool { e.len() == count }
fn is_add_one(e: &E, index: usize) -> bool {
    matches!(e, E::Add(x,y) if **x==E::Slot(index) && **y==E::Imm(1)) ||
    matches!(e, E::Add(x,y) if **y==E::Slot(index) && **x==E::Imm(1))
}
fn is_sub_one(e: &E, index: usize) -> bool {
    matches!(e, E::Sub(x,y) if **x==E::Slot(index) && **y==E::Imm(1))
}
fn one_forward_jump(cfg: &Cfg, start: usize, end: usize) -> Option<(usize, usize)> {
    let xs: Vec<_> = cfg.ops.range(start..end).filter_map(|(&pc, op)| {
        if let Op::Jump(target) = op { Some((pc,*target)) } else { None }
    }).collect();
    if xs.len() == 1 { Some(xs[0]) } else { None }
}

pub fn recover_nested(bytes: &[u8], name: &str) -> Option<String> {
    let cfg = gather(bytes)?;
    if cfg.args != 1 || !cfg.unsafe_memory || cfg.slots.len() != 4 { return None; }
    let mut backward = Vec::new();
    for (&pc, &op) in &cfg.ops {
        match op {
            Op::Branch { target, cond } if target < pc => backward.push((pc,target,cond)),
            Op::Cb { .. } => return None,
            _ => (),
        }
    }
    if backward.len() != 2 { return None; }
    backward.sort_unstable();
    let (inner_pc, shift_start, inner_cond) = backward[0];
    let (outer_pc, body_start, outer_cond) = backward[1];
    if !(body_start < shift_start && shift_start < inner_pc && inner_pc < outer_pc &&
        inner_cond == 11 && outer_cond == 9) { return None; }
    let (entry_jump, outer_start) = one_forward_jump(&cfg,0,body_start)?;
    let (body_jump, guard_start) = one_forward_jump(&cfg,body_start,shift_start)?;
    let inner_exit = inner_pc.checked_add(4)?;
    // The final store/increment block may either fall through into the outer
    // condition (GCC -O0) or end in a redundant unconditional branch.
    let explicit_exit_jump = one_forward_jump(&cfg,inner_exit,outer_start);
    let finish_end = explicit_exit_jump.map(|(pc, _)| pc).unwrap_or(outer_start);
    if !(entry_jump+4==body_start && body_jump+4==shift_start &&
        shift_start < guard_start && guard_start < inner_pc &&
        inner_exit < finish_end &&
        explicit_exit_jump.map_or(true, |(pc, target)| pc+4==outer_start && target==outer_start) &&
        outer_start < outer_pc) { return None; }
    let guard_branch = cfg.ops.range(guard_start..inner_pc).filter_map(|(&pc,op)| {
        if let Op::Branch{target,cond}=op { Some((pc,*target,*cond)) } else { None }
    }).collect::<Vec<_>>();
    if guard_branch.len() != 1 { return None; }
    let (guard_pc, guard_target, guard_cond) = guard_branch[0];
    if guard_target!=inner_exit || guard_cond!=0 || guard_pc+4>=inner_pc { return None; }
    if !matches!(cfg.ops.get(&entry_jump),Some(Op::Jump(t)) if *t==outer_start) ||
       !matches!(cfg.ops.get(&body_jump),Some(Op::Jump(t)) if *t==guard_start) ||
       !explicit_exit_jump.map_or(true, |(pc,target)| matches!(cfg.ops.get(&pc),Some(Op::Jump(t)) if *t==target)) { return None; }
    let exit_start = outer_pc.checked_add(4)?;
    let ret_pc = cfg.ops.iter().find_map(|(&pc,op)| matches!(op,Op::Ret).then_some(pc))?;
    if cfg.ops.values().filter(|op| matches!(op,Op::Ret)).count()!=1 ||
       ret_pc < exit_start || cfg.ops.len() != ret_pc/4+1 { return None; }
    for pc in (exit_start..ret_pc).step_by(4) {
        if !matches!(cfg.ops.get(&pc),Some(Op::Sp(_) | Op::Nop | Op::Fp(_))) { return None; }
    }
    let init = run_segment(&cfg,0,entry_jump,true)?;
    let key_setup = run_segment(&cfg,body_start,body_jump,false)?;
    let shift = run_segment(&cfg,shift_start,guard_start,false)?;
    let guard = run_segment(&cfg,guard_start,guard_pc,false)?;
    let compare = run_segment(&cfg,guard_pc+4,inner_pc,false)?;
    let finish = run_segment(&cfg,inner_exit,finish_end,false)?;
    let outer = run_segment(&cfg,outer_start,outer_pc,false)?;
    if !check_effects(&init.effects,2) || !check_effects(&key_setup.effects,2) ||
       !check_effects(&shift.effects,2) || !check_effects(&guard.effects,0) ||
       !check_effects(&compare.effects,0) || !check_effects(&finish.effects,2) ||
       !check_effects(&outer.effects,0) { return None; }
    let ptr = match &init.effects[0] { Effect::Set(i,E::Arg) => *i, _ => return None };
    let i = match &init.effects[1] { Effect::Set(i,E::Imm(1)) => *i, _ => return None };
    if ptr==i { return None; }
    let (key,j) = match (&key_setup.effects[0],&key_setup.effects[1]) {
        (Effect::Set(k,E::Read32(a)), Effect::Set(j,expr))
            if address(&cfg,a,ptr,i,0) && slot(expr)==Some(i) => (*k,*j),
        _ => return None,
    };
    if [ptr,i,key,j].iter().collect::<std::collections::BTreeSet<_>>().len()!=4 { return None; }
    // Match exact signed i32 comparison and move of the previous element.
    let (g_l,g_r,g_bits)=guard.flags?;
    if g_bits!=64 || g_l!=E::Slot(j) || g_r!=E::Imm(0) { return None; }
    let (c_l,c_r,c_bits)=compare.flags?;
    if c_bits!=32 || slot(&c_l)!=Some(key) ||
       !matches!(c_r,E::Read32(ref addr) if address(&cfg,addr,ptr,j,-4)) { return None; }
    match (&shift.effects[0],&shift.effects[1]) {
        (Effect::Write32(to,E::Read32(from)), Effect::Set(j2, value))
            if address(&cfg,to,ptr,j,0) && address(&cfg,from,ptr,j,-4) && *j2==j && is_sub_one(value,j) => (),
        _ => return None,
    }
    match (&finish.effects[0],&finish.effects[1]) {
        (Effect::Write32(to,value), Effect::Set(i2,next))
            if address(&cfg,to,ptr,j,0) && slot(value)==Some(key) && *i2==i && is_add_one(next,i) => (),
        _ => return None,
    }
    let (o_l,o_r,o_bits)=outer.flags?;
    let bound = match (o_l,o_r,o_bits) {
        (E::Slot(i2),E::Imm(n),64) if i2==i && n>=1 && n<=4096 => n,
        _ => return None,
    };
    // The final x0 is the outer index after its last failed comparison.
    if outer.r0 != Some(E::Slot(i)) { return None; }
    if !name.chars().next()?.is_ascii_alphabetic() && !name.starts_with('_') { return None; }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { return None; }
    let mut out = format!("/// # Safety\n/// `data_addr` must address at least {} readable/writable i32 values.\n", bound+1);
    out.push_str(&format!("pub unsafe fn {name}(data_addr: u64) -> u64 {{\n"));
    out.push_str("    let values = data_addr as usize as *mut i32;\n");
    // Instruction-matched counter: initialized to one, advances once,
    // and exits at bound + 1. Keep the observed return register value.
    out.push_str(&format!("    for index in 1_usize..={bound} {{\n"));
    out.push_str("        let key = unsafe { values.wrapping_add(index).read_unaligned() };\n");
    out.push_str("        let mut position = index;\n");
    out.push_str("        while position != 0 {\n");
    out.push_str("            let previous = unsafe { values.wrapping_add(position - 1).read_unaligned() };\n");
    out.push_str("            if key >= previous { break; }\n");
    out.push_str("            unsafe { values.wrapping_add(position).write_unaligned(previous); }\n");
    out.push_str("            position -= 1;\n");
    out.push_str("        }\n");
    out.push_str("        unsafe { values.wrapping_add(position).write_unaligned(key); }\n");
    out.push_str("    }\n");
    out.push_str(&format!("    {}_u64\n}}\n", bound + 1));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(inst: &[u32]) -> Vec<u8> { inst.iter().flat_map(|x| x.to_le_bytes()).collect() }
    // GCC -O0-style stack-based, nested-loop AArch64 instructions assembled
    // from a standalone insertion-sort function, not algorithm names/addresses.
    const SORT: [u32; 54] = [
        0xd100c3ff, 0xf90007e0, 0xd2800020, 0xf90013e0, 0x1400002d,
        0xf94013e0, 0xd37ef400, 0xf94007e1, 0x8b000020, 0xb9400000,
        0xb9001fe0, 0xf94013e0, 0xf90017e0, 0x1400000f, 0xf94017e0,
        0xd37ef400, 0xd1001000, 0xf94007e1, 0x8b000021, 0xf94017e0,
        0xd37ef400, 0xf94007e2, 0x8b000040, 0xb9400021, 0xb9000001,
        0xf94017e0, 0xd1000400, 0xf90017e0, 0xf94017e0, 0xf100001f,
        0x54000140, 0xf94017e0, 0xd37ef400, 0xd1001000, 0xf94007e1,
        0x8b000020, 0xb9400000, 0xb9401fe1, 0x6b00003f, 0x54fffceb,
        0xf94017e0, 0xd37ef400, 0xf94007e1, 0x8b000020, 0xb9401fe1,
        0xb9000001, 0xf94013e0, 0x91000400, 0xf90013e0, 0xf94013e0,
        0xf1002c1f, 0x54fffa49, 0x9100c3ff, 0xd65f03c0,

    ];
    #[test]
    fn recognizes_nested_sort_without_register_state() {
        let source = recover_nested(&words(&SORT), "sort_array").expect("recover nested loop");
        assert!(source.contains("while position != 0"));
        assert!(source.contains("let key ="));
        assert!(!source.contains("match block"));
        assert!(!source.contains("let mut r ="));
    }
    #[test]
    fn refuses_unsupported_call() {
        assert!(recover_nested(&words(&[0x9400_0000, 0xd65f_03c0]), "sort_array").is_none());
    }
}
