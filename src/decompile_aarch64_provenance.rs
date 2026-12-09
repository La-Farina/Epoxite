// Epoxite v0.o: MUST-proven pointer provenance across the verified AArch64 CFG.
// This is an address-origin analysis, not a proof of pointer validity, array
// allocation, bounds, alias freedom, or the source-level pointer type.
// Only origins common to EVERY observed predecessor survive a CFG join.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum POrigin {
    Unknown,
    Integer(u64),
    Stack(i64),
    StackDynamic,
    Argument(u8, i64),
    ArgumentDynamic(u8),
    Image(u64),
    ImageDynamic,
}

impl POrigin {
    fn rooted(self) -> bool {
        matches!(self, Self::Stack(_) | Self::StackDynamic | Self::Argument(_, _) |
            Self::ArgumentDynamic(_) | Self::Image(_) | Self::ImageDynamic)
    }
    fn frame(self) -> bool { matches!(self, Self::Stack(_) | Self::StackDynamic) }
    fn exact(self) -> bool {
        matches!(self, Self::Stack(_) | Self::Argument(_, _) | Self::Image(_))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct PState {
    x: [POrigin; 31],
    sp: POrigin,
}
impl PState {
    fn entry() -> Self {
        let mut s = Self { x: [POrigin::Unknown;31], sp: POrigin::Stack(0) };
        for (i, dst) in s.x.iter_mut().take(8).enumerate() {
            *dst = POrigin::Argument(i as u8, 0);
        }
        s
    }
    fn read(&self, reg: usize, allow_sp: bool) -> POrigin {
        if reg == 31 {
            if allow_sp { self.sp } else { POrigin::Integer(0) }
        } else { self.x[reg] }
    }
    fn write(&mut self, reg: usize, value: POrigin, allow_sp: bool) {
        if reg == 31 {
            if allow_sp { self.sp = value; }
        } else { self.x[reg] = value; }
    }
    fn as_df(&self) -> DfState {
        let mut s = DfState { x: [DfValue::Unknown;31], sp: None };
        for (i,v) in self.x.iter().copied().enumerate() { s.x[i] = p_to_df(v); }
        if let POrigin::Stack(n) = self.sp { s.sp = Some(n); }
        s
    }
}
fn p_to_df(v: POrigin) -> DfValue {
    match v {
        POrigin::Integer(n) => DfValue::Constant(n),
        POrigin::Stack(n) => DfValue::StackOffset(n),
        POrigin::Argument(i, 0) => DfValue::Argument(i),
        POrigin::Argument(i, delta) => DfValue::ArgumentOffset(i, delta as u64),
        POrigin::Image(n) => DfValue::ImageAddress(n),
        _ => DfValue::Unknown,
    }
}
fn p_from_df(v: DfValue) -> POrigin {
    match v {
        DfValue::Constant(n) => POrigin::Integer(n),
        DfValue::StackOffset(n) => POrigin::Stack(n),
        DfValue::Argument(i) => POrigin::Argument(i,0),
        DfValue::ArgumentOffset(i,n) => POrigin::Argument(i,n as i64),
        DfValue::ImageAddress(n) => POrigin::Image(n),
        DfValue::Phi { .. } | DfValue::Unknown => POrigin::Unknown,
    }
}
fn p_join_value(a: POrigin, b: POrigin) -> POrigin {
    use POrigin::*;
    if a == b { return a; }
    match (a,b) {
        (Stack(_),Stack(_)) | (StackDynamic,Stack(_)) |
        (Stack(_),StackDynamic) => StackDynamic,
        (Argument(i,_),Argument(j,_)) | (ArgumentDynamic(i),Argument(j,_)) |
        (Argument(i,_),ArgumentDynamic(j)) if i == j => ArgumentDynamic(i),
        (Image(_),Image(_)) | (ImageDynamic,Image(_)) |
        (Image(_),ImageDynamic) => ImageDynamic,
        _ => Unknown,
    }
}
fn p_join_states(a: &PState, b: &PState) -> PState {
    let mut result = a.clone();
    for r in 0..31 { result.x[r] = p_join_value(a.x[r],b.x[r]); }
    result.sp = p_join_value(a.sp,b.sp);
    result
}
fn p_advance(v: POrigin, delta: i64) -> POrigin {
    use POrigin::*;
    match v {
        Integer(n) => Integer(n.wrapping_add(delta as u64)),
        Stack(n) => n.checked_add(delta).map(Stack).unwrap_or(Unknown),
        StackDynamic => StackDynamic,
        Argument(i,n) => n.checked_add(delta).map(|d| Argument(i,d)).unwrap_or(Unknown),
        ArgumentDynamic(i) => ArgumentDynamic(i),
        Image(n) => (if delta >= 0 { n.checked_add(delta as u64) }
            else { n.checked_sub(delta.unsigned_abs()) })
            .map(Image).unwrap_or(Unknown),
        ImageDynamic => ImageDynamic,
        Unknown => Unknown,
    }
}

// SSA provides the architectural scalar-write footprint for an instruction.
// An unclassified instruction has the all-registers mask. That must remain
// a full loss of knowledge even if an earlier instruction established a root.
#[derive(Clone, Copy)]
struct PInstruction { word: u32, pc: u64, writes: u32, full_unknown: bool }
fn p_compiled(graph: &[Block], start: u64, bytes: &[u8]) -> Result<Vec<Vec<PInstruction>>, String> {
    Ok(df_compile_blocks(graph,start,bytes)?.into_iter().map(|ins|
        ins.into_iter().map(|(word,pc)| {
            let (writes,full_unknown) = ssa_register_effects(word,pc);
            PInstruction { word,pc,writes,full_unknown }
        }).collect()).collect())
}

fn p_step(s: &mut PState, op: PInstruction) {
    let before = s.clone();
    let mut df = before.as_df();
    df_step(&mut df,op.word,op.pc,&mut DfStats::default());
    for r in 0..31 {
        if op.writes & (1_u32 << r) != 0 { s.x[r] = p_from_df(df.x[r]); }
    }
    if op.writes & (1_u32 << 31) != 0 {
        s.sp = df.sp.map(POrigin::Stack).unwrap_or(POrigin::Unknown);
    }
    // ADD/SUB Xd,Xn,#imm: retain a proven pointer *origin* even if an
    // earlier join destroyed only its numerical offset. W-register operations
    // zero-extend, so they cannot retain a 64-bit address origin.
    let class = op.word & 0x7f00_0000;
    let wide = (op.word >> 31) != 0;
    let rd = (op.word & 31) as usize;
    let rn = ((op.word >> 5) & 31) as usize;
    if wide && matches!(class,0x1100_0000 | 0x5100_0000) {
        let shift = (op.word >> 22) & 3;
        if shift <= 1 {
            let amount = (((op.word >> 10) & 0xfff) as i64) << (shift * 12);
            let amount = if class == 0x5100_0000 { -amount } else { amount };
            s.write(rd,p_advance(before.read(rn,true),amount),true);
        }
    }
    // MOV Xd,Xm = ORR Xd,XZR,Xm (unshifted). 32-bit MOV loses pointer roots.
    if op.word & 0xffe0_ffe0 == 0xaa00_03e0 {
        let rm = ((op.word >> 16) & 31) as usize;
        s.write(rd,before.read(rm,false),false);
    }
    // Register-offset loads leave their base intact. Post-index access
    // changes the base by a precisely encoded signed immediate. Do not infer
    // a source-level array or rely on alias freedom.
    if let Some(access) = x_access(op.word) {
        if let Some(shift) = access.post {
            if access.base != access.rt || !access.store {
                s.write(access.base,p_advance(before.read(access.base,true),shift),true);
            } else {
                // Constrained-unpredictable base/store-register overlap.
                s.write(access.base,POrigin::Unknown,true);
            }
        }
    }
    // A genuine unsupported opcode must never retain origins by accident.
    if op.full_unknown { debug_assert!(s.x.iter().all(|v| *v == POrigin::Unknown)); }
}

struct PSolution {
    before: Vec<Option<PState>>,
    visits: usize,
}
fn p_solve(graph: &[Block], start: u64, code: &[u8]) -> Result<PSolution,String> {
    if graph.is_empty() || graph.len() > 2048 { return Err("invalid provenance CFG size".into()); }
    let compiled = p_compiled(graph,start,code)?;
    let lookup = graph.iter().enumerate().map(|(i,b)| (b.start,i))
        .collect::<BTreeMap<u64,usize>>();
    let mut before: Vec<Option<PState>> = vec![None;graph.len()];
    let mut after: Vec<Option<PState>> = vec![None;graph.len()];
    before[0] = Some(PState::entry());
    let mut q = VecDeque::from([0_usize]);
    let mut queued = vec![false;graph.len()];
    queued[0] = true;
    let mut visits = 0;
    while let Some(at) = q.pop_front() {
        queued[at] = false;
        visits += 1;
        if visits > 100_000 { return Err("provenance iteration bound exceeded".into()); }
        let Some(mut out) = before[at].clone() else { continue };
        for &op in &compiled[at] { p_step(&mut out,op); }
        if after[at].as_ref() == Some(&out) { continue; }
        after[at] = Some(out.clone());
        for &successor in &graph[at].successors {
            let Some(&next) = lookup.get(&successor) else { continue };
            let joined = if let Some(previous) = &before[next] {
                p_join_states(previous,&out)
            } else { out.clone() };
            if before[next].as_ref() != Some(&joined) {
                before[next] = Some(joined);
                if !queued[next] { queued[next] = true; q.push_back(next); }
            }
        }
    }
    Ok(PSolution{before,visits})
}
fn p_display(v: POrigin) -> Option<String> {
    match v {
        POrigin::Unknown => None,
        POrigin::Integer(n) => Some(format!("0x{n:x}")),
        POrigin::Stack(n) => Some(format!("entry_sp{n:+}")),
        POrigin::StackDynamic => Some("entry_sp + variable_offset".to_string()),
        POrigin::Argument(i,0) => Some(format!("arg{i}")),
        POrigin::Argument(i,n) => Some(format!("arg{i}{n:+}")),
        POrigin::ArgumentDynamic(i) => Some(format!("arg{i} + variable_offset")),
        POrigin::Image(n) => Some(format!("image:0x{n:x}")),
        POrigin::ImageDynamic => Some("image + variable_offset".to_string()),
    }
}
fn p_stack_address(s: &PState, a: XAccess) -> Option<i64> {
    let POrigin::Stack(base) = s.read(a.base,true) else { return None };
    let delta = if let Some((reg,option,scale)) = a.index {
        let POrigin::Integer(raw) = s.read(reg,false) else { return None };
        let value = match option {
            2 => raw as u32 as i64,
            3 => raw as i64,
            6 => raw as u32 as i32 as i64,
            7 => raw as i64,
            _ => return None,
        };
        value.checked_mul(scale as i64)?
    } else { 0 };
    let pos = base.checked_add(delta)?;
    if pos < -M_STACK_LIMIT || pos.checked_add(a.size as i64)? > 0 { return None; }
    Some(pos)
}

pub fn provenance_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (func,graph) = function_graph(info,address)?;
    let code = info.bytes_for(func);
    let solution = p_solve(&graph,func.address,code)?;
    let instructions = p_compiled(&graph,func.address,code)?;
    let version = ssa_solve(&graph,func.address,code)?;
    let mut total = 0_usize;
    let mut rooted = 0_usize;
    let mut stack = 0_usize;
    let mut exact = 0_usize;
    let mut frame_offsets = 0_usize;
    let mut loss = Vec::new();
    let mut unclassified = Vec::new();
    let watched = instructions.iter().flat_map(|b| b.iter())
        .filter_map(|op| x_access(op.word).map(|a| a.base))
        .collect::<BTreeSet<_>>();
    let mut lines = Vec::new();
    for (i,block) in instructions.iter().enumerate() {
        let (Some(mut state),Some(mut defs)) = (solution.before[i].clone(),version.before[i]) else {
            continue;
        };
        for &op in block {
            if op.full_unknown && unclassified.len() < 24 {
                unclassified.push(format!("0x{:x}: word 0x{:08x} (unknown scalar effects)",op.pc,op.word));
            }
            if let Some(a) = x_access(op.word) {
                total += 1;
                let root = state.read(a.base,true);
                rooted += usize::from(root.rooted());
                stack += usize::from(root.frame());
                exact += usize::from(root.exact());
                let desc = if let Some(at) = p_stack_address(&state,a) {
                    frame_offsets += 1;
                    format!("entry_sp{at:+} [known frame offset, allocation not proven]")
                } else {
                    let base = p_display(root).unwrap_or_else(||
                        format!("{}@{}",if a.base==31 {"sp".to_string()} else {format!("x{}",a.base)},
                            ssa_version(defs[a.base])));
                    match a.index {
                        Some((r,option,scale)) => format!("{base} + {} [bounds unknown]",
                            n_index_expression(r,option,scale,defs[r])),
                        None => format!("{base} [post-update {:+}, bounds unknown]",a.post.unwrap_or(0)),
                    }
                };
                if lines.len() < 96 {
                    lines.push(format!("0x{:x}: {} {}B  {desc}",op.pc,
                        if a.store {"store"} else {"load"}, a.size));
                }
            }
            let old = state.clone();
            p_step(&mut state,op);
            if loss.len() < 24 {
                for &r in &watched {
                    if old.read(r,true).rooted() && !state.read(r,true).rooted() {
                        loss.push(format!("0x{:x}: {} loses address origin (word 0x{:08x}; {})",
                            op.pc,if r==31 {"sp".to_string()} else {format!("x{r}")},
                            op.word,if op.full_unknown {"unclassified effects"} else {"register overwritten"}));
                        if loss.len() == 24 { break; }
                    }
                }
            }
            for (r,slot) in defs.iter_mut().enumerate() {
                if op.writes & (1_u32 << r) != 0 { *slot = SsaDef::Instruction(op.pc); }
            }
        }
    }
    let mut out = format!("Epoxite v0.p AArch64 must-prove address origins\n\
        function: {} @ 0x{:x} ({} bytes)\n\
        basic blocks: {}\n\
        provenance worklist visits: {}\n\
        indexed/post-index accesses: {total}\n\
        proven address origins: {rooted}\n\
        frame-rooted origins: {stack}\n\
        exact base origins: {exact}\n\
        fixed frame offsets: {frame_offsets}\n\
        unproven origins: {}\n\
        A proven origin is NOT proof of a pointer type, array bounds, lifetime, or alias freedom.\n\
        On a disagreement, roots are kept only when every path has the same root.\n\n",
        func.name,func.address,func.size,graph.len(),solution.visits,total-rooted);
    for line in lines { out.push_str(&line); out.push('\n'); }
    if !unclassified.is_empty() {
        out.push_str("\nInstructions whose scalar effects remain unclassified (sample):\n");
        for line in unclassified { out.push_str(&line); out.push('\n'); }
        out.push_str("These invalidate pointer evidence. Do not infer bounds from an origin alone.\n");
    }
    if !loss.is_empty() {
        out.push_str("\nInstructions invalidating previously proven base origins (sample):\n");
        for line in loss { out.push_str(&line); out.push('\n'); }
    }
    Ok(out)
}

#[cfg(test)]
mod provenance_tests {
    use super::*;
    fn op(word:u32) -> PInstruction {
        let (writes,full_unknown) = ssa_register_effects(word,0x1000);
        PInstruction{word,pc:0x1000,writes,full_unknown}
    }
    #[test]
    fn same_root_survives_phi_join_without_inventing_offset() {
        assert_eq!(p_join_value(POrigin::Stack(-192),POrigin::Stack(-176)),POrigin::StackDynamic);
        assert_eq!(p_join_value(POrigin::Stack(-192),POrigin::Stack(-192)),POrigin::Stack(-192));
        assert_eq!(p_join_value(POrigin::Argument(0,0),POrigin::Argument(0,16)),
            POrigin::ArgumentDynamic(0));
        assert_eq!(p_join_value(POrigin::Argument(0,0),POrigin::Argument(1,0)),POrigin::Unknown);
        assert_eq!(p_join_value(POrigin::Stack(-192),POrigin::Unknown),POrigin::Unknown);
    }
    #[test]
    fn stack_root_survives_vector_and_call_but_not_unclassified_gpr_transfer() {
        let mut s=PState::entry();
        p_step(&mut s,op(0xd103_03ff)); // sub sp,sp,#0xc0
        p_step(&mut s,op(0x9100_03f3)); // add x19,sp,#0
        assert_eq!(s.x[19],POrigin::Stack(-192));
        for word in [0x4f00_e43f,0x4ef0_8766,0x4e1a_38e2,0x9400_0000] {
            p_step(&mut s,op(word));
        }
        assert_eq!(s.x[19],POrigin::Stack(-192));
        p_step(&mut s,op(0x0e00_3c00)); // reserved UMOV encoding (imm5=0): kill all
        assert_eq!(s.x[19],POrigin::Unknown);
    }
    #[test]
    fn provenance_of_argument_offset_is_retained_through_copy_and_add() {
        let mut s=PState::entry();
        p_step(&mut s,op(0xaa00_03e2)); // mov x2,x0
        assert_eq!(s.x[2],POrigin::Argument(0,0));
        // add x2,x2,#8
        p_step(&mut s,op(0x9100_2042));
        assert_eq!(s.x[2],POrigin::Argument(0,8));
        // postindexed byte load x2 updates x0; argument provenance survives.
        p_step(&mut s,op(0x3840_1409));
        assert_eq!(s.x[0],POrigin::Argument(0,1));
    }
    #[test]
    fn root_only_join_survives_add_but_not_32_bit_truncation() {
        let mut s=PState::entry();
        s.x[19] = POrigin::StackDynamic;
        p_step(&mut s,op(0x9100_1673)); // add x19,x19,#5
        assert_eq!(s.x[19],POrigin::StackDynamic);
        p_step(&mut s,op(0x2a13_03f3)); // mov w19,w19: truncates pointer
        assert_eq!(s.x[19],POrigin::Unknown);
    }
    #[test]
    fn unproven_indices_cannot_become_concrete_frame_offsets() {
        let mut s=PState::entry();
        s.x[19]=POrigin::Stack(-192);
        let load = x_access(0xb869_7a6a).unwrap(); // LDR W10,[X19,X9,LSL #2]
        assert_eq!(load.base,19);
        assert_eq!(p_stack_address(&s,load),None);
        s.x[9]=POrigin::Integer(4);
        assert_eq!(p_stack_address(&s,load),Some(-176));
        s.x[19]=POrigin::StackDynamic;
        assert_eq!(p_stack_address(&s,load),None);
    }
    #[test]
    fn independent_weighted_array_fixture_keeps_arg0_address_origin() {
        let words:[u32;13]=[0xb400_0141,0xaa1f_03e9,0xaa1f_03e8,0xb869_780a,
            0x9b0a_2128,0x9100_0529,0xeb09_003f,0x54ff_ff81,
            0xaa08_03e0,0xd65f_03c0,0xaa1f_03e8,0xaa08_03e0,0xd65f_03c0];
        let bytes = words.iter().flat_map(|w|w.to_le_bytes()).collect::<Vec<_>>();
        let f=Function{name:"weighted".into(),address:0,offset:0,size:bytes.len()};
        let graph=blocks(&f,&bytes).unwrap();
        let result=p_solve(&graph,0,&bytes).unwrap();
        let at=graph.iter().position(|b| b.start==12).unwrap();
        assert_eq!(result.before[at].as_ref().unwrap().x[0],POrigin::Argument(0,0));
    }
}
