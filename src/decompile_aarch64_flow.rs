//! Epoxite v0.f: architecture-aware startup analysis and control-flow blocks.
//!
//! This analysis is intentionally separate from Rust source generation. It
//! resolves an AArch64 GNU/Linux entrypoint main pointer only when relocation
//! evidence is available, and builds a bounded direct-branch CFG. It never
//! treats unsupported SIMD instructions as recovered source statements.
use crate::binary::{BinaryInfo, Function};
use crate::decompile_aarch64_calls;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}
fn cstr(data: &[u8], at: usize) -> Option<&str> {
    let src = data.get(at..)?;
    let end = src.iter().position(|&b| b == 0)?;
    std::str::from_utf8(src.get(..end)?).ok()
}

#[derive(Clone)]
struct Section {
    name: String,
    kind: u32,
    addr: u64,
    offset: usize,
    size: usize,
    entry_size: usize,
}
impl Section {
    fn bytes<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        data.get(self.offset..self.offset.checked_add(self.size)?)
    }
}
fn sections(info: &BinaryInfo) -> Option<Vec<Section>> {
    let data = &info.data;
    if info.raw || !data.starts_with(b"\x7fELF") ||
       data.get(4) != Some(&2) || data.get(5) != Some(&1) ||
       u16_at(data, 18)? != 183 { return None; }
    let offset = usize::try_from(u64_at(data, 40)?).ok()?;
    let entry_size = u16_at(data, 58)? as usize;
    let num = u16_at(data, 60)? as usize;
    let names_id = u16_at(data, 62)? as usize;
    if entry_size < 64 || num == 0 || num > 8192 { return None; }
    let mut raw = Vec::with_capacity(num);
    for i in 0..num {
        let at = offset.checked_add(i.checked_mul(entry_size)?)?;
        let row = data.get(at..at.checked_add(64)?)?;
        raw.push((
            u32_at(row, 0)? as usize,
            u32_at(row, 4)?,
            u64_at(row, 16)?,
            usize::try_from(u64_at(row, 24)?).ok()?,
            usize::try_from(u64_at(row, 32)?).ok()?,
            usize::try_from(u64_at(row, 56)?).ok()?,
        ));
    }
    let (_, _, _, names_off, names_size, _) = *raw.get(names_id)?;
    let names = data.get(names_off..names_off.checked_add(names_size)?)?;
    let mut result = Vec::new();
    for (name_index, kind, addr, off, size, ent) in raw {
        result.push(Section {
            name: cstr(names, name_index)?.to_owned(),
            kind,
            addr,
            offset: off,
            size,
            entry_size: ent,
        });
    }
    Some(result)
}
fn sext(value: u64, width: u8) -> i64 {
    ((value << (64 - width)) as i64) >> (64 - width)
}
fn pc_add(pc: u64, offset: i64) -> Option<u64> {
    let address = pc as i128 + offset as i128;
    (0..=u64::MAX as i128).contains(&address).then_some(address as u64)
}
fn adrp_x0(word: u32, pc: u64) -> Option<u64> {
    if word & 0x9f00_001f != 0x9000_0000 { return None; }
    let lo = ((word >> 29) & 3) as u64;
    let hi = ((word >> 5) & 0x7ffff) as u64;
    pc_add(pc & !0xfff, sext((hi << 2) | lo, 21).checked_mul(4096)?)
}
fn adr_x0(word: u32, pc: u64) -> Option<u64> {
    if word & 0x9f00_001f != 0x1000_0000 { return None; }
    let lo = ((word >> 29) & 3) as u64;
    let hi = ((word >> 5) & 0x7ffff) as u64;
    pc_add(pc, sext((hi << 2) | lo, 21))
}
fn ldr_x0_from_x0(word: u32, page: u64) -> Option<u64> {
    if word & 0xffc0_03ff != 0xf940_0000 { return None; }
    let imm = ((word >> 10) & 0xfff) as u64;
    page.checked_add(imm.checked_mul(8)?)
}
fn add_x0_x0(word: u32, page: u64) -> Option<u64> {
    if word & 0xffc0_03ff != 0x9100_0000 { return None; }
    let shift = if (word >> 22) & 1 == 0 { 0 } else { 12 };
    let imm = ((word >> 10) & 0xfff) as u64;
    page.checked_add(imm.checked_shl(shift)?)
}
fn slot_relocation(info: &BinaryInfo, got: u64) -> Option<u64> {
    if u16_at(&info.data, 16)? != 3 { return None; } // Position-independent ET_DYN.
    let sections = sections(info)?;
    let slot_in_got = sections.iter().any(|s|
        (s.name == ".got" || s.name == ".data.rel.ro") &&
        got >= s.addr && got < s.addr.saturating_add(s.size as u64));
    if !slot_in_got { return None; }
    let mut found = None;
    for section in sections.iter().filter(|s| s.kind == 4 && s.name == ".rela.dyn") {
        let data = section.bytes(&info.data)?;
        if section.entry_size != 24 || data.len() % 24 != 0 || data.len() / 24 > 200_000 { return None; }
        for entry in data.chunks_exact(24) {
            if u64_at(entry, 0)? != got { continue; }
            let info = u64_at(entry, 8)?;
            if info as u32 != 1027 || info >> 32 != 0 { return None; } // R_AARCH64_RELATIVE
            let addend = u64_at(entry, 16)? as i64;
            let target = u64::try_from(addend).ok()?;
            if found.replace(target).is_some() { return None; }
        }
    }
    found
}
fn executable_candidate(info: &BinaryInfo, addr: u64) -> bool {
    sections(info).is_some_and(|sections| sections.iter().any(|s|
        s.name == ".text" && addr >= s.addr && addr < s.addr.saturating_add(s.size as u64))) &&
        info.funcs.iter().any(|f| f.address == addr)
}
fn is_safe_between(word: u32) -> bool {
    // Known instructions after x0 is set and before the libc call. These are
    // neutral for x0; unknown writes are NOT silently assumed harmless.
    word == 0xd503_201f || // NOP
    word == 0xd503_245f || // BTI c
    ((word & 0xff80_0000 == 0xd280_0000 || word & 0xff80_0000 == 0x5280_0000) &&
      (word & 31) != 0) || // MOVZ other register
    ((word & 0xffc0_0000 == 0x9100_0000) && (word & 31) != 0) // ADD another register
}

#[derive(Clone, Debug)]
pub struct MainCandidate {
    pub address: u64,
    pub startup_call: u64,
    pub source: &'static str,
    pub got_slot: Option<u64>,
}

pub fn find_main(info: &BinaryInfo) -> Option<MainCandidate> {
    if info.raw || info.arch != "aarch64" || !info.format.starts_with("ELF") { return None; }
    let startup = info.funcs.iter().find(|f|
        info.entry >= f.address && info.entry < f.address.saturating_add(f.size as u64))?;
    let calls = decompile_aarch64_calls::calls(info);
    let matching = calls.iter().filter(|c|
        c.caller == startup.name && c.name.as_deref() == Some("__libc_start_main@plt") &&
        c.site >= info.entry && c.site < info.entry.saturating_add(256)).collect::<Vec<_>>();
    if matching.len() != 1 { return None; }
    let site = matching[0].site;
    let delta = site.checked_sub(startup.address)?;
    let at = usize::try_from(delta).ok()? / 4;
    let words: Vec<u32> = info.bytes_for(startup).chunks_exact(4)
        .take(at).map(|w| u32::from_le_bytes(w.try_into().expect("four bytes"))).collect();
    if words.len() != at || at == 0 { return None; }
    let begin = at.saturating_sub(16);
    let mut candidates = Vec::new();
    for i in begin..at {
        let pc = startup.address.checked_add((i * 4) as u64)?;
        let pair = if let Some(page) = adrp_x0(words[i], pc) {
            words.get(i + 1).and_then(|next| ldr_x0_from_x0(*next, page))
                .and_then(|slot| slot_relocation(info, slot)
                    .map(|target| (target, "ADRP/LDR + ELF R_AARCH64_RELATIVE", Some(slot), i + 2)))
                .or_else(|| words.get(i + 1).and_then(|next| add_x0_x0(*next, page))
                    .map(|target| (target, "ADRP/ADD", None, i + 2)))
        } else {
            adr_x0(words[i], pc).map(|target| (target, "ADR", None, i + 1))
        };
        if let Some((address, source, got_slot, after)) = pair {
            if words[after..at].iter().all(|w| is_safe_between(*w)) && executable_candidate(info, address) {
                candidates.push(MainCandidate { address, startup_call: site, source, got_slot });
            }
        }
    }
    // Ambiguous startup loading is not enough to name a function main.
    (candidates.len() == 1).then(|| candidates.remove(0))
}

pub fn entry_report(info: &BinaryInfo) -> String {
    let mut out = format!("Epoxite v0.f AArch64 startup analysis\nformat: {}\narchitecture: {}\nentrypoint: 0x{:x}\n",
        info.format, info.arch, info.entry);
    if let Some(candidate) = find_main(info) {
        out.push_str(&format!("stripped main candidate: 0x{:x}\nstartup __libc_start_main call: 0x{:x}\nmethod: {}\n",
            candidate.address, candidate.startup_call, candidate.source));
        if let Some(slot) = candidate.got_slot {
            out.push_str(&format!("relocated pointer slot: 0x{slot:x}\n"));
        }
        if let Some(f) = info.funcs.iter().find(|f| f.address == candidate.address) {
            out.push_str(&format!("discovered function range: {} ({} bytes)\n", f.name, f.size));
        }
        out.push_str("This identifies a runtime entry argument, not the original source or a recovered body.\n");
    } else {
        out.push_str("No uniquely verifiable main pointer found. Unsupported startup pattern or missing ELF relocation evidence.\n");
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum Ending {
    Fallthrough,
    Return,
    Direct(u64),
    Conditional(u64, &'static str),
    Call(Option<u64>),
    Indirect,
}
#[derive(Clone, Debug)]
struct Block {
    start: u64,
    end: u64,
    ending: Ending,
    successors: Vec<u64>,
    calls: usize,
    simd_candidates: usize,
}
fn branch_target(word: u32, pc: u64, shift: u8, width: u8, mask: u32) -> Option<u64> {
    pc_add(pc, sext((word & mask) as u64, width).checked_shl(shift as u32)?)
}
fn ending(word: u32, pc: u64) -> Ending {
    if word & 0xffff_fc1f == 0xd65f_0000 { return Ending::Return; }
    if word & 0xffff_fc1f == 0xd61f_0000 || word & 0xffff_fc1f == 0xd69f_0000 {
        return Ending::Indirect;
    }
    if word & 0xff00_0010 == 0x5400_0000 { // B.cond
        return branch_target(word >> 5, pc, 2, 19, 0x7ffff)
            .map(|addr| Ending::Conditional(addr,"B.cond")).unwrap_or(Ending::Indirect);
    }
    if word & 0x7e00_0000 == 0x3400_0000 { // CBZ/CBNZ
        return branch_target(word >> 5, pc, 2, 19, 0x7ffff)
            .map(|addr| Ending::Conditional(addr,"CBZ/CBNZ")).unwrap_or(Ending::Indirect);
    }
    if word & 0x7e00_0000 == 0x3600_0000 { // TBZ/TBNZ
        return branch_target(word >> 5, pc, 2, 14, 0x3fff)
            .map(|addr| Ending::Conditional(addr,"TBZ/TBNZ")).unwrap_or(Ending::Indirect);
    }
    if word & 0xfc00_0000 == 0x1400_0000 { // B, not BL
        return branch_target(word, pc, 2, 26, 0x03ff_ffff)
            .map(Ending::Direct).unwrap_or(Ending::Indirect);
    }
    if word & 0xfc00_0000 == 0x9400_0000 { // BL, fallthrough after call
        return Ending::Call(branch_target(word, pc, 2, 26, 0x03ff_ffff));
    }
    if word & 0xffff_fc1f == 0xd63f_0000 { // BLR register
        return Ending::Call(None);
    }
    Ending::Fallthrough
}
fn is_call(word: u32) -> bool {
    word & 0xfc00_0000 == 0x9400_0000 || word & 0xffff_fc1f == 0xd63f_0000
}
fn maybe_vector(word: u32) -> bool {
    // Coarse opcode-family hint only. NOT a NEON instruction decoder.
    let top = (word >> 24) as u8;
    matches!(top, 0x0e|0x2e|0x4e|0x6e|0x0f|0x2f|0x4f|0x6f|
                  0x5e|0x7e|0x5f|0x7f|0x3c|0x3d|0x7c|0x7d|
                  0x6d|0xad|0x2d|0xed|0xfc|0xfd)
}
fn in_function(address: u64, start: u64, end: u64) -> bool {
    address >= start && address < end && (address - start) % 4 == 0
}
fn blocks(func: &Function, bytes: &[u8]) -> Result<Vec<Block>, &'static str> {
    if bytes.is_empty() || bytes.len() % 4 != 0 || bytes.len() > 4096 {
        return Err("unavailable, unaligned, or oversized function bytes");
    }
    let start = func.address;
    let end = start.checked_add(bytes.len() as u64).ok_or("address overflow")?;
    let instructions = bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
        .collect::<Vec<_>>();
    let mut leaders = BTreeSet::new();
    leaders.insert(start);
    for (i, &word) in instructions.iter().enumerate() {
        let pc = start + 4 * (i as u64);
        let next = pc + 4;
        match ending(word, pc) {
            Ending::Conditional(target, _) | Ending::Direct(target) => {
                if in_function(target,start,end) { leaders.insert(target); }
                if next < end { leaders.insert(next); }
            }
            Ending::Return | Ending::Indirect | Ending::Call(_) => {
                if next < end { leaders.insert(next); }
            }
            Ending::Fallthrough => (),
        }
    }
    if leaders.len() > 2048 { return Err("too many basic blocks"); }
    let all = leaders.iter().copied().collect::<Vec<_>>();
    let mut result = Vec::new();
    for (idx, &bstart) in all.iter().enumerate() {
        let bend = all.get(idx + 1).copied().unwrap_or(end);
        let first = ((bstart - start) / 4) as usize;
        let last = ((bend - start) / 4) as usize;
        if last <= first { continue; }
        let tail_pc = bend - 4;
        let term = ending(instructions[last - 1], tail_pc);
        let mut successors = Vec::new();
        match term {
            Ending::Direct(target) => {
                if in_function(target,start,end) { successors.push(target); }
            }
            Ending::Conditional(target, _) => {
                if in_function(target,start,end) { successors.push(target); }
                if bend < end && !successors.contains(&bend) { successors.push(bend); }
            }
            Ending::Fallthrough | Ending::Call(_) if bend < end => successors.push(bend),
            _ => (),
        }
        let code = &instructions[first..last];
        result.push(Block {
            start: bstart, end: bend, ending: term,
            successors, calls: code.iter().filter(|&&w| is_call(w)).count(),
            simd_candidates: code.iter().filter(|&&w| maybe_vector(w)).count(),
        });
    }
    Ok(result)
}
fn reachable(graph: &[Block]) -> BTreeSet<u64> {
    let mut found = BTreeSet::new();
    let mut queue = VecDeque::new();
    if let Some(first) = graph.first() { queue.push_back(first.start); }
    let by_address = graph.iter().map(|b| (b.start,b)).collect::<BTreeMap<_,_>>();
    while let Some(node) = queue.pop_front() {
        if !found.insert(node) { continue; }
        if let Some(block) = by_address.get(&node) {
            for &next in &block.successors { if !found.contains(&next) { queue.push_back(next); } }
        }
    }
    found
}
#[derive(Clone, Debug)]
struct NaturalLoop {
    header: u64,
    latch: u64,
    members: BTreeSet<u64>,
    exit_edges: usize,
}

/// One edge latch -> header is a backedge only when header dominates latch.
/// A self-backedge has exactly one member: the block itself. Do not sweep its
/// outside predecessors into the loop (v0.f did, overreporting huge loops).
fn natural_loops(graph: &[Block], can_reach: &BTreeSet<u64>) -> Vec<NaturalLoop> {
    let Some(entry) = graph.first().map(|b| b.start).filter(|a| can_reach.contains(a)) else {
        return Vec::new();
    };
    let mut pred: BTreeMap<u64,Vec<u64>> = BTreeMap::new();
    for block in graph.iter().filter(|b| can_reach.contains(&b.start)) {
        for &succ in &block.successors {
            if can_reach.contains(&succ) { pred.entry(succ).or_default().push(block.start); }
        }
    }
    let mut dom: BTreeMap<u64,BTreeSet<u64>> = BTreeMap::new();
    for &node in can_reach {
        dom.insert(node, if node == entry { [node].into_iter().collect() } else { can_reach.clone() });
    }
    for _ in 0..can_reach.len().min(2048) {
        let mut changed = false;
        for &node in can_reach.iter().filter(|&&x| x != entry) {
            let mut candidates = pred.get(&node).and_then(|p| p.first())
                .and_then(|first| dom.get(first)).cloned().unwrap_or_default();
            for from in pred.get(&node).into_iter().flatten().skip(1) {
                candidates = candidates.intersection(dom.get(from).expect("reachable predecessor"))
                    .copied().collect();
            }
            candidates.insert(node);
            if dom.get(&node) != Some(&candidates) { dom.insert(node,candidates); changed = true; }
        }
        if !changed { break; }
    }
    let mut loops = Vec::new();
    for block in graph.iter().filter(|b| can_reach.contains(&b.start)) {
        for &head in &block.successors {
            if !can_reach.contains(&head) ||
               !dom.get(&block.start).is_some_and(|x| x.contains(&head)) { continue; }
            let mut members = BTreeSet::new();
            members.insert(head);
            members.insert(block.start);
            // Avoid traversing predecessors of the header itself; those are
            // incoming edges, not members of the natural loop.
            if head != block.start {
                let mut todo = vec![block.start];
                while let Some(at) = todo.pop() {
                    if at == head { continue; }
                    for &from in pred.get(&at).into_iter().flatten() {
                        if !dom.get(&from).is_some_and(|d| d.contains(&head)) { continue; }
                        if members.insert(from) && from != head { todo.push(from); }
                    }
                }
            }
            let exits = graph.iter().filter(|b| members.contains(&b.start))
                .flat_map(|b| b.successors.iter())
                .filter(|to| !members.contains(to)).count();
            loops.push(NaturalLoop { header: head, latch: block.start,
                members, exit_edges: exits });
        }
    }
    loops.sort_by_key(|l| (l.header, l.latch));
    loops
}

#[derive(Default)]
struct SccState {
    next: usize,
    index: BTreeMap<u64,usize>,
    low: BTreeMap<u64,usize>,
    stack: Vec<u64>,
    on_stack: BTreeSet<u64>,
    components: Vec<BTreeSet<u64>>,
}
fn scc_visit(node: u64, edges: &BTreeMap<u64,Vec<u64>>, state: &mut SccState) {
    let order = state.next;
    state.next += 1;
    state.index.insert(node,order);
    state.low.insert(node,order);
    state.stack.push(node);
    state.on_stack.insert(node);
    for &to in edges.get(&node).into_iter().flatten() {
        if !state.index.contains_key(&to) {
            scc_visit(to,edges,state);
            let low = state.low[&to];
            if let Some(v) = state.low.get_mut(&node) { *v = (*v).min(low); }
        } else if state.on_stack.contains(&to) {
            let idx = state.index[&to];
            if let Some(v) = state.low.get_mut(&node) { *v = (*v).min(idx); }
        }
    }
    if state.low[&node] == state.index[&node] {
        let mut component = BTreeSet::new();
        while let Some(top) = state.stack.pop() {
            state.on_stack.remove(&top);
            component.insert(top);
            if top == node { break; }
        }
        state.components.push(component);
    }
}
#[derive(Clone, Debug)]
struct CycleRegion {
    members: BTreeSet<u64>,
    entry_blocks: usize,
    irreducible: bool,
}
/// Strongly connected components are useful when a region has multiple
/// entries and cannot be expressed as a single natural loop.
fn cycle_regions(graph: &[Block], can_reach: &BTreeSet<u64>) -> Vec<CycleRegion> {
    let edges: BTreeMap<u64,Vec<u64>> = graph.iter()
        .filter(|b| can_reach.contains(&b.start))
        .map(|b| (b.start,b.successors.iter().copied()
            .filter(|next| can_reach.contains(next)).collect()))
        .collect();
    let mut scc = SccState::default();
    for &node in edges.keys() {
        if !scc.index.contains_key(&node) { scc_visit(node,&edges,&mut scc); }
    }
    let entry = graph.first().map(|b| b.start);
    let mut result = Vec::new();
    for members in scc.components {
        let cyclic = members.len() > 1 || members.iter().any(|a|
            edges.get(a).is_some_and(|next| next.contains(a)));
        if !cyclic { continue; }
        let mut entries = BTreeSet::new();
        if entry.is_some_and(|a| members.contains(&a)) { entries.insert(entry.unwrap()); }
        for (&from, nexts) in &edges {
            if members.contains(&from) { continue; }
            for &to in nexts {
                if members.contains(&to) { entries.insert(to); }
            }
        }
        let entry_blocks = entries.len();
        result.push(CycleRegion { members, entry_blocks,
            irreducible: entry_blocks > 1 });
    }
    result.sort_by_key(|r| *r.members.iter().next().unwrap_or(&u64::MAX));
    result
}

fn function_graph<'a>(info: &'a BinaryInfo, address: u64)
    -> Result<(&'a Function, Vec<Block>), String> {
    if info.arch != "aarch64" && info.arch != "arm64" {
        return Err("CFG report currently supports AArch64 only".into());
    }
    let func = info.funcs.iter().find(|f| address >= f.address &&
        address < f.address.saturating_add(f.size as u64))
        .ok_or_else(|| format!("no discovered function range contains 0x{address:x}"))?;
    let graph = blocks(func,info.bytes_for(func)).map_err(|e| e.to_string())?;
    Ok((func, graph))
}

pub fn cfg_report(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (func, blocks) = function_graph(info,address)?;
    let reachable = reachable(&blocks);
    let loops = natural_loops(&blocks,&reachable);
    let cycles = cycle_regions(&blocks,&reachable);
    let irreducible = cycles.iter().filter(|r| r.irreducible).count();
    let calls: usize = blocks.iter().map(|b| b.calls).sum();
    let vector: usize = blocks.iter().map(|b| b.simd_candidates).sum();
    let mut out = format!("Epoxite v0.k AArch64 direct-branch CFG\nfunction: {} @ 0x{:x} ({} bytes)\n",
        func.name, func.address, func.size);
    out.push_str(&format!("basic blocks: {} ({} entry-reachable)\n",blocks.len(),reachable.len()));
    out.push_str(&format!("natural-loop backedges: {}\ncyclic SCC regions: {} ({} multi-entry / irreducible)\ncall instructions: {}\nlikely SIMD/FP instruction words: {} (coarse heuristic)\n",
        loops.len(),cycles.len(),irreducible,calls,vector));
    let falls_off = blocks.last().is_some_and(|b| matches!(b.ending,Ending::Fallthrough));
    if falls_off {
        out.push_str("WARNING: final block falls off the discovered function range; its exit semantics are unknown.\n");
    }
    out.push_str("Note: calls are separate CFG blocks with assumed return fallthrough; unknown computed jumps, exceptions and SIMD semantics are not reconstructed.\n\n");
    for block in &blocks {
        let label = match block.ending {
            Ending::Return => "return".to_string(),
            Ending::Direct(target) => format!("branch 0x{target:x}"),
            Ending::Conditional(target,kind) => format!("{kind} 0x{target:x}"),
            Ending::Call(Some(target)) => format!("call 0x{target:x}"),
            Ending::Call(None) => "indirect call".into(),
            Ending::Indirect => "indirect/exception exit".into(),
            Ending::Fallthrough => "fallthrough".into(),
        };
        let next = block.successors.iter().map(|a| format!("0x{a:x}")).collect::<Vec<_>>().join(", ");
        out.push_str(&format!("0x{:x}..0x{:x} {:>3} words {:>2} SIMD? {} -> [{}]{}\n",
            block.start, block.end, (block.end-block.start)/4, block.simd_candidates,
            label,next,if reachable.contains(&block.start) { "" } else { " [unreachable by direct edges]" }));
    }
    if !loops.is_empty() {
        out.push_str("\nNatural-loop candidates (dominance-based):\n");
        for lp in &loops {
            out.push_str(&format!("  header 0x{:x} <- latch 0x{:x} ({} blocks, {} exit edges)\n",
                lp.header,lp.latch,lp.members.len(),lp.exit_edges));
        }
    }
    if !cycles.is_empty() {
        out.push_str("\nCyclic SCCs (each block belongs to at most one SCC):\n");
        for cycle in &cycles {
            out.push_str(&format!("  0x{:x}..0x{:x}: {} blocks, {} entry blocks{}\n",
                cycle.members.first().copied().unwrap_or(0),
                cycle.members.last().copied().unwrap_or(0),
                cycle.members.len(), cycle.entry_blocks,
                if cycle.irreducible { " [IRREDUCIBLE]" } else { "" }));
        }
    }
    Ok(out)
}

/// Machine-readable Graphviz representation of the same verified direct edges.
/// No binary execution and no guessed paths from unresolved indirect jumps.
pub fn cfg_dot(info: &BinaryInfo, address: u64) -> Result<String, String> {
    let (func, graph) = function_graph(info,address)?;
    let can_reach = reachable(&graph);
    let loops = natural_loops(&graph,&can_reach);
    let headers: BTreeSet<u64> = loops.iter().map(|l| l.header).collect();
    let backedges: BTreeSet<(u64,u64)> = loops.iter()
        .map(|l| (l.latch,l.header)).collect();
    let mut out = format!("digraph epoxite_cfg {{\n  graph [label=\"Epoxite v0.k: 0x{:x} ({} bytes)\",labelloc=t];\n  node [shape=box,fontname=monospace];\n",
        func.address,func.size);
    for block in &graph {
        let fill = if !can_reach.contains(&block.start) { "gray90" }
            else if headers.contains(&block.start) { "lightgoldenrod1" }
            else if block.simd_candidates > 0 { "lightcyan" } else { "white" };
        out.push_str(&format!("  n{:x} [label=\"0x{:x}..0x{:x}\\n{} insns, {} SIMD?\",style=filled,fillcolor=\"{}\"];\n",
            block.start, block.start, block.end, (block.end-block.start)/4,
            block.simd_candidates, fill));
    }
    for block in &graph {
        for &to in &block.successors {
            let color = if backedges.contains(&(block.start,to)) { "firebrick" } else { "gray35" };
            out.push_str(&format!("  n{:x} -> n{:x} [color=\"{}\"];\n", block.start,to,color));
        }
    }
    out.push_str("}\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(v: &[u32]) -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() }
    #[test]
    fn aarch64_branch_offsets() {
        assert_eq!(sext(0x7ffff,19),-1);
        assert!(matches!(ending(0x54ff_ffe1,0x1000),Ending::Conditional(0xffc,_)));
        assert!(matches!(ending(0x1400_0002,0x1000),Ending::Direct(0x1008)));
    }
    #[test]
    fn loops_have_real_dominator_backedge() {
        // 0x1000: mov x0,#1, 0x1004: cbz x0,exit
        // 0x1008: sub x0,x0,#1, 0x100c: b 0x1004, 0x1010: ret
        let b=words(&[0xd280_0020,0xb400_0060,0xd100_0400,0x17ff_fffe,0xd65f_03c0]);
        let f=Function{name:"loop".into(),address:0x1000,offset:0,size:b.len()};
        let g=blocks(&f,&b).expect("valid graph");
        let r=reachable(&g);
        let l=natural_loops(&g,&r);
        assert!(l.iter().any(|lp| lp.header==0x1004 && lp.latch==0x1008));
    }
    #[test]
    fn self_loop_excludes_incoming_predecessors() {
        // The self-edge at 0x1004 should NOT include its predecessor at 0x1000.
        let b=words(&[0xd280_0020,0xb500_0000,0xd65f_03c0]);
        let f=Function{name:"self".into(),address:0x1000,offset:0,size:b.len()};
        let g=blocks(&f,&b).unwrap();
        let loops=natural_loops(&g,&reachable(&g));
        assert_eq!(loops.len(),1);
        assert_eq!(loops[0].header,0x1004);
        assert_eq!(loops[0].latch,0x1004);
        assert_eq!(loops[0].members.iter().copied().collect::<Vec<_>>(),vec![0x1004]);
        assert_eq!(loops[0].exit_edges,1);
    }
    #[test]
    fn calls_break_basic_blocks() {
        // A BL at 0x1000 returns to the block starting at 0x1004.
        let b=words(&[0x9400_0004,0xd280_0020,0xd65f_03c0]);
        let f=Function{name:"calls".into(),address:0x1000,offset:0,size:b.len()};
        let g=blocks(&f,&b).unwrap();
        assert_eq!(g.first().map(|b| b.successors.clone()),Some(vec![0x1004]));
        assert!(matches!(g.first().map(|b| &b.ending),Some(Ending::Call(Some(0x1010)))));
    }
    #[test]
    fn two_entry_cycle_is_marked_irreducible() {
        // Synthetic CFG: entry branches to either side of one cycle.
        let graph=vec![
            Block{start:0x1000,end:0x1004,ending:Ending::Fallthrough,
                successors:vec![0x1004,0x1008],calls:0,simd_candidates:0},
            Block{start:0x1004,end:0x1008,ending:Ending::Direct(0x1008),
                successors:vec![0x1008],calls:0,simd_candidates:0},
            Block{start:0x1008,end:0x100c,ending:Ending::Direct(0x1004),
                successors:vec![0x1004],calls:0,simd_candidates:0},
        ];
        let cycle=cycle_regions(&graph,&reachable(&graph));
        assert_eq!(cycle.len(),1);
        assert_eq!(cycle[0].entry_blocks,2);
        assert!(cycle[0].irreducible);
    }
    #[test]
    fn arm64_simd_flag_is_only_hint() {
        assert!(maybe_vector(0x4f00_e43f)); // movi v31.16b,#1
        assert!(maybe_vector(0x3dc0_7c31)); // ldr q17,[x1,#...]
        assert!(!maybe_vector(0xd65f_03c0)); // ret
    }
    #[test]
    fn adrp_got_address_decode() {
        assert_eq!(adrp_x0(0x9000_0080,0x102fc),Some(0x20000));
        assert_eq!(ldr_x0_from_x0(0xf942_4800,0x20000),Some(0x20490));
        assert_eq!(adr_x0(0x1000_0060,0x10300),Some(0x1030c));
    }
}


// AArch64 GPR data-flow uses these exact CFG blocks and edges.
include!("decompile_aarch64_dataflow.rs");
include!("decompile_aarch64_ssa.rs");
include!("decompile_aarch64_precision.rs");
include!("decompile_aarch64_memory.rs");
include!("decompile_aarch64_indexed.rs");
include!("decompile_aarch64_symbolic.rs");
include!("decompile_aarch64_provenance.rs");
include!("decompile_aarch64_stack_index.rs");
include!("decompile_aarch64_bounds.rs");
include!("decompile_aarch64_loop_bounds.rs");

pub fn path_bounds_report(info: &BinaryInfo, address: u64, stack_map: bool) -> Result<String, String> {
    let (function, _) = function_graph(info, address)?;
    embedded_path_report(info.bytes_for(function), function.address, &info.path, if stack_map { "map" } else { "bounds" })
}

pub(crate) fn embedded_path_report(bytes: &[u8], address: u64, path: &std::path::Path, mode: &str) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if bytes.len() > 65536 {
        return Err("path analysis supports up to 64 KiB per function".into());
    }
    let mut child = Command::new("python3")
        .args(["-I", "-S", "-c", include_str!("decompile_aarch64_path_bounds.py")])
        .arg(address.to_string()).arg(mode).arg(path)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("cannot start Python 3 for --path-bounds: {e}"))?;
    let sent = child.stdin.take().ok_or("missing path analyzer input")?.write_all(bytes);
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!("path analysis failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    sent.map_err(|e| e.to_string())?;
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
