// Epoxite v0.l: bounded stack byte-value propagation and verified SIMD
// initialization semantics on the v0.g CFG. This is diagnostic memory IR,
// not complete memory SSA or general NEON vector reconstruction.
// Included inside decompile_aarch64_flow.rs; uses the existing A64 CFG,
// precise GPR-effects decoder, and known stack-relative addresses.

const M_STACK_LIMIT: i64 = 4096;
const M_MAX_VISITS: usize = 60_000;

#[derive(Clone, PartialEq, Eq)]
struct MState {
    gpr: DfState,
    simd: [[Option<u8>; 16]; 32],
    // Only *known* constant bytes. Missing entries mean unknown memory.
    stack: BTreeMap<i64, u8>,
}
impl MState {
    fn entry() -> Self {
        Self { gpr: DfState::function_entry(), simd: [[None;16];32], stack: BTreeMap::new() }
    }
    fn join(&self, incoming: &Self, at: u64) -> Self {
        let mut next = self.clone();
        next.gpr = df_join(&self.gpr, &incoming.gpr, at);
        for (reg, values) in next.simd.iter_mut().enumerate() {
            for (lane, bit) in values.iter_mut().enumerate() {
                if *bit != incoming.simd[reg][lane] { *bit = None; }
            }
        }
        next.stack.retain(|offset, value| incoming.stack.get(offset) == Some(value));
        next
    }
    fn address(&self, base: usize, delta: i64, size: usize) -> Option<i64> {
        let DfValue::StackOffset(off) = self.gpr.read(base,true) else { return None };
        let start = off.checked_add(delta)?;
        if start < -M_STACK_LIMIT || start.checked_add(size as i64)? > 0 { return None; }
        Some(start)
    }
    fn byte(&self, at: i64, n: usize) -> Vec<Option<u8>> {
        (0..n).map(|i| self.stack.get(&(at+i as i64)).copied()).collect()
    }
    fn write(&mut self, at: i64, values: &[Option<u8>]) {
        for (i, &v) in values.iter().enumerate() {
            let loc = at + i as i64;
            if let Some(b) = v { self.stack.insert(loc, b); }
            else { self.stack.remove(&loc); }
        }
    }
}
#[derive(Default, Clone, Copy)]
struct MStats {
    known_writes: usize,
    unknown_writes: usize,
    known_reads: usize,
    unknown_reads: usize,
    verified_simd_initializers: usize,
    vector_values_invalidated: usize,
    unsupported_alias_stores: usize,
}

fn m_can_be_simd(word: u32) -> bool {
    matches!((word >> 24) as u8,
        0x0e|0x0f|0x1c|0x1e|0x1f|0x2e|0x2f|0x4e|0x4f|0x5c|0x5e|0x5f|0x6e|0x6f|0x7e|0x7f|0x9c|0xdc|
        0x3c|0x3d|0x7c|0x7d|0xbc|0xbd|0xfc|0xfd|
        0x2c|0x2d|0x6c|0x6d|0xac|0xad|0xec|0xed)
}
fn m_is_simd_memory(word: u32) -> bool {
    (word & 0x3f00_0000) == 0x3d00_0000 ||
    (word & 0x3f00_0000) == 0x3c00_0000 ||
    (word & 0x3e00_0000) == 0x2c00_0000
}
// Stores with addressing modes outside m_access are unknown aliases, not
// permission to assume the current stack bytes remain unchanged.
fn m_unmodeled_store(word: u32) -> bool {
    if m_access(word).is_some() || x_access(word).is_some() { return false; }
    let mode = word & 0x3f20_0c00;
    if matches!(mode, 0x3800_0000 | 0x3800_0400 | 0x3800_0c00 | 0x3820_0800) {
        return ((word >> 22) & 3) == 0;
    }
    // SIMD unscaled, register-offset and pair stores with writeback.
    if matches!(mode, 0x3c00_0000 | 0x3c00_0400 | 0x3c00_0c00 | 0x3c20_0800) {
        return (word & (1 << 22)) == 0;
    }
    if (word & 0x3e00_0000) == 0x2800_0000 || (word & 0x3e00_0000) == 0x2c00_0000 {
        return (word & (1 << 22)) == 0;
    }
    false
}

fn m_bytes_scalar(value: DfValue, size: usize) -> Vec<Option<u8>> {
    if let DfValue::Constant(n) = value {
        (0..size).map(|i| Some((n >> (8*i)) as u8)).collect()
    } else { vec![None;size] }
}
// Returns an explicitly supported unsigned-offset or no-writeback unscaled
// memory access. Pair operations rely on k_memory's verified decode.
fn m_access(word: u32) -> Option<(usize, i64, usize, bool, usize)> {
    if let Some(mem) = k_memory(word) { return Some(mem); }
    // Advanced SIMD STP/LDP Dn,Dm, [base,#imm7*8], OFFSET form.
    // k_memory recognizes the 32-bit and 128-bit SIMD pair encodings,
    // but not the 64-bit D-register pair (0x6d...).  An otherwise supported
    // store used by GCC's stack prologue must not be treated as an unknown
    // alias *or* as unknown SIMD arithmetic: its vector sources are unchanged.
    // Other addressing modes (post/pre-index) are deliberately excluded.
    match word & 0xffc0_0000 {
        0x6d00_0000 | 0x6d40_0000 => {
            let base = ((word >> 5) & 31) as usize;
            let immediate = sext(((word >> 15) & 0x7f) as u64, 7);
            let store = (word & 0x0040_0000) == 0;
            return Some((base, immediate * 8, 8, store, 2));
        }
        _ => (),
    }
    let mode = word & 0x3f20_0c00;
    if mode != 0x3c00_0000 { return None; }
    // SIMD unscaled STUR/LDUR, no pre/post-index writeback.
    let top = word & 0xffe0_0c00;
    let (size, store) = match top {
        0xfc00_0000 => (8, true), 0xfc40_0000 => (8, false),
        0xbc00_0000 => (4, true), 0xbc40_0000 => (4, false),
        0x3c00_0000 => (1, true), 0x3c40_0000 => (1, false),
        _ => return None,
    };
    let base = ((word >> 5) & 31) as usize;
    let imm = sext(((word >> 12) & 0x1ff) as u64, 9);
    Some((base,imm,size,store,1))
}
fn m_step(state: &mut MState, word: u32, pc: u64, totals: &mut MStats) {
    if x_apply(state,word,pc,totals) { return; }
    let rt = (word & 31) as usize;
    let rt2 = ((word >> 10) & 31) as usize;
    let mut handled_simd = false;

    // Architecture-confirmed MOVI encodings (immediate 0x00 or 0x01).
    // Unknown SIMD arithmetic is never treated as identity.
    if word & !31_u32 == 0x4f00_e420 { // MOVI Vd.16B,#0x01
        state.simd[rt] = [Some(1);16];
        totals.verified_simd_initializers += 1;
        handled_simd = true;
    } else if word & !31_u32 == 0x4f00_0400 { // MOVI Vd.4S,#0
        state.simd[rt] = [Some(0);16];
        totals.verified_simd_initializers += 1;
        handled_simd = true;
    }

    // Process memory before advancing scalar registers: STR consumes its
    // original value and LDR may add a known value after df_step kills Rt.
    let mut loaded_scalar: Vec<(usize, usize, u64)> = Vec::new();
    let mut loaded_vector: Vec<(usize, Vec<Option<u8>>)> = Vec::new();
    if let Some((base, displacement, size, store, count)) = m_access(word) {
        let vector = m_is_simd_memory(word);
        let targets = [rt, rt2];
        for item in 0..count {
            let delta = displacement.checked_add((item*size) as i64);
            let at = delta.and_then(|d| state.address(base,d,size));
            if let Some(offset) = at {
                if store {
                    let values = if vector { state.simd[targets[item]][..size].to_vec() }
                                 else { m_bytes_scalar(state.gpr.read(targets[item], false), size) };
                    totals.known_writes += values.iter().filter(|v| v.is_some()).count();
                    totals.unknown_writes += values.iter().filter(|v| v.is_none()).count();
                    state.write(offset, &values);
                } else {
                    let values = state.byte(offset,size);
                    if values.iter().all(Option::is_some) {
                        totals.known_reads += size;
                        if vector {
                            loaded_vector.push((targets[item],values));
                        } else {
                            let v = values.iter().enumerate().fold(0_u64, |acc,(i,b)|
                                acc | ((b.unwrap_or(0) as u64) << (8*i)));
                            loaded_scalar.push((targets[item],size,v));
                        }
                    } else {
                        totals.unknown_reads += size;
                        if vector { state.simd[targets[item]] = [None;16]; }
                    }
                }
            } else {
                if store {
                    // An unproven external pointer may alias stack memory.
                    // Discard all stack byte facts rather than assume it cannot.
                    state.stack.clear();
                    totals.unsupported_alias_stores += 1;
                } else { totals.unknown_reads += size; }
                if vector && !store { state.simd[targets[item]] = [None;16]; }
            }
        }
        handled_simd = vector;
    }

    // Any call may observe or modify stack memory via aliases. We do not
    // infer escaped-pointer behavior until call summaries are available.
    if is_call(word) || m_unmodeled_store(word) {
        state.stack.clear();
        totals.unsupported_alias_stores += 1;
        if is_call(word) { state.simd = [[None;16];32]; }
    }
    let mut ignored = DfStats::default();
    df_step(&mut state.gpr, word, pc, &mut ignored);
    // A fully unrecognized instruction's memory effects are not proven.
    if ignored.full_invalidations != 0 {
        state.stack.clear();
        state.simd = [[None;16];32];
    }
    for (reg,size,value) in loaded_scalar {
        state.gpr.write(reg,DfValue::Constant(value),false);
        // k_memory only includes unsigned zero-extending scalar LDR variants.
        debug_assert!(matches!(size,1|2|4|8));
    }
    for (reg,values) in loaded_vector {
        state.simd[reg] = [None;16];
        state.simd[reg][..values.len()].copy_from_slice(&values);
    }
    if !handled_simd && m_can_be_simd(word) {
        // Precise SIMD destination semantics are not yet established. Killing
        // only Vd would be unsound for some opcodes; kill all vector facts.
        state.simd = [[None;16];32];
        totals.vector_values_invalidated += 1;
    }
}
fn m_instructions_solve(graph: &[Block], base: u64, bytes: &[u8])
    -> Result<(Vec<Option<MState>>, Vec<Option<MState>>,usize),String> {
    if graph.is_empty() || graph.len() > 2048 { return Err("invalid CFG for memory analysis".into()); }
    let compiled = df_compile_blocks(graph,base,bytes)?;
    let by_address = graph.iter().enumerate().map(|(i,b)| (b.start,i)).collect::<BTreeMap<_,_>>();
    let mut entry: Vec<Option<MState>> = vec![None;graph.len()];
    let mut exit: Vec<Option<MState>> = vec![None;graph.len()];
    let mut queue = VecDeque::new();
    let mut queued = vec![false;graph.len()];
    entry[0] = Some(MState::entry());
    queue.push_back(0_usize);
    queued[0] = true;
    let mut visits = 0;
    while let Some(i) = queue.pop_front() {
        queued[i] = false;
        visits += 1;
        if visits > M_MAX_VISITS { return Err("memory IR fixpoint budget exceeded".into()); }
        let Some(mut out) = entry[i].clone() else { continue };
        for &(word,pc) in &compiled[i] { m_step(&mut out,word,pc,&mut MStats::default()); }
        if exit[i].as_ref() == Some(&out) { continue; }
        exit[i] = Some(out.clone());
        for succ in &graph[i].successors {
            let Some(&j) = by_address.get(succ) else { continue };
            let changed = match &entry[j] {
                None => { entry[j]=Some(out.clone()); true }
                Some(previous) => {
                    let joined = previous.join(&out,graph[j].start);
                    if &joined != previous { entry[j]=Some(joined);true } else {false}
                }
            };
            if changed && !queued[j] { queue.push_back(j);queued[j]=true; }
        }
    }
    Ok((entry,exit,visits))
}

/// Show real, known constant bytes and explicit unknowns. This does not claim
/// arbitrary stack-variable identity or general vectorized computation.
pub fn memory_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (func,graph) = function_graph(info,address)?;
    let code = info.bytes_for(func);
    let compiled = df_compile_blocks(&graph,func.address,code)?;
    let (before,after,visits) = m_instructions_solve(&graph,func.address,code)?;
    let mut output = format!("Epoxite v0.l stack byte-value / NEON initializer IR\n\
      function: {} @ 0x{:x} ({} bytes)\n\
      basic blocks: {}\nfixpoint visits: {}\n\
      Memory bytes are little-endian; values are proven constants only.\n\
      Unknown stores/aliases and unmodeled instructions invalidate facts.\n\
      This is not complete memory SSA, vector arithmetic, or recovered Rust.\n\n",
      func.name,func.address,func.size,graph.len(),visits);
    let mut sum = MStats::default();
    let mut entries = Vec::new();
    for (i,block) in graph.iter().enumerate() {
        let Some(mut state) = before[i].clone() else { continue };
        let mut local = MStats::default();
        for &(word,pc) in &compiled[i] { m_step(&mut state,word,pc,&mut local); }
        sum.known_writes += local.known_writes;
        sum.unknown_writes += local.unknown_writes;
        sum.known_reads += local.known_reads;
        sum.unknown_reads += local.unknown_reads;
        sum.verified_simd_initializers += local.verified_simd_initializers;
        sum.vector_values_invalidated += local.vector_values_invalidated;
        sum.unsupported_alias_stores += local.unsupported_alias_stores;
        let known_in = before[i].as_ref().map_or(0,|s| s.stack.len());
        let known_out = after[i].as_ref().map_or(0,|s| s.stack.len());
        if local.known_writes != 0 || local.known_reads != 0 || known_out != known_in {
            entries.push(format!("0x{:x}..0x{:x}  stack-known={} -> {} bytes, constant-writes={}, constant-reads={}, unknown-writes={}\n",
                block.start,block.end,known_in,known_out,local.known_writes,local.known_reads,local.unknown_writes));
            // Highlight contiguous constants, including the 0/1 sieve bytes
            // observed at the end of the optimized main's prologue.
            if known_out >= 4 {
                let mut groups = Vec::<(i64,usize,u8)>::new();
                for (&at,&byte) in &state.stack {
                    if let Some((start,len,value)) = groups.last_mut() {
                        if *value == byte && at == *start + *len as i64 { *len+=1;continue; }
                    }
                    groups.push((at,1,byte));
                }
                for (offset,n,value) in groups.into_iter().filter(|(_,n,_)| *n >= 4).take(4) {
                    entries.push(format!("    stack[{offset:+}..{:+}] = 0x{value:02x} repeated {n} bytes\n", offset+n as i64));
                }
            }
        }
    }
    output.push_str(&format!("observed known byte writes: {}\nobserved unknown byte writes: {}\n\
        observed known byte reads: {}\nobserved unknown byte reads: {}\n\
        verified MOVI vector initializers: {}\n\
        SIMD/FP operations with invalidated vector facts: {}\n\
        potentially aliasing stores (memory facts cleared): {}\n\n",
        sum.known_writes,sum.unknown_writes,sum.known_reads,sum.unknown_reads,
        sum.verified_simd_initializers,sum.vector_values_invalidated,sum.unsupported_alias_stores));
    for line in entries.iter().take(35) { output.push_str(line); }
    if entries.len() > 35 { output.push_str("... further memory observations omitted\n"); }
    Ok(output)
}

/// Emit compileable Rust constants for byte arrays proven at *individual
/// basic-block exits*. These are snapshots of stack bytes, not a reconstruction
/// of the complete function or a claim that the arrays stay constant.
pub fn fragments_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (func,graph) = function_graph(info,address)?;
    let (_,exits,_) = m_instructions_solve(&graph,func.address,info.bytes_for(func))?;
    let mut fragments = Vec::<(u64,i64,Vec<u8>)>::new();
    let mut seen = BTreeSet::<(i64,Vec<u8>)>::new();
    for (i,state) in exits.iter().enumerate() {
        let Some(state) = state else { continue };
        let mut start = None;
        let mut bytes = Vec::<u8>::new();
        let mut last = None;
        let flush = |fragments: &mut Vec<(u64,i64,Vec<u8>)>,
                     seen: &mut BTreeSet<(i64,Vec<u8>)>,
                     start: Option<i64>, bytes: &[u8], at: u64| {
            if let Some(start) = start {
                if (8..=512).contains(&bytes.len()) &&
                    seen.insert((start,bytes.to_vec())) {
                    fragments.push((at,start,bytes.to_vec()));
                }
            }
        };
        for (&off,&byte) in &state.stack {
            if last.is_some_and(|prev| off != prev + 1) {
                flush(&mut fragments,&mut seen,start,&bytes,graph[i].end);
                start = None;
                bytes.clear();
            }
            if start.is_none() { start=Some(off); }
            bytes.push(byte);
            last=Some(off);
        }
        flush(&mut fragments,&mut seen,start,&bytes,graph[i].end);
    }
    fragments.sort_by_key(|(_,_,data)| std::cmp::Reverse(data.len()));
    let mut source = format!("// Epoxite v0.l verified *partial* AArch64 memory snapshots.\n\
          // Function {} @ 0x{:x}. No full-body Rust recovery is implied.\n\
          // Each fragment is proven only at its cited block exit, and may be overwritten later.\n\n",
          func.name,func.address);
    if fragments.is_empty() {
        source.push_str("// No supported contiguous constant stack fragments of at least 8 bytes.\n");
    }
    for (i,(exit,offset,bytes)) in fragments.iter().take(8).enumerate() {
        source.push_str(&format!("// Snapshot after block ending 0x{exit:x}, entry SP offset {offset:+}.\n"));
        source.push_str(&format!("pub const STACK_FRAGMENT_{i}: [u8; {}] = [\n",bytes.len()));
        for chunk in bytes.chunks(16) {
            source.push_str("    ");
            for b in chunk { source.push_str(&format!("0x{b:02x}, ")); }
            source.push('\n');
        }
        source.push_str("];\n\n");
    }
    Ok(source)
}

#[cfg(test)]
mod memory_ir_tests {
    use super::*;
    #[test]
    fn d_pair_store_does_not_destroy_q31_initializer() {
        // Real instruction word at optimized main+0x38.  D13/D14 are unknown,
        // but the pair store at SP+176 cannot overwrite the sieve buffer or
        // clobber V31, whose value was established by MOVI at function entry.
        let d_pair = 0x6d0b_3bed;
        assert_eq!(m_access(d_pair), Some((31, 176, 8, true, 2)));
        assert!(!m_unmodeled_store(d_pair));
        let mut s = MState::entry();
        let mut stats = MStats::default();
        for (pc, word) in [
            (0x880,0x4f00_e43f), // movi v31.16b,#1
            (0x884,0xd103_03ff), // sub sp,sp,#192
            (0x8b8,d_pair),      // stp d13,d14,[sp,#176]
            (0x8cc,0x3d80_03ff), // str q31,[sp]
            (0x8d4,0x3d80_17ff), // str q31,[sp,#80]
            (0x8d8,0x7900_03ff), // strh wzr,[sp]
            (0x8dc,0xad00_ffff), // stp q31,q31,[sp,#16]
            (0x8e0,0xad01_ffff), // stp q31,q31,[sp,#48]
            (0x8e4,0xfc05_d3ff), // stur d31,[sp,#93]
        ] { m_step(&mut s,word,pc,&mut stats); }
        assert_eq!(s.stack.len(), 101);
        assert_eq!(s.stack.get(&-192), Some(&0));
        assert_eq!(s.stack.get(&-191), Some(&0));
        assert_eq!(s.stack.get(&-190), Some(&1));
        assert_eq!(s.stack.get(&-92), Some(&1));
        assert_eq!(stats.verified_simd_initializers, 1);
        assert_eq!(stats.unsupported_alias_stores, 0);
    }
    #[test]
    fn unknown_d_pair_does_not_forge_vector_constants() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        m_step(&mut s, 0xd103_03ff, 0, &mut stats);
        m_step(&mut s, 0x6d0b_3bed, 4, &mut stats); // unknown D13,D14
        assert!(s.stack.get(&-16).is_none());
        assert!(s.stack.get(&-1).is_none());
        assert_eq!(stats.known_writes, 0);
        assert_eq!(stats.unknown_writes, 16);
    }
    #[test]
    fn exact_movi_and_stack_q_store() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        for (pc,word) in [(0,0xd103_03ff),(4,0x4f00_e43f),(8,0x3d80_03ff),
                          (12,0x7900_03ff)] {
            m_step(&mut s,word,pc,&mut stats);
        }
        assert_eq!(s.stack.get(&-192),Some(&0));
        assert_eq!(s.stack.get(&-191),Some(&0));
        assert_eq!(s.stack.get(&-190),Some(&1));
        assert_eq!(s.stack.get(&-177),Some(&1));
        assert_eq!(stats.verified_simd_initializers,1);
    }
    #[test]
    fn pairs_and_stur_extend_constant_sieve() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        for (pc,word) in [(0,0xd103_03ff),(4,0x4f00_e43f),(8,0x3d80_03ff),
                (12,0x3d80_17ff),(16,0xad00_ffff),(20,0xad01_ffff),
                (24,0xfc05_d3ff),(28,0x7900_03ff)] { m_step(&mut s,word,pc,&mut stats); }
        assert_eq!(s.stack.len(),101);
        assert_eq!(s.stack.get(&-192),Some(&0));
        assert_eq!(s.stack.get(&-191),Some(&0));
        assert_eq!(s.stack.get(&-92),Some(&1));
    }
    #[test]
    fn unknown_stack_write_kills_known_bytes() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        for (pc,word) in [(0,0xd100_43ff),(4,0x4f00_e43f),(8,0x3d80_03ff),
                (12,0xf900_03e0)] { m_step(&mut s,word,pc,&mut stats); }
        assert!(!s.stack.contains_key(&-16));
        assert_eq!(s.stack.get(&-8),Some(&1));
    }
    #[test]
    fn indexed_store_and_call_clear_unproven_aliases() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        s.stack.insert(-8,1);
        // STRB W2,[X1,X0] is now decoded by x_access/x_apply. Its unknown
        // destination still clears stack facts because it may alias the frame.
        assert!(x_access(0x3820_6822).is_some());
        assert!(!m_unmodeled_store(0x3820_6822));
        m_step(&mut s,0x3820_6822,4,&mut stats);
        assert!(s.stack.is_empty());
        s.stack.insert(-8,1);
        m_step(&mut s,0x9400_0000,8,&mut stats); // BL
        assert!(s.stack.is_empty());
        assert_eq!(stats.unsupported_alias_stores,2);
    }
    #[test]
    fn join_drops_different_bytes_and_keeps_equal_bytes() {
        let mut a = MState::entry();
        let mut b = a.clone();
        a.stack.insert(-8,1);a.stack.insert(-7,1);
        b.stack.insert(-8,1);b.stack.insert(-7,0);
        let joined = a.join(&b,0x100);
        assert_eq!(joined.stack.get(&-8),Some(&1));
        assert_eq!(joined.stack.get(&-7),None);
    }
    #[test]
    fn unverified_simd_operation_invalidates_vector_facts() {
        let mut s = MState::entry();
        let mut stats = MStats::default();
        m_step(&mut s,0x4f00_e43f,0,&mut stats);
        m_step(&mut s,0x4e27_8cfe,4,&mut stats);
        assert!(s.simd[31].iter().all(Option::is_none));
    }
}
