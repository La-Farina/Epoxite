// Epoxite v0.k: prepared scalar reaching definitions, live-use filtering and
// verified stack-access footprints. This is diagnostic information, NOT
// memory SSA, complete NEON semantics, or a runnable Rust reconstruction.
// Included inside decompile_aarch64_flow.rs after dataflow and legacy SSA.

#[derive(Clone)]
struct KBlock {
    last: [Option<u64>; 32],
    defs: u32,
    observed_use: u32,
    possible_use: u32,
    definitions: usize,
    uncertain_reads: usize,
}

struct KPrepared {
    nodes: Vec<KBlock>,
    next: Vec<Vec<usize>>,
    previous: Vec<Vec<usize>>,
    start_addresses: Vec<u64>,
    definitions: usize,
    uncertain_reads: usize,
}

fn k_mask(reg: usize) -> u32 { 1_u32 << reg }

// The first mask contains demonstrated scalar reads from supported instruction
// forms; the second is conservative and includes ALL scalar registers whenever
// the instruction is not recognized. It is never safe to call an unknown read
// 'dead' merely because the opcode decoder lacks that instruction.
fn k_reads(word: u32) -> (u32, u32) {
    let rt = (word & 31) as usize;
    let rn = ((word >> 5) & 31) as usize;
    let rm = ((word >> 16) & 31) as usize;
    let supported = |mask| (mask, mask);
    // Unconditional and conditional branches do not read scalar registers.
    if word & 0xfc00_0000 == 0x1400_0000 ||
       word & 0xff00_0010 == 0x5400_0000 { return supported(0); }
    if word & 0x7e00_0000 == 0x3400_0000 ||
       word & 0x7e00_0000 == 0x3600_0000 { return supported(k_mask(rt)); }
    if word & 0xffff_fc1f == 0xd65f_0000 ||
       word & 0xffff_fc1f == 0xd61f_0000 { return supported(k_mask(rn)); }
    if is_call(word) {
        // AAPCS64: the first eight GPRs may contain arguments. Additional
        // stack arguments and indirect call targets are not source-inferred.
        let mut mask = 0xff_u32;
        if word & 0xffff_fc1f == 0xd63f_0000 { mask |= k_mask(rn); }
        return supported(mask);
    }
    if word == 0xd503_201f || word == 0xd503_245f { return supported(0); }
    let mov_family = word & 0x7f80_0000;
    if matches!(mov_family, 0x5280_0000 | 0x1280_0000) { return supported(0); }
    if mov_family == 0x7280_0000 { return supported(k_mask(rt)); } // MOVK
    if matches!(word & 0x7f00_0000, 0x1100_0000 | 0x5100_0000) {
        return supported(k_mask(rn));
    }
    if word & 0xffe0_ffe0 == 0xaa00_03e0 ||
       word & 0xffe0_ffe0 == 0x2a00_03e0 { return supported(k_mask(rm)); }
    if matches!(word & 0x9f00_0000, 0x1000_0000 | 0x9000_0000) {
        return supported(0); // ADR and ADRP
    }
    let class = word & 0xffc0_0000;
    if matches!(class, 0xf940_0000 | 0xb940_0000 | 0x7940_0000 |
        0x3940_0000 | 0x3dc0_0000 | 0xfd40_0000 | 0xbd40_0000) {
        return supported(k_mask(rn));
    }
    if matches!(class, 0xf900_0000 | 0xb900_0000 | 0x7900_0000 |
        0x3900_0000) { return supported(k_mask(rn) | k_mask(rt)); }
    // Scalar registers are not read from the stored SIMD register, but the
    // memory base is a scalar address register (possibly SP).
    if matches!(class, 0x3d80_0000 | 0xfd00_0000 | 0xbd00_0000) {
        return supported(k_mask(rn));
    }
    if matches!(class, 0xa900_0000 | 0x2900_0000) {
        return supported(k_mask(rn) | k_mask(rt) | k_mask(((word >> 10) & 31) as usize));
    }
    if matches!(class, 0xa940_0000 | 0x2940_0000 | 0xad00_0000 |
        0xad40_0000 | 0x2d00_0000 | 0x2d40_0000) {
        return supported(k_mask(rn));
    }
    if word & 0x7f00_001f == 0x7100_001f { return supported(k_mask(rn)); }
    if word & 0x7f20_001f == 0x6b00_001f {
        return supported(k_mask(rn) | k_mask(rm));
    }
    // A conservative upper bound for unsupported opcodes, including SIMD
    // transfers whose scalar source/destination is not decoded here.
    (0, u32::MAX)
}

fn k_prepare(graph: &[Block], start: u64, code: &[u8]) -> Result<KPrepared, String> {
    if graph.is_empty() || graph.len() > 2048 { return Err("invalid CFG size".into()); }
    let words = df_compile_blocks(graph, start, code)?;
    let by_address: BTreeMap<u64, usize> = graph.iter().enumerate()
        .map(|(i, b)| (b.start, i)).collect();
    let mut next = vec![Vec::new(); graph.len()];
    let mut previous = vec![Vec::new(); graph.len()];
    let mut nodes = Vec::with_capacity(graph.len());
    let mut definitions = 0_usize;
    let mut uncertain_reads = 0_usize;
    for (i, block) in graph.iter().enumerate() {
        for &addr in &block.successors {
            if let Some(&j) = by_address.get(&addr) {
                if !next[i].contains(&j) { next[i].push(j); }
                if !previous[j].contains(&i) { previous[j].push(i); }
            }
        }
        let mut node = KBlock {
            last: [None; 32], defs: 0, observed_use: 0, possible_use: 0,
            definitions: 0, uncertain_reads: 0,
        };
        let mut defined_before = 0_u32;
        for &(word, pc) in &words[i] {
            let (written, _) = ssa_register_effects(word, pc);
            let (observed, possible) = k_reads(word);
            node.observed_use |= observed & !defined_before;
            node.possible_use |= possible & !defined_before;
            node.uncertain_reads += usize::from(observed != possible);
            node.definitions += written.count_ones() as usize;
            node.defs |= written;
            defined_before |= written;
            for (r, last) in node.last.iter_mut().enumerate() {
                if written & k_mask(r) != 0 { *last = Some(pc); }
            }
        }
        definitions += node.definitions;
        uncertain_reads += node.uncertain_reads;
        nodes.push(node);
    }
    Ok(KPrepared { nodes, next, previous,
        start_addresses: graph.iter().map(|b| b.start).collect(),
        definitions, uncertain_reads })
}

fn k_solve(prepared: &KPrepared) -> Result<SsaSolution, String> {
    let n = prepared.nodes.len();
    let mut before = vec![None; n];
    let mut after = vec![None; n];
    before[0] = Some([SsaDef::Entry; 32]);
    let mut queue = VecDeque::new();
    let mut queued = vec![false; n];
    queue.push_back(0_usize);
    queued[0] = true;
    let mut visits = 0_usize;
    while let Some(i) = queue.pop_front() {
        queued[i] = false;
        visits += 1;
        if visits > 100_000 { return Err("prepared SSA iteration bound exceeded".into()); }
        let Some(mut exit) = before[i] else { continue };
        for (r, at) in prepared.nodes[i].last.iter().enumerate() {
            if let Some(pc) = at { exit[r] = SsaDef::Instruction(*pc); }
        }
        if after[i] == Some(exit) { continue; }
        after[i] = Some(exit);
        for &j in &prepared.next[i] {
            let joined = match before[j] {
                Some(previous) => ssa_join_versions(&previous, &exit, prepared.start_addresses[j]),
                None => exit,
            };
            if before[j] != Some(joined) {
                before[j] = Some(joined);
                if !queued[j] { queued[j] = true; queue.push_back(j); }
            }
        }
    }
    Ok(SsaSolution { before, after, visits,
        definitions: prepared.definitions, full_unknowns: 0 })
}

fn k_liveness(prepared: &KPrepared, observed_only: bool) -> (Vec<u32>, Vec<u32>) {
    let n = prepared.nodes.len();
    let mut entry = vec![0_u32; n];
    let mut exit = vec![0_u32; n];
    // Monotone bitvector fixed point; convergence requires at most 32*N
    // new bits, regardless of the graph's loops and irreducible regions.
    let mut rounds = 0_usize;
    loop {
        let mut changed = false;
        for i in (0..n).rev() {
            let mut out = 0_u32;
            for &j in &prepared.next[i] { out |= entry[j]; }
            let uses = if observed_only { prepared.nodes[i].observed_use }
                       else { prepared.nodes[i].possible_use };
            let incoming = uses | (out & !prepared.nodes[i].defs);
            if out != exit[i] || incoming != entry[i] {
                exit[i] = out;
                entry[i] = incoming;
                changed = true;
            }
        }
        rounds += 1;
        if !changed || rounds > (n * 32 + 1) { break; }
    }
    (entry, exit)
}

#[derive(Default)]
struct KCounts { raw: usize, local: usize, observed: usize, possible: usize }

fn k_count_phis(prepared: &KPrepared, solution: &SsaSolution,
                observed_live: &[u32], possible_live: &[u32]) -> KCounts {
    let mut count = KCounts::default();
    for (i, registers) in solution.before.iter().enumerate() {
        let Some(regs) = registers else { continue };
        for (r, &v) in regs.iter().enumerate() {
            if !matches!(v, SsaDef::Phi(_)) { continue; }
            count.raw += 1;
            if prepared.previous[i].len() < 2 ||
               v != SsaDef::Phi(prepared.start_addresses[i]) { continue; }
            count.local += 1;
            if observed_live[i] & k_mask(r) != 0 { count.observed += 1; }
            if possible_live[i] & k_mask(r) != 0 { count.possible += 1; }
        }
    }
    count
}

/// Live-use-filtered scalar merge report. The 'observed' count uses only
/// recognized scalar reads. The 'possible' count conservatively treats every
/// unrecognized instruction as potentially reading all 32 scalar registers.
pub fn ssa_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let prepared = k_prepare(&graph, function.address, info.bytes_for(function))?;
    let result = k_solve(&prepared)?;
    let (observed, _) = k_liveness(&prepared, true);
    let (possible, _) = k_liveness(&prepared, false);
    let counts = k_count_phis(&prepared, &result, &observed, &possible);
    let mut output = format!(
        "Epoxite v0.k AArch64 pruned SSA diagnostics\nfunction: {} @ 0x{:x} ({} bytes)\n\
         basic blocks: {} ({} entry-reachable)\nregister definitions: {}\n\
         raw reaching-definition phi entries: {}\nlocal join sites: {}\n\
         observed-live phi sites: {}\npossibly-live phi sites: {}\n\
         scalar-read instruction effects unresolved: {}\nprepared solver visits: {}\n\
         These are candidate scalar merges, NOT fully renamed SSA; observed-live is a lower\n\
         bound and possibly-live is conservative under unsupported instruction reads.\n\
         Memory, vector semantics, indirect control flow, and source types remain unknown.\n",
        function.name, function.address, function.size, graph.len(),
        result.before.iter().filter(|v| v.is_some()).count(), prepared.definitions,
        counts.raw, counts.local, counts.observed, counts.possible,
        prepared.uncertain_reads, result.visits,
    );
    for (i, block) in graph.iter().enumerate() {
        let Some(regs) = result.before[i] else { continue; };
        if prepared.previous[i].len() < 2 { continue; }
        let mut active = Vec::new();
        let mut uncertain = 0;
        for (r, &value) in regs.iter().enumerate() {
            if value != SsaDef::Phi(block.start) { continue; }
            if observed[i] & k_mask(r) != 0 {
                active.push(ssa_label(r));
            } else if possible[i] & k_mask(r) != 0 {
                uncertain += 1;
            }
        }
        if !active.is_empty() || uncertain > 0 {
            output.push_str(&format!(
                "0x{:x}  incoming={} observed-live={} uncertain-live={}\n",
                block.start, prepared.previous[i].len(), active.join(","), uncertain,
            ));
        }
    }
    Ok(output)
}

#[derive(Default)]
struct KStackSlot { reads: usize, writes: usize, widths: BTreeSet<usize> }

// Fixed-width, unsigned-offset scalar and SIMD loads/stores, and offset-form
// register pairs. Unknown addressing modes are deliberately not inferred.
fn k_memory(word: u32) -> Option<(usize, i64, usize, bool, usize)> {
    let base = ((word >> 5) & 31) as usize;
    let class = word & 0xffc0_0000;
    let scalar = match class {
        0xf940_0000 => Some((8, false)), 0xf900_0000 => Some((8, true)),
        0xb940_0000 => Some((4, false)), 0xb900_0000 => Some((4, true)),
        0x7940_0000 => Some((2, false)), 0x7900_0000 => Some((2, true)),
        0x3940_0000 => Some((1, false)), 0x3900_0000 => Some((1, true)),
        0x3dc0_0000 => Some((16, false)), 0x3d80_0000 => Some((16, true)),
        0xfd40_0000 => Some((8, false)), 0xfd00_0000 => Some((8, true)),
        0xbd40_0000 => Some((4, false)), 0xbd00_0000 => Some((4, true)),
        _ => None,
    };
    if let Some((bytes, store)) = scalar {
        let offset = (((word >> 10) & 0xfff) as i64) * bytes as i64;
        return Some((base, offset, bytes, store, 1));
    }
    let pair = match class {
        0xa900_0000 => Some((8, true)), 0xa940_0000 => Some((8, false)),
        0x2900_0000 => Some((4, true)), 0x2940_0000 => Some((4, false)),
        0xad00_0000 => Some((16, true)), 0xad40_0000 => Some((16, false)),
        0x2d00_0000 => Some((8, true)), 0x2d40_0000 => Some((8, false)),
        _ => None,
    };
    pair.map(|(bytes, store)| {
        let immediate = sext(((word >> 15) & 0x7f) as u64, 7);
        (base, immediate * bytes as i64, bytes, store, 2)
    })
}

fn k_stack_accesses(graph: &[Block], function_start: u64, code: &[u8])
    -> Result<(BTreeMap<i64, KStackSlot>, usize), String> {
    let solution = df_solve(graph, function_start, code)?;
    let words = df_compile_blocks(graph, function_start, code)?;
    let mut slots: BTreeMap<i64, KStackSlot> = BTreeMap::new();
    let mut unresolved = 0_usize;
    for (i, block_words) in words.iter().enumerate() {
        let Some(mut state) = solution.before[i].clone() else { continue; };
        for &(word, pc) in block_words {
            if let Some((base, displacement, bytes, store, count)) = k_memory(word) {
                let base_value = state.read(base, true);
                if let DfValue::StackOffset(offset) = base_value {
                    if let Some(first) = offset.checked_add(displacement) {
                        for n in 0..count {
                            if let Some(at) = first.checked_add((n * bytes) as i64) {
                                if (-65_536..=65_536).contains(&at) {
                                    let slot = slots.entry(at).or_default();
                                    slot.widths.insert(bytes);
                                    if store { slot.writes += 1; } else { slot.reads += 1; }
                                    continue;
                                }
                            }
                            unresolved += 1;
                        }
                    } else { unresolved += count; }
                } else { unresolved += count; }
            }
            // Advance the same register model that produced the block entry.
            let mut ignored = DfStats::default();
            df_step(&mut state, word, pc, &mut ignored);
        }
    }
    Ok((slots, unresolved))
}

/// A stack *access* footprint. Multiple widths or overlapping offsets do not
/// imply distinct variables; values and aliasing are not reconstructed.
pub fn stack_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let (slots, unresolved) = k_stack_accesses(&graph, function.address, info.bytes_for(function))?;
    let mut report = format!(
        "Epoxite v0.k verified stack-access footprint\nfunction: {} @ 0x{:x} ({} bytes)\n\
         verified fixed-offset locations: {}\nfixed-offset accesses with unresolved base: {}\n\
         Offsets are relative to entry SP (before prologue); overlapping\n\
         accesses may refer to one object. No memory values, aliases, or SIMD\n\
         computations are inferred. Only supported offset addressing is listed.\n\n",
        function.name, function.address, function.size, slots.len(), unresolved,
    );
    for (offset, access) in slots.iter().take(100) {
        let widths = access.widths.iter().map(|w| format!("{}B", w))
            .collect::<Vec<_>>().join(",");
        report.push_str(&format!(
            "entry_sp{offset:+}  read={} write={} width={}\n",
            access.reads, access.writes, widths,
        ));
    }
    if slots.len() > 100 { report.push_str("... further offsets omitted\n"); }
    Ok(report)
}

/// Separately reports cold and prepared scalar analysis timings. Prepared
/// solves deliberately exclude one-time decoding/CFG construction; unlike
/// Ghidra these measurements do not include full decompilation.
pub fn benchmark_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let code = info.bytes_for(function);
    let n = if code.len() <= 2048 { 200 } else { 40 };
    let start = std::time::Instant::now();
    let prepared = k_prepare(&graph, function.address, code)?;
    let prepare_ns = start.elapsed().as_nanos();
    let old = ssa_solve(&graph, function.address, code)?;
    let new = k_solve(&prepared)?;
    if old.before != new.before || old.after != new.after {
        return Err("prepared SSA solver disagrees with v0.j solver".into());
    }
    let start = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(df_solve(&graph, function.address, std::hint::black_box(code))?);
    }
    let df_ns = start.elapsed().as_nanos() / n as u128;
    let start = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(ssa_solve(&graph, function.address, std::hint::black_box(code))?);
    }
    let cold_ns = start.elapsed().as_nanos() / n as u128;
    let start = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(k_solve(&prepared)?);
    }
    let warm_ns = start.elapsed().as_nanos() / n as u128;
    let gain = if warm_ns == 0 { 0.0 } else { cold_ns as f64 / warm_ns as f64 };
    Ok(format!(
        "Epoxite v0.k analysis benchmark (single process)\nfunction: {} @ 0x{:x}\n\
         blocks: {}\ninstruction words: {}\nrepetitions: {}\n\
         data-flow cold: {:.2} us/run\nSSA cold (v0.j equivalent): {:.2} us/run\n\
         SSA prepared solve: {:.2} us/run\nSSA preparation once: {:.2} us\n\
         prepared/cold SSA ratio: {:.2}x (work differs: decoding cached)\n\
         Timings exclude loading, CFG construction, display, and Rust codegen.\n\
         Prepared timing is repeat-analysis throughput, not complete decompilation.\n",
        function.name, function.address, graph.len(), code.len()/4, n,
        df_ns as f64 / 1000.0, cold_ns as f64 / 1000.0,
        warm_ns as f64 / 1000.0, prepare_ns as f64 / 1000.0, gain,
    ))
}

#[cfg(test)]
mod precision_tests {
    use super::*;

    fn fixture(words: &[u32]) -> (Function, Vec<Block>, Vec<u8>) {
        let bytes = words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let f = Function { name: "k_test".into(), address: 0x1000,
            offset: 0, size: bytes.len() };
        let graph = blocks(&f, &bytes).unwrap();
        (f, graph, bytes)
    }

    #[test]
    fn cached_ssa_matches_legacy_in_diamond() {
        let (f, g, code) = fixture(&[
            0xd280_0020, 0xb400_0061, 0xd280_0040, 0x1400_0002,
            0xd280_0060, 0xd65f_03c0,
        ]);
        let old = ssa_solve(&g, f.address, &code).unwrap();
        let new = k_solve(&k_prepare(&g, f.address, &code).unwrap()).unwrap();
        assert_eq!(old.before, new.before);
        assert_eq!(old.after, new.after);
    }

    #[test]
    fn dead_phi_is_filtered_from_observed_liveness() {
        let (f, g, code) = fixture(&[
            0xd280_0020, 0xb400_0061, 0xd280_0040, 0x1400_0002,
            0xd280_0060, 0xd65f_03c0,
        ]);
        let prepared = k_prepare(&g, f.address, &code).unwrap();
        let sol = k_solve(&prepared).unwrap();
        let (observed, _) = k_liveness(&prepared, true);
        let (possible, _) = k_liveness(&prepared, false);
        let counts = k_count_phis(&prepared, &sol, &observed, &possible);
        assert!(counts.local >= 1);
        assert_eq!(counts.observed, 0);
    }

    #[test]
    fn used_phi_is_retained_and_loop_carried_value_is_live() {
        let (f, g, code) = fixture(&[
            0xd280_0020, 0xb400_0061, 0xd280_0040, 0x1400_0002,
            0xd280_0060, 0x9100_0402, 0xd65f_03c0,
        ]);
        let prepared = k_prepare(&g, f.address, &code).unwrap();
        let sol = k_solve(&prepared).unwrap();
        let (live, _) = k_liveness(&prepared, true);
        let (may, _) = k_liveness(&prepared, false);
        let counts = k_count_phis(&prepared, &sol, &live, &may);
        assert!(counts.observed >= 1);
        let (f, g, code) = fixture(&[
            0xd280_0001, 0x9100_0421, 0xb5ff_ffe0, 0xd65f_03c0,
        ]);
        let prepared = k_prepare(&g, f.address, &code).unwrap();
        let sol = k_solve(&prepared).unwrap();
        let (live, _) = k_liveness(&prepared, true);
        let (may, _) = k_liveness(&prepared, false);
        let counts = k_count_phis(&prepared, &sol, &live, &may);
        assert!(counts.observed >= 1);
    }

    #[test]
    fn unknown_read_remains_conservative() {
        let (observed, may) = k_reads(0xffff_ffff);
        assert_eq!(observed, 0);
        assert_eq!(may, u32::MAX);
    }

    #[test]
    fn known_stack_load_store_are_counted() {
        let (f, g, code) = fixture(&[
            0xd100_83ff, // sub sp,sp,#32
            0xf900_07e0, // str x0,[sp,#8]
            0xf940_07e1, // ldr x1,[sp,#8]
            0x9100_83ff, // add sp,sp,#32
            0xd65f_03c0, // ret
        ]);
        let (slots, unresolved) = k_stack_accesses(&g, f.address, &code).unwrap();
        let slot = slots.get(&-24).unwrap();
        assert_eq!(slot.reads, 1);
        assert_eq!(slot.writes, 1);
        assert!(slot.widths.contains(&8));
        assert_eq!(unresolved, 0);
    }

    #[test]
    fn vector_load_store_footprints_keep_width() {
        // str q31,[sp,#0] and ldr q31,[sp,#0], no SIMD values inferred.
        assert_eq!(k_memory(0x3d80_03ff), Some((31, 0, 16, true, 1)));
        assert_eq!(k_memory(0x3dc0_03ff), Some((31, 0, 16, false, 1)));
    }
}
