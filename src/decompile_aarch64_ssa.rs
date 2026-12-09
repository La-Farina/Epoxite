// Epoxite v0.j: bounded AArch64 scalar reaching-definition analysis.
// This diagnostic IR identifies possible joins, not source-level SSA or Rust.
// Actual SIMD values, flags, memory aliasing, and indirect flow remain unknown.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SsaDef {
    Entry,
    Instruction(u64),
    Phi(u64),
}

type SsaRegisters = [SsaDef; 32]; // x0..x30 and SP

#[derive(Clone)]
struct SsaCompiledBlock {
    // Last potential write to each register in this block. Constant-size
    // block transfer: fixed-point visits never rescan the instruction stream.
    last: [Option<u64>; 32],
    definitions: usize,
    full_unknowns: usize,
}

fn ssa_join_versions(a: &SsaRegisters, b: &SsaRegisters, block: u64) -> SsaRegisters {
    let mut result = *a;
    for r in 0..32 {
        if a[r] != b[r] {
            result[r] = SsaDef::Phi(block);
        }
    }
    result
}

// Probe *potential GPR writes* through the v0.i conservative effect model.
// A classified unknown instruction writes all 32 scalar slots; no unknown
// register is assumed unchanged. Each instruction is decoded only once per
// block, rather than once on each analysis worklist visit.
fn ssa_register_effects(word: u32, pc: u64) -> (u32, bool) {
    let mut probe = DfState { x: [DfValue::Unknown; 31], sp: Some(-1024) };
    for r in 0..31 {
        probe.x[r] = DfValue::Constant(0x9f87_6543_2100_0000_u64 | r as u64);
    }
    let before = probe.clone();
    let mut stats = DfStats::default();
    df_step(&mut probe, word, pc, &mut stats);
    let mut mask = 0_u32;
    for r in 0..31 {
        if before.x[r] != probe.x[r] { mask |= 1_u32 << r; }
    }
    if before.sp != probe.sp { mask |= 1_u32 << 31; }
    (mask, stats.full_invalidations != 0)
}

fn ssa_compile_blocks(graph: &[Block], start: u64, code: &[u8]) -> Result<Vec<SsaCompiledBlock>, String> {
    let instructions = df_compile_blocks(graph, start, code)?;
    let mut compiled = Vec::with_capacity(graph.len());
    for words in instructions {
        let mut last = [None; 32];
        let mut definitions = 0;
        let mut full_unknowns = 0;
        for (word, pc) in words {
            let (effects, unknown) = ssa_register_effects(word, pc);
            definitions += effects.count_ones() as usize;
            full_unknowns += usize::from(unknown);
            for (r, slot) in last.iter_mut().enumerate() {
                if (effects >> r) & 1 != 0 { *slot = Some(pc); }
            }
        }
        compiled.push(SsaCompiledBlock { last, definitions, full_unknowns });
    }
    Ok(compiled)
}

struct SsaSolution {
    before: Vec<Option<SsaRegisters>>,
    after: Vec<Option<SsaRegisters>>,
    visits: usize,
    definitions: usize,
    full_unknowns: usize,
}

fn ssa_solve(graph: &[Block], start: u64, code: &[u8]) -> Result<SsaSolution, String> {
    if graph.is_empty() { return Err("empty CFG".into()); }
    if graph.len() > 2048 { return Err("SSA block limit exceeded".into()); }
    let compiled = ssa_compile_blocks(graph, start, code)?;
    let by_address: BTreeMap<u64, usize> = graph.iter().enumerate()
        .map(|(i, b)| (b.start, i)).collect();
    let mut next_blocks = Vec::with_capacity(graph.len());
    for block in graph {
        next_blocks.push(block.successors.iter()
            .filter_map(|target| by_address.get(target).copied()).collect::<Vec<_>>());
    }
    let mut before = vec![None; graph.len()];
    let mut after = vec![None; graph.len()];
    before[0] = Some([SsaDef::Entry; 32]);
    let mut queue = VecDeque::new();
    let mut queued = vec![false; graph.len()];
    queue.push_back(0_usize);
    queued[0] = true;
    let mut visits = 0;
    while let Some(index) = queue.pop_front() {
        queued[index] = false;
        visits += 1;
        if visits > 100_000 { return Err("SSA worklist iteration limit exceeded".into()); }
        let Some(mut exit) = before[index] else { continue };
        for (r, at) in compiled[index].last.iter().enumerate() {
            if let Some(pc) = at { exit[r] = SsaDef::Instruction(*pc); }
        }
        if after[index] == Some(exit) { continue; }
        after[index] = Some(exit);
        for &next in &next_blocks[index] {
            let joined = match before[next] {
                Some(previous) => ssa_join_versions(&previous, &exit, graph[next].start),
                None => exit,
            };
            if before[next] != Some(joined) {
                before[next] = Some(joined);
                if !queued[next] {
                    queued[next] = true;
                    queue.push_back(next);
                }
            }
        }
    }
    Ok(SsaSolution {
        before,
        after,
        visits,
        definitions: compiled.iter().map(|b| b.definitions).sum(),
        full_unknowns: compiled.iter().map(|b| b.full_unknowns).sum(),
    })
}

fn ssa_label(r: usize) -> String {
    if r == 31 { "sp".into() } else { format!("x{r}") }
}
fn ssa_version(v: SsaDef) -> String {
    match v {
        SsaDef::Entry => "entry".into(),
        SsaDef::Instruction(pc) => format!("def@0x{pc:x}"),
        SsaDef::Phi(pc) => format!("phi@0x{pc:x}"),
    }
}

/// Diagnostic reaching definitions for AArch64 scalar registers and SP.
/// Does not imply recovered source semantics or full SSA renaming.
#[allow(dead_code)]
pub fn ssa_legacy_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let result = ssa_solve(&graph, function.address, info.bytes_for(function))?;
    let reachable = result.before.iter().filter(|v| v.is_some()).count();
    let phi: usize = result.before.iter().flatten()
        .map(|regs| regs.iter().filter(|v| matches!(v, SsaDef::Phi(_))).count()).sum();
    let phi_blocks: usize = result.before.iter().flatten()
        .filter(|regs| regs.iter().any(|v| matches!(v, SsaDef::Phi(_)))).count();
    let mut out = format!(
        "Epoxite v0.j AArch64 reaching-definition report\nfunction: {} @ 0x{:x} ({} bytes)\n\
         basic blocks: {} ({} entry-reachable)\nworklist visits: {}\nregister definitions: {}\n\
         phi candidates at block entries: {} ({} blocks)\nfull-unknown-effect instructions: {}\n\
         Scalar GPR/SP diagnostic only; not full SSA, SIMD lifting, memory SSA or recovered source.\n",
        function.name, function.address, function.size, graph.len(), reachable,
        result.visits, result.definitions, phi, phi_blocks, result.full_unknowns,
    );
    for (index, block) in graph.iter().enumerate() {
        let Some(entry) = result.before[index] else { continue };
        let joined = entry.iter().enumerate()
            .filter(|(_, v)| matches!(v, SsaDef::Phi(_)))
            .map(|(r, v)| format!("{}={}", ssa_label(r), ssa_version(*v)))
            .collect::<Vec<_>>();
        let other = entry.iter().enumerate()
            .filter(|(_, v)| matches!(v, SsaDef::Instruction(_)))
            .take(6)
            .map(|(r, v)| format!("{}={}", ssa_label(r), ssa_version(*v)))
            .collect::<Vec<_>>();
        let end = result.after[index].unwrap_or(entry);
        let changed = end.iter().zip(entry.iter()).filter(|(a, b)| a != b).count();
        out.push_str(&format!("\n0x{:x}..0x{:x} phi={} exit-changed={}\n",
            block.start, block.end, joined.len(), changed));
        if !joined.is_empty() {
            out.push_str(&format!("    joins: {}\n", joined.iter().take(12).cloned().collect::<Vec<_>>().join(", ")));
            if joined.len() > 12 {
                out.push_str(&format!("    ... {} additional register joins\n", joined.len()-12));
            }
        }
        if !other.is_empty() { out.push_str(&format!("    incoming: {}\n", other.join(", "))); }
    }
    Ok(out)
}

/// A repeatable in-process benchmark (not a v0.i comparison). This measures
/// analysis, not startup, parsing, display rendering, or binary execution.
#[allow(dead_code)]
pub fn benchmark_legacy_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let code = info.bytes_for(function);
    let trials: usize = if code.len() <= 2048 { 200 } else { 40 };
    let _ = df_solve(&graph, function.address, code)?;
    let _ = ssa_solve(&graph, function.address, code)?;
    let start = std::time::Instant::now();
    for _ in 0..trials {
        std::hint::black_box(df_solve(&graph, function.address, std::hint::black_box(code))?);
    }
    let df_ns = start.elapsed().as_nanos() / trials as u128;
    let start = std::time::Instant::now();
    for _ in 0..trials {
        std::hint::black_box(ssa_solve(&graph, function.address, std::hint::black_box(code))?);
    }
    let ssa_ns = start.elapsed().as_nanos() / trials as u128;
    Ok(format!(
        "Epoxite v0.j analysis benchmark (single process)\n\
         function: {} @ 0x{:x}\nblocks: {}\ninstruction words: {}\nrepetitions: {}\n\
         data-flow solve: {:.2} us/run\nSSA solve: {:.2} us/run\n\
         Not a benchmark against v0.i or Ghidra. No source recovery is implied.\n",
        function.name, function.address, graph.len(), code.len()/4, trials,
        df_ns as f64 / 1000.0, ssa_ns as f64 / 1000.0,
    ))
}

#[cfg(test)]
mod ssa_tests {
    use super::*;

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    fn graph_for(words: &[u32]) -> (Function, Vec<Block>, Vec<u8>) {
        let code = bytes(words);
        let function = Function { name: "unknown".into(), address: 0x1000, offset: 0, size: code.len() };
        let graph = blocks(&function, &code).unwrap();
        (function, graph, code)
    }
    #[test]
    fn diamond_has_phi_at_merge() {
        let (function, graph, code) = graph_for(&[
            0xd280_0020, // mov x0,#1
            0xb400_0061, // cbz x1,0x1010
            0xd280_0040, // mov x0,#2
            0x1400_0002, // b 0x1014
            0xd280_0060, // mov x0,#3
            0xd65f_03c0, // ret
        ]);
        let solution = ssa_solve(&graph, function.address, &code).unwrap();
        let site = graph.iter().position(|b| b.start == 0x1014).unwrap();
        assert_eq!(solution.before[site].unwrap()[0], SsaDef::Phi(0x1014));
    }
    #[test]
    fn loop_has_phi_for_loop_carried_register() {
        let (function, graph, code) = graph_for(&[
            0xd280_0001, // mov x1,#0
            0x9100_0421, // add x1,x1,#1
            0xb5ff_ffe0, // cbnz x0,0x1004
            0xd65f_03c0, // ret
        ]);
        let solution = ssa_solve(&graph, function.address, &code).unwrap();
        let site = graph.iter().position(|b| b.start == 0x1004).unwrap();
        assert_eq!(solution.before[site].unwrap()[1], SsaDef::Phi(0x1004));
        assert!(solution.visits < 1000);
    }
    #[test]
    fn calls_kill_caller_saved_but_not_callee_saved_or_sp() {
        let (mask, full) = ssa_register_effects(0x9400_0001, 0x1000);
        assert!(!full);
        assert!((0..19).all(|r| (mask & (1_u32 << r)) != 0));
        assert_ne!(mask & (1_u32 << 30), 0);
        assert_eq!(mask & (1_u32 << 19), 0);
        assert_eq!(mask & (1_u32 << 31), 0);
    }
    #[test]
    fn pure_simd_does_not_define_integer_registers() {
        let (mask, full) = ssa_register_effects(0x4f00_e43f, 0x1000); // movi v31.16b,#1
        assert_eq!(mask, 0);
        assert!(!full);
    }
    #[test]
    fn uncertain_gpr_vector_transfer_is_full_unknown() {
        let (mask, full) = ssa_register_effects(0x0e00_3c00, 0x1000);
        assert!(full);
        assert_eq!(mask, u32::MAX);
    }
    #[test]
    fn stack_adjustment_defines_sp() {
        let (mask, full) = ssa_register_effects(0xd103_03ff, 0x880);
        assert!(!full);
        assert_eq!(mask, 1_u32 << 31);
    }
    #[test]
    fn phi_join_stabilizes_on_cycles() {
        let mut incoming = [SsaDef::Entry; 32];
        incoming[1] = SsaDef::Instruction(0x1018);
        let joined = ssa_join_versions(&[SsaDef::Entry; 32], &incoming, 0x1008);
        assert_eq!(joined[1], SsaDef::Phi(0x1008));
        assert_eq!(ssa_join_versions(&joined, &incoming, 0x1008), joined);
    }
    #[test]
    fn block_transfer_keeps_only_last_write_for_each_register() {
        let (function, graph, code) = graph_for(&[
            0xd280_0020, // mov x0,#1
            0xd280_0040, // mov x0,#2
            0xd65f_03c0, // ret
        ]);
        let compiled = ssa_compile_blocks(&graph, function.address, &code).unwrap();
        assert_eq!(compiled[0].last[0], Some(0x1004));
        assert!(compiled[0].definitions >= 2);
    }
    #[test]
    fn recompiling_same_function_is_deterministic() {
        let (function, graph, code) = graph_for(&[
            0xd280_0020, 0xb400_0061, 0xd280_0040,
            0x1400_0002, 0xd280_0060, 0xd65f_03c0,
        ]);
        let a = ssa_solve(&graph, function.address, &code).unwrap();
        let b = ssa_solve(&graph, function.address, &code).unwrap();
        assert_eq!(a.before, b.before);
        assert_eq!(a.after, b.after);
    }
}

