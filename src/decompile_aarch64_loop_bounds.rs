// Epoxite v0.r: independent, path-checked loop-index certificates.
// A certificate describes an unsigned index operand at a specific instruction.
// It does not establish a Rust allocation, an array object, or alias freedom.
// In particular, frame containment must never be treated as object bounds.

#[derive(Clone, Debug)]
struct RLoopCertificate {
    pc: u64,
    header: u64,
    register: usize,
    index: QInterval,
    frame: Option<(i64, i64)>,
}

// Derive a bounded unsigned index operand from the edge's own condition.
// For CMP Wn, the certificate is valid only for a memory access that
// explicitly zero/sign-extends Wn; Xn might have unconstrained upper bits.
fn r_guarded_edge(block: &Block, words: &[(u32, u64)],
                  destination: u64, register: usize, extension: u8) -> Option<QInterval> {
    if block.successors.len() != 2 || !block.successors.contains(&destination) ||
       words.len() < 2 { return None; }
    let (branch, _) = *words.last()?;
    if branch & 0xff00_0010 != 0x5400_0000 { return None; }
    let comparison = q_compare(words[words.len()-2].0, &QState::entry())?;
    if comparison.reg != register { return None; }
    if comparison.is32 && !matches!(extension, 2 | 6) { return None; }
    let taken = block.successors[0] == destination;
    let condition = ((branch & 15) as u8) ^ u8::from(!taken);
    // These are convex, finite-upper-bound conditions. Never claim that a
    // signed branch or a != test establishes an unsigned upper bound.
    if !matches!(condition, 0 | 3 | 9) { return None; }
    let mut before = QState::entry();
    if comparison.is32 {
        before.write(register, Some(QInterval {lo: 0, hi: u32::MAX as u64}));
    }
    let refined = q_condition(&before, register, comparison.immediate,
                              comparison.is32, condition)?;
    refined.read(register)
}

fn r_extension_limit(option: u8) -> Option<u64> {
    match option {
        2 => Some(u32::MAX as u64),
        3 | 7 => Some(i64::MAX as u64),
        6 => Some(i32::MAX as u64),
        _ => None,
    }
}

// Establish an incoming bound on every reachable edge into the loop header.
// Preheaders may supply a known value. Backedges must actually test the
// index in the branch leading back to the header; a liveness guess or a
// widened SSA phi is not enough.
fn r_header_range(graph: &[Block], instructions: &[Vec<(u32, u64)>],
                  bounds: &QSolution, natural: &NaturalLoop,
                  register: usize, extension: u8) -> Option<QInterval> {
    let limit = r_extension_limit(extension)?;
    let mut answer: Option<QInterval> = None;
    let mut backedges = 0usize;
    let mut initial_edges = 0usize;
    for (i, block) in graph.iter().enumerate() {
        if !block.successors.contains(&natural.header) || bounds.before[i].is_none() {
            continue;
        }
        let is_backedge = natural.members.contains(&block.start);
        let guarded = r_guarded_edge(block, &instructions[i], natural.header,
                                     register, extension);
        let candidate = if is_backedge {
            backedges += 1;
            guarded?
        } else {
            initial_edges += 1;
            if let Some(range) = guarded {
                range
            } else {
                let mut out = bounds.before[i].clone()?;
                for &(word, pc) in &instructions[i] { q_step(&mut out, word, pc); }
                out.read(register)?
            }
        };
        if candidate.hi > limit { return None; }
        answer = Some(match answer {
            None => candidate,
            Some(known) => QInterval {lo: known.lo.min(candidate.lo),
                                      hi: known.hi.max(candidate.hi)},
        });
    }
    // A loop with no proven entry, or no proven returning edge, cannot
    // establish a range for its header in this analysis.
    if initial_edges == 0 || backedges == 0 { return None; }
    answer
}

fn r_header_dominates(graph: &[Block], header: u64, target: u64) -> bool {
    let Some(entry) = graph.first().map(|b| b.start) else { return false; };
    if entry == header { return true; }
    if entry == target { return false; }
    // If target is still reachable after removing all edges into header,
    // execution can reach it without passing through our certified header.
    let mut visited = BTreeSet::new();
    let mut pending = VecDeque::from([entry]);
    let lookup = graph.iter().map(|b| (b.start, b)).collect::<BTreeMap<_, _>>();
    while let Some(at) = pending.pop_front() {
        if at == header || !visited.insert(at) { continue; }
        if at == target { return false; }
        if let Some(block) = lookup.get(&at) {
            for &next in &block.successors {
                if next != header { pending.push_back(next); }
            }
        }
    }
    true
}

// A guard at the header can remain valid until the target only if *every*
// path preserves the index register. Explore cycles too: an instruction
// after the target could clobber the register before the next visit to it.
// Reentering the header resets the fact because every incoming edge was
// independently certified by r_header_range.
fn r_all_paths_preserve(graph: &[Block], words: &[Vec<(u32, u64)>],
                         header: u64, target: u64, access_pc: u64,
                         register: usize) -> bool {
    let by_address = graph.iter().enumerate().map(|(i,b)| (b.start, i))
        .collect::<BTreeMap<_, _>>();
    let Some(&first) = by_address.get(&header) else { return false; };
    let Some(&target_index) = by_address.get(&target) else { return false; };
    let mut work = VecDeque::from([(first, false)]);
    let mut visited = BTreeSet::new();
    let mut found = false;
    while let Some((at, was_clobbered)) = work.pop_front() {
        let mut clobbered = if at == first { false } else { was_clobbered };
        if !visited.insert((at, clobbered)) { continue; }
        for &(word, pc) in &words[at] {
            if at == target_index && pc == access_pc {
                found = true;
                if clobbered { return false; }
            }
            let effects = ssa_register_effects(word, pc).0;
            if effects & (1_u32 << register) != 0 { clobbered = true; }
        }
        for &next in &graph[at].successors {
            if let Some(&id) = by_address.get(&next) {
                work.push_back((id, clobbered));
            }
        }
    }
    found
}

fn r_certificates(graph: &[Block], start: u64, code: &[u8])
    -> Result<Vec<RLoopCertificate>, String> {
    if graph.is_empty() || graph.len() > 2048 { return Err("invalid loop CFG".into()); }
    let instructions = df_compile_blocks(graph, start, code)?;
    let bounds = q_solve(graph, start, code)?;
    let pointers = p_solve(graph, start, code)?;
    let visible = reachable(graph);
    // Computed jumps can reach blocks not represented by direct CFG edges.
    // We cannot certify dominance in their presence.
    if graph.iter().any(|b| visible.contains(&b.start) &&
                          matches!(b.ending, Ending::Indirect)) {
        return Ok(Vec::new());
    }
    let loops = natural_loops(graph, &visible);
    let mut found = Vec::new();
    for (bi, block_words) in instructions.iter().enumerate() {
        let (Some(mut value), Some(mut pointer)) =
            (bounds.before[bi].clone(), pointers.before[bi].clone()) else { continue; };
        for &(word, pc) in block_words {
            if let Some(access) = x_access(word) {
                if let Some((register, extension, _)) = access.index {
                    // The existing interval engine gets first priority.
                    // A certificate is helpful when widening erased a
                    // genuinely proven loop constraint.
                    if q_frame_range(&pointer, &value, access).is_none() {
                        for lp in &loops {
                            if !lp.members.contains(&graph[bi].start) ||
                               !r_header_dominates(graph, lp.header, graph[bi].start) {
                                continue;
                            }
                            let Some(range) = r_header_range(graph, &instructions, &bounds,
                                                             lp, register, extension) else {
                                continue;
                            };
                            if !r_all_paths_preserve(graph, &instructions, lp.header,
                                                     graph[bi].start, pc, register) {
                                continue;
                            }
                            let mut index_only = QState::entry();
                            index_only.write(register, Some(range));
                            let Some(index) = q_index(&index_only, access) else { continue; };
                            let frame = q_frame_range(&pointer, &index_only, access);
                            found.push(RLoopCertificate { pc, header: lp.header,
                                register, index, frame });
                            break;
                        }
                    }
                }
            }
            q_step(&mut value, word, pc);
            let (writes, full_unknown) = ssa_register_effects(word, pc);
            p_step(&mut pointer, PInstruction {word, pc, writes, full_unknown});
        }
    }
    Ok(found)
}

pub fn loop_bounds_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (function, graph) = function_graph(info, address)?;
    let certificates = r_certificates(&graph, function.address, info.bytes_for(function))?;
    let frame_count = certificates.iter().filter(|c| c.frame.is_some()).count();
    let mut report = format!(
        "Epoxite v0.r loop-carried index certificates\n\
         function: {} @ 0x{:x} ({} bytes)\n\
         independent index certificates: {}\n\
         additional active-frame proofs: {}\n\
         source-level object bounds proven: 0 (not inferred)\n\
         A guard certificate is valid only at its cited access.\n\
         The active stack frame is NOT proof of a Rust array allocation.\n\
         Unknown computed branches disable these certificates.\n\n",
        function.name, function.address, function.size,
        certificates.len(), frame_count);
    for proof in certificates.iter().take(80) {
        let status = match proof.frame {
            Some((lo, hi)) => format!("inside active frame entry_sp{lo:+}..entry_sp{hi:+}"),
            None => "stack-frame bounds unproven".to_string(),
        };
        report.push_str(&format!(
            "0x{:x}: x{} bytes {}..={}  guarded loop 0x{:x}; {}\n",
            proof.pc, proof.register, proof.index.lo, proof.index.hi,
            proof.header, status));
    }
    if certificates.len() > 80 { report.push_str("... further certificates omitted\n"); }
    Ok(report)
}

#[cfg(test)]
mod loop_bounds_tests {
    use super::*;

    fn test_certificates(words: &[u32]) -> Vec<RLoopCertificate> {
        let bytes = words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let function = Function {name: "fixture".into(), address: 0,
            offset: 0, size: bytes.len()};
        let graph = blocks(&function, &bytes).unwrap();
        r_certificates(&graph, 0, &bytes).unwrap()
    }
    const GOOD: [u32; 8] = [
        0xd120_03ff, 0xd280_0008, 0x3828_6bff, 0x9100_0508,
        0xf11f_411f, 0x54ff_ffa3, 0x9120_03ff, 0xd65f_03c0,
    ];
    #[test]
    fn guarded_large_loop_rescues_a_widened_index() {
        let proof = test_certificates(&GOOD);
        assert_eq!(proof.len(), 1, "expected one independently proved access");
        assert_eq!(proof[0].pc, 8);
        assert_eq!(proof[0].index, QInterval {lo: 0, hi: 1999});
        assert_eq!(proof[0].frame, Some((-2048, -48)));
    }
    #[test]
    fn oversized_first_iteration_cannot_be_assumed_safe() {
        let mut words = GOOD;
        words[1] = 0xd281_f408; // MOV X8,#4000, outside the local frame
        let proof = test_certificates(&words);
        assert!(proof.iter().all(|p| p.frame.is_none()));
    }
    #[test]
    fn clobber_between_guard_and_access_is_rejected() {
        let words = [
            0xd120_03ff, 0xd280_0008, 0xaa00_03e8, 0x3828_6bff,
            0x9100_0508, 0xf11f_411f, 0x54ff_ff83,
            0x9120_03ff, 0xd65f_03c0,
        ];
        assert!(test_certificates(&words).is_empty());
    }
    #[test]
    fn w_comparison_cannot_prove_x_index_upper_bits() {
        let mut words = GOOD;
        words[4] = 0x711f_411f; // CMP W8,#2000, but STRB uses X8
        assert!(test_certificates(&words).is_empty());
    }
    #[test]
    fn cannot_claim_a_guard_does_not_dominate() {
        // Branch directly to the second store, bypassing the loop header.
        let words = [
            0xd120_03ff, 0xd280_0008, 0x1400_0005,
            0x3828_6bff, 0x9100_0508, 0xf11f_411f,
            0x54ff_ffa3, 0x3828_6bff, 0x9120_03ff,
            0xd65f_03c0,
        ];
        assert!(test_certificates(&words).iter().all(|p| p.pc != 28));
    }
}
