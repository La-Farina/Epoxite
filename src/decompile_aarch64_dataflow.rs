// Epoxite v0.i: bounded AArch64 GPR abstract interpretation with precise kills.
//
// Included into decompile_aarch64_flow so the existing verified block graph
// remains the one source of truth. This is diagnostic data-flow, NOT Rust
// recovery, a complete AArch64 instruction emulator, or fully renamed SSA.
// A phi marks an unknown merge of distinct *abstract* incoming values.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DfValue {
    Unknown,
    Constant(u64),
    Argument(u8),
    ArgumentOffset(u8, u64),
    StackOffset(i64),
    ImageAddress(u64),
    Phi { block: u64, register: u8 },
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct DfState {
    x: [DfValue; 31],
    sp: Option<i64>,
}

impl DfState {
    fn function_entry() -> Self {
        let mut state = Self { x: [DfValue::Unknown; 31], sp: Some(0) };
        // AAPCS64: the first 8 *possible* integer/pointer parameters.
        // Their original source-level types and even their use are unknown.
        for i in 0..8 { state.x[i] = DfValue::Argument(i as u8); }
        state
    }
    fn read(&self, r: usize, allow_sp: bool) -> DfValue {
        if r == 31 {
            if allow_sp { self.sp.map(DfValue::StackOffset).unwrap_or(DfValue::Unknown) }
            else { DfValue::Constant(0) }
        } else { self.x[r] }
    }
    fn write(&mut self, r: usize, value: DfValue, allow_sp: bool) {
        if r == 31 {
            if allow_sp { self.sp = match value { DfValue::StackOffset(offset) => Some(offset), _ => None }; }
        } else { self.x[r] = value; }
    }
    fn invalidate(&mut self) {
        self.x.fill(DfValue::Unknown);
        self.sp = None;
    }
    fn after_call(&mut self) {
        // AAPCS64 call-clobbered x0..x18 (including platform register x18).
        // x19..x29 are preserved. Link register x30 is overwritten by BL/BLR.
        for r in 0..=18 { self.x[r] = DfValue::Unknown; }
        self.x[30] = DfValue::Unknown;
    }
}

fn df_join_value(a: DfValue, b: DfValue, block: u64, register: u8) -> DfValue {
    if a == b { return a; }
    if a == DfValue::Unknown || b == DfValue::Unknown { return DfValue::Unknown; }
    if matches!(a, DfValue::Phi { block: at, register: r } if at == block && r == register) {
        return a;
    }
    if matches!(b, DfValue::Phi { block: at, register: r } if at == block && r == register) {
        return b;
    }
    DfValue::Phi { block, register }
}
fn df_join(old: &DfState, next: &DfState, block: u64) -> DfState {
    let mut result = old.clone();
    for r in 0..31 {
        result.x[r] = df_join_value(old.x[r], next.x[r], block, r as u8);
    }
    result.sp = if old.sp == next.sp { old.sp } else { None };
    result
}

fn df_arith_imm(value: DfValue, n: u64, subtract: bool, wide: bool) -> DfValue {
    if !wide {
        return match value {
            DfValue::Constant(v) => {
                let a = v as u32;
                let b = n as u32;
                DfValue::Constant(if subtract { a.wrapping_sub(b) } else { a.wrapping_add(b) } as u64)
            }
            _ => DfValue::Unknown,
        };
    }
    if n == 0 { return value; }
    let delta = if subtract { 0_u64.wrapping_sub(n) } else { n };
    match value {
        DfValue::Constant(v) => DfValue::Constant(v.wrapping_add(delta)),
        DfValue::Argument(i) => DfValue::ArgumentOffset(i,delta),
        DfValue::ArgumentOffset(i,v) => {
            let new = v.wrapping_add(delta);
            if new == 0 { DfValue::Argument(i) } else { DfValue::ArgumentOffset(i,new) }
        }
        DfValue::StackOffset(offset) => {
            let inc = if subtract { -(n as i128) } else { n as i128 };
            i64::try_from(offset as i128 + inc)
                .map(DfValue::StackOffset).unwrap_or(DfValue::Unknown)
        }
        DfValue::ImageAddress(addr) => {
            let result = if subtract { addr.checked_sub(n) } else { addr.checked_add(n) };
            result.map(DfValue::ImageAddress).unwrap_or(DfValue::Unknown)
        }
        _ => DfValue::Unknown,
    }
}

#[derive(Default, Clone, Copy)]
struct DfStats {
    decoded: usize,
    opaque: usize,
    calls: usize,
    opaque_preserved: usize,
    opaque_destinations: usize,
    opaque_writebacks: usize,
    full_invalidations: usize,
}

/// Tracks known values only for fully supported instruction semantics.
/// Unknown arithmetic values use independently classified GPR effects below;
/// unclassified instructions still invalidate the entire abstract state.
fn df_step(state: &mut DfState, word: u32, pc: u64, stats: &mut DfStats) {
    if is_call(word) {
        state.after_call();
        stats.calls += 1;
        stats.decoded += 1;
        return;
    }
    let rd = (word & 31) as usize;
    let rn = ((word >> 5) & 31) as usize;
    let rm = ((word >> 16) & 31) as usize;
    let is_wide = word >> 31 == 1;
    let mov_family = word & 0x7f80_0000;

    // MOVZ / MOVN / MOVK (move-wide immediate, both W and X forms).
    if matches!(mov_family, 0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
        let half = ((word >> 21) & 3) * 16;
        if is_wide || half < 32 {
            let imm = (((word >> 5) & 0xffff) as u64) << half;
            let new = if mov_family == 0x5280_0000 {
                DfValue::Constant(imm)
            } else if mov_family == 0x1280_0000 {
                DfValue::Constant(if is_wide { !imm } else { !(imm as u32) as u64 })
            } else {
                match state.read(rd,false) {
                    DfValue::Constant(prev) => {
                        let mask = !(0xffff_u64 << half);
                        let bits = (prev & mask) | imm;
                        DfValue::Constant(if is_wide { bits } else { bits as u32 as u64 })
                    }
                    _ => DfValue::Unknown,
                }
            };
            state.write(rd,new,false);
            stats.decoded += 1;
            return;
        }
    }
    // ADD/SUB immediate (NOT the ADDS/SUBS flag-setting variants).
    let add_class = word & 0x7f00_0000;
    if matches!(add_class, 0x1100_0000 | 0x5100_0000) {
        let shift = (word >> 22) & 3;
        if shift <= 1 {
            let imm = (((word >> 10) & 0xfff) as u64) << (shift * 12);
            let value = df_arith_imm(state.read(rn,true),imm,add_class == 0x5100_0000,is_wide);
            state.write(rd,value,true);
            stats.decoded += 1;
            return;
        }
    }
    // Alias MOV Wd,Wm / MOV Xd,Xm = ORR Rd,ZR,Rm,LSL #0.
    if word & 0xffe0_ffe0 == 0xaa00_03e0 || word & 0xffe0_ffe0 == 0x2a00_03e0 {
        let v = state.read(rm,false);
        let value = if is_wide { v } else {
            match v { DfValue::Constant(n) => DfValue::Constant(n as u32 as u64),
                      _ => DfValue::Unknown }
        };
        state.write(rd,value,false);
        stats.decoded += 1;
        return;
    }
    // ADR/ADRP: these are IMAGE-RELATIVE symbolic addresses in PIEs, not
    // absolute pointers usable outside the current loader mapping.
    if matches!(word & 0x9f00_0000, 0x1000_0000 | 0x9000_0000) {
        let immlo = ((word >> 29) & 3) as u64;
        let immhi = ((word >> 5) & 0x7ffff) as u64;
        let displacement = sext((immhi << 2) | immlo, 21);
        let base = if (word & 0x9f00_0000) == 0x9000_0000 { pc & !0xfff } else { pc };
        let displacement = if (word & 0x9f00_0000) == 0x9000_0000 {
            displacement.checked_mul(4096)
        } else { Some(displacement) };
        let value = displacement.and_then(|n| pc_add(base,n))
            .map(DfValue::ImageAddress).unwrap_or(DfValue::Unknown);
        state.write(rd,value,false);
        stats.decoded += 1;
        return;
    }
    // Ordinary unsigned-offset scalar loads/stores cannot change GPR bases.
    // The value loaded from memory is not known without a memory model.
    let memclass = word & 0xffc0_0000;
    if matches!(memclass, 0xf940_0000 | 0xb940_0000 | 0x7940_0000 | 0x3940_0000) {
        state.write(rd,DfValue::Unknown,false);
        stats.decoded += 1;
        return;
    }
    if matches!(memclass, 0xf900_0000 | 0xb900_0000 | 0x7900_0000 | 0x3900_0000) {
        stats.decoded += 1;
        return;
    }
    // Signed-offest-free LDP/STP 32/64-bit GPR and SIMD offset forms.
    // Pre/post-indexed pairs are deliberately excluded (base writeback).
    match word & 0xffc0_0000 {
        0xa900_0000 | 0x2900_0000 | 0xad00_0000 | 0x2d00_0000 => {
            stats.decoded += 1;
            return;
        }
        0xa940_0000 | 0x2940_0000 => {
            let rt2 = ((word >> 10) & 31) as usize;
            state.write(rd,DfValue::Unknown,false);
            state.write(rt2,DfValue::Unknown,false);
            stats.decoded += 1;
            return;
        }
        0xad40_0000 | 0x2d40_0000 => {
            stats.decoded += 1;
            return;
        }
        _ => (),
    }
    // CMP immediate or register: changes NZCV, not tracked GPRs.
    // Do not classify arbitrary SUBS with a non-zero destination as CMP.
    if ((word & 0x7f00_001f) == 0x7100_001f && ((word >> 22) & 3) <= 1) ||
       ((word & 0x7f20_001f) == 0x6b00_001f) {
        stats.decoded += 1;
        return;
    }
    // LDR literal loads unknown memory; STR literal is not an A64 encoding.
    if word & 0xbf00_0000 == 0x1800_0000 {
        state.write(rd,DfValue::Unknown,false);
        stats.decoded += 1;
        return;
    }
    // Exact NOP or BTI hint instructions; no GPR modifications.
    if word == 0xd503_201f || matches!(word, 0xd503_241f | 0xd503_245f | 0xd503_249f | 0xd503_24df) {
        stats.decoded += 1;
        return;
    }
    // Non-call branch / conditional branch / return: no GPR writes. Branch
    // predicates and exception edges remain unknown; graph decides successors.
    match ending(word,pc) {
        Ending::Direct(_) | Ending::Conditional(_,_) | Ending::Return | Ending::Indirect => {
            stats.decoded += 1;
            return;
        }
        _ => (),
    }
    // The value result is unknown, but an instruction's architectural
    // register-write footprint may still be provable from its opcode class.
    df_unknown_step(state, word, stats);
}

// Preserve independent GPR facts only for verified A64 instruction classes.
// This is an effects decoder, not a reconstruction of SIMD or memory values.
// When a class permits a writeback, its base is killed unless the signed
// immediate can be propagated exactly; aliases and unallocated encodings are
// deliberately allowed to lose precision. Unknown classes kill everything.
fn df_unknown_step(state: &mut DfState, word: u32, stats: &mut DfStats) {
    stats.opaque += 1;
    let rt = (word & 31) as usize;
    let rn = ((word >> 5) & 31) as usize;
    let rt2 = ((word >> 10) & 31) as usize;
    let mem_op = (word >> 22) & 3;

    // Advanced SIMD immediate/shift, three-same, or ZIP1/ZIP2. These
    // precisely identified classes write SIMD registers, not x0..x30/SP.
    // UMOV/SMOV/DUP from GPR must *not* be matched by these masks.
    let vec_imm_or_shift = (word & 0x9f00_0400) == 0x0f00_0400;
    let vec_three_same = (word & 0x9f20_0400) == 0x0e20_0400;
    let vec_zip = matches!(word & 0xbf20_fc00, 0x0e00_3800 | 0x0e00_7800);
    if vec_imm_or_shift || vec_three_same || vec_zip {
        stats.opaque_preserved += 1;
        return;
    }

    // FP/SIMD literal loads do not update GPRs or SP.
    if (word & 0x3f00_0000) == 0x1c00_0000 {
        stats.opaque_preserved += 1;
        return;
    }
    // FP/SIMD single-register unsigned-immediate load/store, no writeback.
    if (word & 0x3f00_0000) == 0x3d00_0000 {
        stats.opaque_preserved += 1;
        return;
    }
    // FP/SIMD register-offset and unscaled loads/stores; on pre/post index,
    // the base register (possibly SP) is changed by a signed imm9.
    match word & 0x3f20_0c00 {
        0x3c20_0800 | 0x3c00_0000 => {
            stats.opaque_preserved += 1;
            return;
        }
        0x3c00_0400 | 0x3c00_0c00 => {
            let delta = sext(((word >> 12) & 0x1ff) as u64, 9);
            let before = state.read(rn, true);
            let after = if delta >= 0 {
                df_arith_imm(before, delta as u64, false, true)
            } else {
                df_arith_imm(before, delta.unsigned_abs(), true, true)
            };
            state.write(rn, after, true);
            stats.opaque_writebacks += 1;
            return;
        }
        _ => (),
    }
    // FP/SIMD pair offset, post-index or pre-index; the latter two kill
    // only the base register because their writeback amount is not modeled.
    if (word & 0x3e00_0000) == 0x2c00_0000 {
        if matches!((word >> 23) & 3, 1 | 3) {
            state.write(rn, DfValue::Unknown, true);
            stats.opaque_writebacks += 1;
        } else {
            stats.opaque_preserved += 1;
        }
        return;
    }

    // A64 Advanced SIMD register/immediate data processing. These major
    // opcode families do not write SP or an arbitrary scalar register.
    // SMOV / UMOV are the two supported SIMD-to-GPR copy encodings;
    // their sole scalar destination is Rd. SIMD-to-vector copies and
    // vector ALU operations only change SIMD state (unmodeled here).
    // Do NOT generalize this rule to vector *memory* operations, which
    // are handled separately above and can update an addressing GPR.
    let simd_family = word & 0x1f00_0000;
    if simd_family == 0x0f00_0000 {
        stats.opaque_preserved += 1;
        return;
    }
    if simd_family == 0x0e00_0000 {
        let copy = word & 0x9fe0_fc00;
        if matches!(copy, 0x0e00_2c00 | 0x0e00_3c00) { // SMOV / UMOV
            // The element index field imm5 cannot be zero. Encodings such as
            // 0x0e003c00 are unallocated, NOT a valid UMOV and NOT proof
            // that other scalar registers or SP survive execution.
            // Fail closed rather than treating reserved words as vector-only.
            if ((word >> 16) & 31) == 0 {
                state.invalidate();
                stats.full_invalidations += 1;
                return;
            }
            state.write(rt, DfValue::Unknown, false);
            stats.opaque_destinations += 1;
        } else {
            stats.opaque_preserved += 1;
        }
        return;
    }
    // Scalar FP/SIMD operations: the only possible scalar result is Rd.
    // In particular, FP-to-GPR moves and conversions must not be mistaken
    // for scalar-neutral vector operations. Restrict to these recognized
    // major opcode bytes; unknown families still kill full state below.
    if matches!(word >> 24, 0x1e | 0x5e | 0x7e | 0x9e) {
        state.write(rt, DfValue::Unknown, false);
        stats.opaque_destinations += 1;
        return;
    }

    // GPR single-register load/store (all widths and signed/unsigned loads).
    // Register-offset and unscaled/pre/post/unsigned immediate address modes.
    // A load kills only its destination; a store preserves GPR values.
    let gpr_memory = (word & 0x3f00_0000) == 0x3900_0000 ||
        matches!(word & 0x3f20_0c00,
            0x3800_0000 | 0x3800_0400 | 0x3800_0c00 | 0x3820_0800);
    if gpr_memory {
        if mem_op != 0 {
            state.write(rt, DfValue::Unknown, false);
            stats.opaque_destinations += 1;
        } else {
            stats.opaque_preserved += 1;
        }
        if matches!(word & 0x3f20_0c00, 0x3800_0400 | 0x3800_0c00) {
            state.write(rn, DfValue::Unknown, true);
            stats.opaque_writebacks += 1;
        }
        return;
    }
    // GPR pair loads/stores, including optional base writeback.
    if (word & 0x3e00_0000) == 0x2800_0000 {
        if ((word >> 22) & 1) != 0 {
            state.write(rt, DfValue::Unknown, false);
            state.write(rt2, DfValue::Unknown, false);
            stats.opaque_destinations += 1;
        } else {
            stats.opaque_preserved += 1;
        }
        if matches!((word >> 23) & 3, 1 | 3) {
            state.write(rn, DfValue::Unknown, true);
            stats.opaque_writebacks += 1;
        }
        return;
    }

    // GPR data-processing families: logical/add/sub register, conditional
    // select, one/two/three-source ALU, logical/bitfield/immediate operations.
    // Their result value is unknown, but their possible GPR write is Rd.
    // If Rd encodes 31 and SP-vs-ZR cannot be established, invalidate SP.
    // This loses precision but will not manufacture a false stack address.
    let group = word & 0x1f00_0000;
    if matches!(group, 0x0a00_0000 | 0x0b00_0000 | 0x1a00_0000 |
        0x1b00_0000 | 0x1100_0000 | 0x1200_0000 | 0x1300_0000) {
        state.write(rt, DfValue::Unknown, true);
        stats.opaque_destinations += 1;
        return;
    }

    // Instruction family not verified: unknown effects retain no facts.
    state.invalidate();
    stats.full_invalidations += 1;
}

fn df_execute(state: &DfState, block: &Block, function_start: u64, code: &[u8]) -> (DfState,DfStats) {
    let mut result = state.clone();
    let mut stats = DfStats::default();
    let first = ((block.start - function_start) / 4) as usize;
    let last = ((block.end - function_start) / 4) as usize;
    for idx in first..last {
        let byte = idx * 4;
        if let Some(window) = code.get(byte..byte+4) {
            let word = u32::from_le_bytes(window.try_into().expect("four instruction bytes"));
            df_step(&mut result,word,function_start + (byte as u64),&mut stats);
        } else {
            result.invalidate();
            stats.opaque += 1;
        }
    }
    (result,stats)
}

struct DfSolution {
    before: Vec<Option<DfState>>,
    after: Vec<Option<DfState>>,
    visits: usize,
}
// v0.j: decode machine words once per basic block and reuse them during
// fixed-point iteration. Block membership and instruction semantics are
// unchanged; callers can still use df_execute for detailed diagnostics.
fn df_compile_blocks(graph: &[Block], start: u64, code: &[u8]) -> Result<Vec<Vec<(u32, u64)>>, String> {
    let mut result = Vec::with_capacity(graph.len());
    for block in graph {
        let first = usize::try_from(block.start.checked_sub(start).ok_or("block below function")?)
            .map_err(|_| "offset overflow")?;
        let last = usize::try_from(block.end.checked_sub(start).ok_or("block below function")?)
            .map_err(|_| "offset overflow")?;
        if first % 4 != 0 || last % 4 != 0 || last < first {
            return Err("invalid AArch64 block alignment".into());
        }
        let window = code.get(first..last).ok_or("block outside function bytes")?;
        let mut words = Vec::with_capacity(window.len() / 4);
        for (i, chunk) in window.chunks_exact(4).enumerate() {
            let word = u32::from_le_bytes(chunk.try_into().map_err(|_| "bad instruction word")?);
            let pc = block.start.checked_add(4 * i as u64).ok_or("PC overflow")?;
            words.push((word, pc));
        }
        result.push(words);
    }
    Ok(result)
}

fn df_execute_predecoded(state: &DfState, instructions: &[(u32, u64)]) -> DfState {
    let mut result = state.clone();
    let mut ignored = DfStats::default();
    for &(word, pc) in instructions {
        df_step(&mut result, word, pc, &mut ignored);
    }
    result
}

fn df_solve(graph: &[Block], function_start: u64, bytes: &[u8]) -> Result<DfSolution, String> {
    if graph.is_empty() { return Err("empty CFG".into()); }
    let compiled = df_compile_blocks(graph, function_start, bytes)?;
    let by_address: BTreeMap<u64, usize> = graph.iter().enumerate()
        .map(|(i, b)| (b.start, i)).collect();
    let mut next_blocks = Vec::with_capacity(graph.len());
    for block in graph {
        next_blocks.push(block.successors.iter()
            .filter_map(|target| by_address.get(target).copied()).collect::<Vec<_>>());
    }
    let mut before = vec![None; graph.len()];
    let mut after = vec![None; graph.len()];
    before[0] = Some(DfState::function_entry());
    let mut queue = VecDeque::new();
    let mut queued = vec![false; graph.len()];
    queue.push_back(0_usize);
    queued[0] = true;
    let mut visits = 0;
    while let Some(index) = queue.pop_front() {
        queued[index] = false;
        visits += 1;
        if visits > 100_000 { return Err("data-flow iteration bound exceeded".into()); }
        let Some(entry) = before[index].as_ref() else { continue };
        let exit = df_execute_predecoded(entry, &compiled[index]);
        if after[index].as_ref() == Some(&exit) { continue; }
        after[index] = Some(exit.clone());
        for &next in &next_blocks[index] {
            let joined = match &before[next] {
                Some(previous) => df_join(previous, &exit, graph[next].start),
                None => exit.clone(),
            };
            if before[next].as_ref() != Some(&joined) {
                before[next] = Some(joined);
                if !queued[next] {
                    queued[next] = true;
                    queue.push_back(next);
                }
            }
        }
    }
    Ok(DfSolution { before, after, visits })
}

fn df_display_value(v: DfValue) -> Option<String> {
    match v {
        DfValue::Unknown => None,
        DfValue::Constant(n) => Some(format!("0x{n:x}")),
        DfValue::Argument(index) => Some(format!("arg{index}")),
        DfValue::ArgumentOffset(index,offset) => Some(format!("arg{index}+0x{offset:x}")),
        DfValue::StackOffset(n) => Some(format!("entry_sp{n:+}")),
        DfValue::ImageAddress(n) => Some(format!("image:0x{n:x}")),
        DfValue::Phi{block,..} => Some(format!("phi@0x{block:x}")),
    }
}
fn df_format_state(state: &DfState) -> String {
    let mut known = Vec::new();
    if let Some(delta) = state.sp { known.push(format!("sp=entry_sp{delta:+}")); }
    for (r,value) in state.x.iter().copied().enumerate() {
        if let Some(display) = df_display_value(value) { known.push(format!("x{r}={display}")); }
    }
    if known.len() > 16 {
        let more = known.len() - 16;
        known.truncate(16);
        known.push(format!("+{more} more"));
    }
    format!("[{}]",known.join(", "))
}

/// Fixed-point, conservative GPR facts based on the verified v0.g CFG.
/// No speculative memory values, SIMD semantics, or source-code claims.
pub fn dataflow_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (function, graph) = function_graph(info,address)?;
    let code = info.bytes_for(function);
    let solution = df_solve(&graph,function.address,code)?;
    let mut opaque = 0_usize;
    let mut decoded = 0_usize;
    let mut calls = 0_usize;
    let mut phi = 0_usize;
    let mut preserved = 0_usize;
    let mut destinations = 0_usize;
    let mut writebacks = 0_usize;
    let mut full_kills = 0_usize;
    let mut known_exits = 0_usize;
    let mut out = format!("Epoxite v0.j AArch64 register data-flow (precise effects)\nfunction: {} @ 0x{:x} ({} bytes)\n",
        function.name,function.address,function.size);
    for (index,block) in graph.iter().enumerate() {
        if let Some(state) = &solution.before[index] {
            let (_,stats) = df_execute(state,block,function.address,code);
            opaque += stats.opaque;
            decoded += stats.decoded;
            calls += stats.calls;
            preserved += stats.opaque_preserved;
            destinations += stats.opaque_destinations;
            writebacks += stats.opaque_writebacks;
            full_kills += stats.full_invalidations;
            if let Some(exit) = &solution.after[index] {
                known_exits += exit.x.iter().filter(|v| **v != DfValue::Unknown).count();
                known_exits += usize::from(exit.sp.is_some());
            }
            phi += state.x.iter().filter(|v| matches!(v, DfValue::Phi{block:site,..} if *site==block.start)).count();
        }
    }
    out.push_str(&format!("basic blocks: {} ({} entry-reachable)\nworklist visits: {}\nmodeled instruction words: {}\nopaque instruction words: {} (register effects classified when possible)\ncall instructions: {} (AAPCS64 call-clobber model)\nphi candidates: {} (abstract-value joins, not fully renamed SSA)\n",
        graph.len(),solution.before.iter().filter(|s| s.is_some()).count(),solution.visits,decoded,opaque,calls,phi));
    out.push_str(&format!("opaque, no GPR changes: {}\nopaque, destination-only kills: {}\nopaque, base writebacks: {}\nfull-state invalidations: {}\nknown register/SP facts at block exits: {}\n",
        preserved, destinations, writebacks, full_kills, known_exits));
    out.push_str("SIMD values, memory contents, NZCV predicates, exception edges and indirect jumps are not reconstructed.\nKnown facts require the listed opcode-class assumptions and normal return from calls.\n\n");
    for (index,block) in graph.iter().enumerate() {
        if let (Some(entry),Some(exit)) = (&solution.before[index],&solution.after[index]) {
            let (_,stats) = df_execute(entry,block,function.address,code);
            out.push_str(&format!("0x{:x}..0x{:x}  in {}\n    out {}  opaque={} calls={}\n",
                block.start,block.end,df_format_state(entry),df_format_state(exit),stats.opaque,stats.calls));
        } else {
            out.push_str(&format!("0x{:x}..0x{:x}  UNREACHABLE in direct-branch CFG\n",block.start,block.end));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod dataflow_tests {
    use super::*;

    fn w(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    #[test]
    fn argument_and_sp_math_are_tracked() {
        let mut state=DfState::function_entry();
        let mut stats=DfStats::default();
        df_step(&mut state,0x9100_0400,0x1000,&mut stats); // add x0,x0,#1
        assert_eq!(state.x[0],DfValue::ArgumentOffset(0,1));
        df_step(&mut state,0xd100_83ff,0x1004,&mut stats); // sub sp,sp,#32
        assert_eq!(state.sp,Some(-32));
        df_step(&mut state,0x9100_23e1,0x1008,&mut stats); // add x1,sp,#8
        assert_eq!(state.x[1],DfValue::StackOffset(-24));
    }
    #[test]
    fn known_movz_and_add_constant() {
        let mut state=DfState::function_entry();
        let mut stats=DfStats::default();
        df_step(&mut state,0xd280_0280,0x1000,&mut stats); // mov x0,#20
        df_step(&mut state,0x9100_1c00,0x1004,&mut stats); // add x0,x0,#7
        assert_eq!(state.x[0],DfValue::Constant(27));
        assert_eq!(stats.opaque,0);
    }
    #[test]
    fn join_marks_conflicting_known_values() {
        let code = w(&[
            0xd280_0020, // 1000 mov x0,#1
            0xb400_0061, // 1004 cbz x1,1010
            0xd280_0040, // 1008 mov x0,#2
            0x1400_0002, // 100c b 1014
            0xd280_0060, // 1010 mov x0,#3
            0xd65f_03c0, // 1014 ret
        ]);
        let f=Function{name:"merge".into(),address:0x1000,offset:0,size:code.len()};
        let graph=blocks(&f,&code).unwrap();
        let solution=df_solve(&graph,f.address,&code).unwrap();
        let join=graph.iter().position(|b| b.start==0x1014).unwrap();
        assert_eq!(solution.before[join].as_ref().unwrap().x[0],
            DfValue::Phi{block:0x1014,register:0});
    }
    #[test]
    fn calls_kill_caller_saved_not_preserved_registers() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::Constant(42);
        state.x[0]=DfValue::Constant(3);
        let mut stats=DfStats::default();
        df_step(&mut state,0x9400_0004,0x1000,&mut stats); // bl
        assert_eq!(state.x[0],DfValue::Unknown);
        assert_eq!(state.x[19],DfValue::Constant(42));
        assert_eq!(stats.calls,1);
    }
    #[test]
    fn vector_only_and_unknown_merge_keep_gpr_facts() {
        let mut state=DfState::function_entry();
        let mut stats=DfStats::default();
        df_step(&mut state,0x4f00_e43f,0x1000,&mut stats); // movi v31.16b,#1
        assert_eq!(state.x[0],DfValue::Argument(0));
        assert_eq!(state.sp,Some(0));
        assert_eq!(stats.opaque_preserved,1);
        assert_eq!(df_join_value(DfValue::Unknown,DfValue::Constant(1),0x1000,0),DfValue::Unknown);
    }
    #[test]
    fn fp_store_and_vector_pairs_preserve_sp_and_gprs() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::Constant(99);
        let mut stats=DfStats::default();
        for (i,word) in [0xfd00_57ef,0x6d0b_3bed,0x3d80_03ff,0xfc05_d3ff,
            0xad00_ffff,0x4ef0_8766,0x4e1a_38e2,0x0f08_a7df].iter().enumerate() {
            df_step(&mut state,*word,0x1000+(i as u64)*4,&mut stats);
        }
        assert_eq!(state.sp,Some(0));
        assert_eq!(state.x[19],DfValue::Constant(99));
        assert_eq!(state.x[0],DfValue::Argument(0));
        assert_eq!(stats.full_invalidations,0);
    }
    #[test]
    fn gpr_register_indexed_load_kills_only_destination() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::Constant(77);
        let mut stats=DfStats::default();
        df_step(&mut state,0x3860_6820,0x1000,&mut stats); // ldrb w0,[x1,x0]
        assert_eq!(state.x[0],DfValue::Unknown);
        assert_eq!(state.x[1],DfValue::Argument(1));
        assert_eq!(state.x[19],DfValue::Constant(77));
        assert_eq!(state.sp,Some(0));
        assert_eq!(stats.opaque_destinations,1);
    }
    #[test]
    fn gpr_arithmetic_unknown_result_kills_rd_only() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::Constant(23);
        let mut stats=DfStats::default();
        df_step(&mut state,0x9ba1_7c20,0x1000,&mut stats); // umull x0,w1,w1
        assert_eq!(state.x[0],DfValue::Unknown);
        assert_eq!(state.x[1],DfValue::Argument(1));
        assert_eq!(state.x[19],DfValue::Constant(23));
        assert_eq!(state.sp,Some(0));
    }
    #[test]
    fn vector_load_postindex_updates_only_base() {
        let mut state=DfState::function_entry();
        state.x[4]=DfValue::StackOffset(-192);
        let mut stats=DfStats::default();
        df_step(&mut state,0x3cc1_0487,0x1000,&mut stats); // ldr q7,[x4],#16
        assert_eq!(state.x[4],DfValue::StackOffset(-176));
        assert_eq!(state.sp,Some(0));
        assert_eq!(stats.opaque_writebacks,1);
    }
    #[test]
    fn gpr_writeback_kills_only_base_and_loaded_register() {
        let mut state=DfState::function_entry();
        let mut stats=DfStats::default();
        df_step(&mut state,0xf840_8421,0x1000,&mut stats); // ldr x1,[x1],#8
        assert_eq!(state.x[1],DfValue::Unknown);
        assert_eq!(state.x[2],DfValue::Argument(2));
        assert_eq!(state.sp,Some(0));
    }
    #[test]
    fn vector_gpr_transfer_must_not_be_treated_as_simd_only() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::StackOffset(-192);
        let mut stats=DfStats::default();
        df_step(&mut state,0x0e01_3c00,0x1000,&mut stats); // umov w0,v0.b[0]
        assert_eq!(state.x[0],DfValue::Unknown);
        assert_eq!(state.x[19],DfValue::StackOffset(-192));
        assert_eq!(state.sp,Some(0));
        assert_eq!(stats.full_invalidations,0);
        assert_eq!(stats.opaque_destinations,1);
    }
    #[test]
    fn unallocated_vector_to_gpr_copy_does_not_claim_scalar_preservation() {
        for word in [0x0e00_3c00_u32, 0x0e00_2c00] {
            let mut state = DfState::function_entry();
            state.x[19] = DfValue::StackOffset(-192);
            let mut stats = DfStats::default();
            df_step(&mut state, word, 0x1000, &mut stats);
            assert_eq!(state.sp, None);
            assert_eq!(state.x[19], DfValue::Unknown);
            assert_eq!(stats.full_invalidations, 1);
        }
    }
    #[test]
    fn vector_copy_kills_only_named_gpr_and_not_callee_saved_bystanders() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::StackOffset(-192);
        let mut stats=DfStats::default();
        for (i,w) in [0x4f00_e420_u32, // movi v0.16b,#1
            0x4e01_0c00, // dup v0.16b,w0
            0x4e01_1e60, // ins v0.b[0],w19
            0x4ea1_8400, // add v0.4s,v0.4s,v1.4s
            0x4e03_3841, // zip1 v1.16b,v2.16b,v3.16b
            0x0f08_a483, // sxtl v3.8h,v4.8b
            0x4e23_8c62  // cmtst v2.16b,v3.16b,v3.16b
        ].iter().enumerate() {
            df_step(&mut state,*w,0x1000+(i as u64)*4,&mut stats);
            assert_eq!(state.x[19],DfValue::StackOffset(-192),"SIMD op {i} must preserve x19");
        }
        assert_eq!(state.sp,Some(0));
        // Unlike pure vector operations, SMOV to X19 must invalidate X19.
        df_step(&mut state,0x4e04_2c53,0x1020,&mut stats); // smov x19,v2.s[0]
        assert_eq!(state.x[19],DfValue::Unknown);
        assert_eq!(state.sp,Some(0));
    }
    #[test]
    fn fmov_to_gpr_kills_rd_only_but_unknown_opcode_kills_all() {
        let mut state=DfState::function_entry();
        state.x[19]=DfValue::StackOffset(-192);
        let mut stats=DfStats::default();
        df_step(&mut state,0x9e66_0000,0x1100,&mut stats); // fmov x0,d0
        assert_eq!(state.x[0],DfValue::Unknown);
        assert_eq!(state.x[19],DfValue::StackOffset(-192));
        assert_eq!(state.sp,Some(0));
        df_step(&mut state,0xffff_ffff,0x1104,&mut stats); // unclassified, not a MOV
        assert_eq!(state.x[19],DfValue::Unknown);
        assert_eq!(state.sp,None);
        assert_eq!(stats.full_invalidations,1);
    }
    #[test]
    fn loop_reaches_fixed_point() {
        let code=w(&[
            0xd280_0000, // 1000 mov x0,#0
            0x9100_0400, // 1004 add x0,x0,#1
            0xb5ff_ffc1, // 1008 cbnz x1,1000? back to 0x1000 (offset -8)
            0xd65f_03c0, // 100c ret
        ]);
        let f=Function{name:"loop".into(),address:0x1000,offset:0,size:code.len()};
        let graph=blocks(&f,&code).unwrap();
        let solution=df_solve(&graph,f.address,&code).unwrap();
        assert!(solution.visits < 1000);
    }
    #[test]
    fn optimized_main_prologue_keeps_stack_and_callee_saved_facts() {
        // Actual optimized AArch64 fixture words for the first 0x6c bytes.
        // Tests a GCC NEON-heavy prologue WITHOUT inspecting the function name.
        let code = w(&[
            0x4f00_e43f,0xd103_03ff,0xf000_00e0,0xf947_f400,0x9100_03e4,
            0xa907_7bfd,0x9101_c3fd,0x9100_0be3,0x4f00_041a,0xa908_53f3,
            0x9100_03f3,0xa909_5bf5,0xf900_53f7,0xfd00_57ef,0x6d0b_3bed,
            0xf940_0001,0xf900_37e1,0xd280_0001,0xd280_0041,0x3d80_03ff,
            0xd280_0080,0x3d80_17ff,0x7900_03ff,0xad00_ffff,0xad01_ffff,
            0xfc05_d3ff,0x1400_0006,
        ]);
        let block = Block { start: 0x880, end: 0x8ec,
            ending: Ending::Direct(0x900), successors: vec![0x900],
            calls: 0, simd_candidates: 0 };
        let (after, stats) = df_execute(&DfState::function_entry(), &block, 0x880, &code);
        assert_eq!(after.sp, Some(-192));
        assert_eq!(after.x[19], DfValue::StackOffset(-192));
        assert_eq!(after.x[3], DfValue::StackOffset(-190));
        assert_eq!(after.x[4], DfValue::StackOffset(-192));
        assert_eq!(after.x[1], DfValue::Constant(2));
        assert_eq!(stats.full_invalidations, 0);
    }
}


#[cfg(test)]
mod fast_dataflow_tests {
    use super::*;

    #[test]
    fn predecoded_prologue_matches_original_instruction_walk() {
        let words: [u32; 4] = [0x4f00_e43f, 0xd103_03ff, 0xd280_0041, 0x9100_03f3];
        let code = words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let b = Block { start: 0x880, end: 0x890, ending: Ending::Fallthrough,
            successors: vec![], calls: 0, simd_candidates: 0 };
        let state = DfState::function_entry();
        let (original, _) = df_execute(&state, &b, 0x880, &code);
        let decoded = df_compile_blocks(&[b], 0x880, &code).unwrap();
        let fast = df_execute_predecoded(&state, &decoded[0]);
        assert_eq!(fast, original);
        assert_eq!(fast.sp, Some(-192));
    }

    #[test]
    fn compiled_dataflow_has_same_output_on_repeat_runs() {
        let words: [u32; 5] = [
            0xd280_0000, // mov x0,#0
            0x9100_0400, // add x0,x0,#1
            0xb5ff_ffc1, // cbnz x1,0x1000
            0xd280_0042, // mov x2,#2
            0xd65f_03c0, // ret
        ];
        let code = words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let f = Function { name: "repeat".into(), address: 0x1000, offset: 0, size: code.len() };
        let graph = blocks(&f, &code).unwrap();
        let a = df_solve(&graph, f.address, &code).unwrap();
        let b = df_solve(&graph, f.address, &code).unwrap();
        assert_eq!(a.before, b.before);
        assert_eq!(a.after, b.after);
    }

    #[test]
    fn bad_block_is_rejected_without_panicking() {
        let block = Block { start: 0x2000, end: 0x2004,
            ending: Ending::Return, successors: vec![], calls: 0, simd_candidates: 0 };
        assert!(df_compile_blocks(&[block], 0x1000, &[0; 4]).is_err());
    }
}
