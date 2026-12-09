// Epoxite v0.m: conservative AArch64 scalar GPR indexed/post-index memory.
// Included in decompile_aarch64_flow.rs alongside the existing byte-value IR.
// All offsets are concrete only when both the stack base and index are proved.

#[derive(Clone, Copy, Debug)]
struct XAccess {
    base: usize,
    index: Option<(usize, u8, usize)>, // Rm, extension option, scale
    post: Option<i64>,
    size: usize,
    store: bool,
    rt: usize,
}

fn x_access(word: u32) -> Option<XAccess> {
    let mode = word & 0x3f20_0c00;
    if mode != 0x3820_0800 && mode != 0x3800_0400 { return None; }
    let op = (word >> 22) & 3;
    // Opcode 2/3 are sign-extending or other encodings; do not model those.
    if op > 1 { return None; }
    let size = 1_usize << ((word >> 30) & 3);
    let base = ((word >> 5) & 31) as usize;
    let rt = (word & 31) as usize;
    let store = op == 0;
    if mode == 0x3800_0400 {
        // Post-index.  Base/destination overlap is constrained-unpredictable.
        if !store && base == rt { return None; }
        let imm = sext(((word >> 12) & 0x1ff) as u64, 9);
        Some(XAccess {base, index:None, post:Some(imm), size, store, rt})
    } else {
        let option = ((word >> 13) & 7) as u8;
        if !matches!(option,2|3|6|7) { return None; }
        let scale = if (word >> 12) & 1 == 1 { size } else { 1 };
        let index = ((word >> 16) & 31) as usize;
        Some(XAccess {base, index:Some((index,option,scale)),post:None,size,store,rt})
    }
}

fn x_offset(state: &DfState, access: XAccess) -> Option<i64> {
    let Some((reg,option,scale)) = access.index else { return Some(0); };
    let DfValue::Constant(raw) = state.read(reg,false) else { return None };
    let value = match option {
        2 => (raw as u32) as i64,             // UXTW
        3 => raw as i64,                      // UXTX / LSL
        6 => (raw as u32 as i32) as i64,      // SXTW
        7 => raw as i64,                      // SXTX
        _ => return None,
    };
    value.checked_mul(scale as i64)
}

fn x_stack_address(state: &DfState, access: XAccess) -> Option<i64> {
    let DfValue::StackOffset(base) = state.read(access.base,true) else { return None };
    let offset = x_offset(state,access)?;
    let start = base.checked_add(offset)?;
    if start < -M_STACK_LIMIT || start.checked_add(access.size as i64)? > 0 {
        return None;
    }
    Some(start)
}

fn x_base_after(previous: DfValue, step: i64) -> DfValue {
    if step >= 0 { df_arith_imm(previous,step as u64,false,true) }
    else { df_arith_imm(previous,step.unsigned_abs(),true,true) }
}

// Called before the original memory decoder. This path handles GPR-only
// indexed/post-indexed operations, without assuming independent memory aliases.
fn x_apply(state: &mut MState, word: u32, pc: u64, totals: &mut MStats) -> bool {
    let Some(access) = x_access(word) else { return false };
    let address = x_stack_address(&state.gpr,access);
    let prior_base = state.gpr.read(access.base,true);
    let mut loaded = None;
    if access.store {
        if let Some(at) = address {
            let values = m_bytes_scalar(state.gpr.read(access.rt,false),access.size);
            totals.known_writes += values.iter().filter(|v| v.is_some()).count();
            totals.unknown_writes += values.iter().filter(|v| v.is_none()).count();
            state.write(at,&values);
        } else {
            // Unknown external pointers can alias the local frame.
            state.stack.clear();
            totals.unsupported_alias_stores += 1;
        }
    } else if let Some(at) = address {
        let bytes = state.byte(at,access.size);
        if bytes.iter().all(Option::is_some) {
            let value = bytes.iter().enumerate().fold(0_u64, |sum,(i,b)| {
                sum | ((b.unwrap_or(0) as u64) << (i*8))
            });
            loaded = Some(value);
            totals.known_reads += access.size;
        } else { totals.unknown_reads += access.size; }
    } else { totals.unknown_reads += access.size; }

    let mut effect = DfStats::default();
    df_step(&mut state.gpr,word,pc,&mut effect);
    if effect.full_invalidations != 0 {
        state.stack.clear();
        state.simd = [[None;16];32];
        return true;
    }
    // v0.i's effect decoder marks post-index GPR bases unknown. The exact
    // immediate is now supported, so restore only that one proven update.
    if let Some(step) = access.post {
        state.gpr.write(access.base,x_base_after(prior_base,step),true);
    }
    if let Some(value) = loaded {
        // LDRB/LDRH/LDR W zero-extend to the corresponding X register.
        state.gpr.write(access.rt,DfValue::Constant(value),false);
    }
    true
}

/// The symbolic access listing does not assume that unknown indices are
/// constant or that external pointers cannot alias the local stack.
pub fn indexed_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (func,graph) = function_graph(info,address)?;
    let code = info.bytes_for(func);
    let solved = df_solve(&graph,func.address,code)?;
    let compiled = df_compile_blocks(&graph,func.address,code)?;
    let mut accesses = 0_usize;
    let mut resolved = 0_usize;
    let mut symbolic = 0_usize;
    let mut lines = Vec::<String>::new();
    for (i,words) in compiled.iter().enumerate() {
        let Some(mut state) = solved.before[i].clone() else { continue };
        for &(word,pc) in words {
            if let Some(mem) = x_access(word) {
                accesses += 1;
                let target = if let Some(at) = x_stack_address(&state,mem) {
                    resolved += 1;
                    format!("entry_sp{at:+}")
                } else {
                    symbolic += 1;
                    let idx = match mem.index {
                        Some((r,extension,scale)) => format!("x{r} (option={extension}, scale={scale})"),
                        None => format!("post-index {:+}",mem.post.unwrap_or(0)),
                    };
                    format!("base=x{} index={idx}; unresolved",mem.base)
                };
                if lines.len() < 96 {
                    lines.push(format!("0x{pc:x}: {} {}B -> {target}",
                        if mem.store {"store"} else {"load"}, mem.size));
                }
            }
            let mut ignored = DfStats::default();
            let previous_base = x_access(word).map(|m| (m,state.read(m.base,true)));
            df_step(&mut state,word,pc,&mut ignored);
            if let Some((m,base)) = previous_base {
                if let Some(step) = m.post { state.write(m.base,x_base_after(base,step),true); }
            }
        }
    }
    let mut out = format!("Epoxite v0.o AArch64 indexed scalar memory\n\
        function: {} @ 0x{:x} ({} bytes)\n\
        indexed and post-index accesses: {accesses}\n\
        proven stack addresses: {resolved}\n\
        symbolic/unresolved accesses: {symbolic}\n\
        Unknown indices and aliased memory are not inferred as Rust arrays.\n\n",
        func.name,func.address,func.size);
    for s in &lines { out.push_str(s);out.push('\n'); }
    if accesses > lines.len() { out.push_str("... more accesses omitted\n"); }
    Ok(out)
}

#[cfg(test)]
mod indexed_tests {
    use super::*;
    #[test]
    fn decodes_real_gcc_register_offset_accesses() {
        let strb = x_access(0x3820_6822).unwrap();
        assert_eq!((strb.base,strb.rt,strb.size,strb.store),(1,2,1,true));
        assert_eq!(strb.index,Some((0,3,1)));
        let ldrb = x_access(0x3860_6820).unwrap();
        assert_eq!((ldrb.size,ldrb.store),(1,false));
        let ldr_w = x_access(0xb860_6820).unwrap();
        assert_eq!((ldr_w.size,ldr_w.store),(4,false));
        assert!(x_access(0x3820_6822 | (2 << 22)).is_none());
    }
    #[test]
    fn stores_and_loads_concrete_indexed_stack_bytes() {
        let mut state = MState::entry();
        state.gpr.write(1,DfValue::StackOffset(-32),false);
        state.gpr.write(0,DfValue::Constant(5),false);
        state.gpr.write(2,DfValue::Constant(0x9a),false);
        let mut stats = MStats::default();
        assert!(x_apply(&mut state,0x3820_6822,0,&mut stats));
        assert_eq!(state.stack.get(&-27),Some(&0x9a));
        assert!(x_apply(&mut state,0x3860_6820,4,&mut stats));
        assert_eq!(state.gpr.read(0,false),DfValue::Constant(0x9a));
        assert_eq!((stats.known_writes,stats.known_reads),(1,1));
    }
    #[test]
    fn unknown_index_invalidates_alias_facts() {
        let mut state = MState::entry();
        state.gpr.write(1,DfValue::StackOffset(-32),false);
        state.stack.insert(-27,0x9a);
        state.gpr.write(2,DfValue::Constant(3),false);
        let mut stats = MStats::default();
        assert!(x_apply(&mut state,0x3820_6822,0,&mut stats));
        assert!(state.stack.is_empty());
        assert_eq!(stats.unsupported_alias_stores,1);
    }
    #[test]
    fn post_index_load_preserves_symbolic_argument_pointer() {
        let mut state = MState::entry();
        let mut stats = MStats::default();
        let load = x_access(0x3840_1409).unwrap();
        assert_eq!((load.base,load.rt,load.post,load.size,load.store),
                   (0,9,Some(1),1,false));
        assert!(x_apply(&mut state,0x3840_1409,0,&mut stats));
        assert_eq!(state.gpr.read(0,false),DfValue::ArgumentOffset(0,1));
    }
    #[test]
    fn signed_and_scaled_indices_are_bounded() {
        let mut state = DfState::function_entry();
        state.write(1,DfValue::StackOffset(-32),false);
        state.write(0,DfValue::Constant(3),false);
        // Real LDR W0, [X1,X0] with optional size scaling.
        let mut w = 0xb860_6820;
        let no_scale = x_access(w).unwrap();
        assert_eq!(x_stack_address(&state,no_scale),Some(-29));
        w |= 1 << 12;
        assert_eq!(x_stack_address(&state,x_access(w).unwrap()),Some(-20));
        state.write(0,DfValue::Unknown,false);
        assert_eq!(x_stack_address(&state,x_access(w).unwrap()),None);
    }
}
