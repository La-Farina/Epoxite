// Epoxite v0.q: conservative unsigned interval and stack-frame access analysis.
// This diagnostic IR tracks ranges through a supported subset of A64 scalar
// instructions and refines intervals on verified conditional CFG edges.
// A stack-frame proof DOES NOT prove allocation/object bounds, alias freedom,
// source types, memory initialization, or safe Rust indexing.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct QInterval { lo: u64, hi: u64 }
impl QInterval {
    fn one(n: u64) -> Self { Self {lo:n,hi:n} }
    fn exact(self) -> Option<u64> { (self.lo == self.hi).then_some(self.lo) }
    fn within(self, max: u64) -> Option<Self> {
        (self.hi <= max).then_some(self)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct QState { x: [Option<QInterval>;31] }
impl QState {
    fn entry() -> Self { Self {x:[None;31]} }
    fn read(&self, n:usize) -> Option<QInterval> {
        if n == 31 {Some(QInterval::one(0))} else {self.x[n]}
    }
    fn write(&mut self, n:usize, v:Option<QInterval>) {
        if n != 31 {self.x[n] = v;}
    }
}

const Q_MAX_SPAN: u64 = 4096;
fn q_join(a:&QState,b:&QState) -> QState {
    let mut result = QState::entry();
    for i in 0..31 {
        result.x[i] = match (a.x[i],b.x[i]) {
            (Some(x),Some(y)) => {
                let lo=x.lo.min(y.lo);
                let hi=x.hi.max(y.hi);
                (hi-lo <= Q_MAX_SPAN).then_some(QInterval{lo,hi})
            },
            _ => None,
        };
    }
    result
}
fn q_width(word:u32) -> u64 {
    if word & 0x8000_0000 != 0 {u64::MAX} else {u32::MAX as u64}
}
fn q_value_in_width(v:Option<QInterval>,max:u64) -> Option<QInterval> {v?.within(max)}
fn q_arith(v:Option<QInterval>,imm:u64,subtract:bool,max:u64) -> Option<QInterval> {
    let v=q_value_in_width(v,max)?;
    let lo=if subtract {v.lo.checked_sub(imm)?} else {v.lo.checked_add(imm)?};
    let hi=if subtract {v.hi.checked_sub(imm)?} else {v.hi.checked_add(imm)?};
    QInterval{lo,hi}.within(max)
}
fn q_decode_mask(word:u32) -> Option<u64> {
    let is64=word & 0x8000_0000 != 0;
    let bits=if is64 {64_u32}else{32_u32};
    let n=(word >> 22)&1;
    if !is64 && n!=0 {return None;}
    let imms=(word >> 10)&63;
    let immr=(word >> 16)&63;
    let encoding=(n<<6)|((!imms)&63);
    if encoding==0 {return None;}
    let len=31-encoding.leading_zeros();
    if len==0 || len>6 {return None;}
    let element_bits=1_u32 << len;
    if element_bits>bits {return None;}
    let levels=element_bits-1;
    let s=imms & levels;
    let r=immr & levels;
    if s==levels {return None;}
    let ones=(1_u64.checked_shl(s+1)?).checked_sub(1)?;
    let element_mask=if element_bits==64 {u64::MAX}
        else {(1_u64<<element_bits)-1};
    let elem=if r==0 {ones} else {
        ((ones>>r) | (ones<<(element_bits-r))) & element_mask
    };
    let mut out=0_u64;
    for k in 0..bits/element_bits {out |= elem << (k*element_bits);}
    Some(out)
}

// Register effects are obtained from v0.p's conservative scalar decoder.
// Do not preserve a register that an unknown instruction may have written.
fn q_step(state:&mut QState,word:u32,pc:u64) {
    let before=state.clone();
    let (writes,_) = ssa_register_effects(word,pc);
    for r in 0..31 {
        if (writes>>r)&1 !=0 {state.x[r]=None;}
    }
    let rd=(word&31) as usize;
    let rn=((word>>5)&31) as usize;
    let rm=((word>>16)&31) as usize;
    let max=q_width(word);
    let mov=word & 0x7f80_0000;
    if matches!(mov,0x5280_0000 | 0x1280_0000 | 0x7280_0000) {
        let shift=((word>>21)&3)*16;
        if shift>=32 && max==u32::MAX as u64 {return;}
        let part=(((word>>5)&0xffff) as u64)<<shift;
        let value=match mov {
            0x5280_0000 => Some(QInterval::one(part)),
            0x1280_0000 => Some(QInterval::one((!part)&max)),
            0x7280_0000 => before.read(rd).and_then(|v|v.exact()).map(|v|
                QInterval::one(((v & !(0xffff_u64<<shift)) | part)&max)),
            _ => None,
        };
        state.write(rd,value);
        return;
    }
    let add=word & 0x7f00_0000;
    if matches!(add,0x1100_0000 | 0x5100_0000) && ((word>>22)&3)<=1 {
        let imm=(((word>>10)&0xfff) as u64)<<(((word>>22)&1)*12);
        // ADD/SUB (immediate) interprets Rn==31 as SP, not XZR.
        let source=if rn==31 {None} else {before.read(rn)};
        state.write(rd,q_arith(source,imm,add==0x5100_0000,max));
        return;
    }
    if word & 0xffe0_ffe0 == 0xaa00_03e0 || word & 0xffe0_ffe0 == 0x2a00_03e0 {
        state.write(rd,q_value_in_width(before.read(rm),max));
        return;
    }
    // AND (immediate), both W and X encodings. An unknown value AND a
    // constant mask is still bounded by the unsigned numerical mask.
    if matches!(word & 0x7f80_0000,0x1200_0000|0x1240_0000) {
        if let Some(mask)=q_decode_mask(word) {
            let known=before.read(rn);
            let range=if let Some(value)=known.and_then(QInterval::exact) {
                QInterval::one(value & mask)
            } else {
                QInterval {lo:0,hi:known.map(|v|v.hi.min(mask)).unwrap_or(mask)}
            };
            state.write(rd,Some(range));
        }
        return;
    }
    // AND (shifted register) with LSL #0 only. For unsigned integers the
    // AND result is <= either operand, even when their low bounds differ.
    if (word & 0x7f20_fc00)==0x0a00_0000 {
        let a=before.read(rn);
        let b=before.read(rm);
        let value=match (a,b) {
            (Some(x),Some(y)) if x.exact().is_some() && y.exact().is_some() =>
                Some(QInterval::one(x.lo&y.lo)),
            (Some(x),Some(y)) => Some(QInterval{lo:0,hi:x.hi.min(y.hi).min(max)}),
            (Some(x),None) | (None,Some(x)) => Some(QInterval{lo:0,hi:x.hi.min(max)}),
            _ => None,
        };
        state.write(rd,value);
        return;
    }
    // UBFM's canonical LSL and LSR immediate aliases, no other bitfield
    // operations. Reject left shifts if wraparound is possible.
    if matches!(word & 0x7f80_0000,0x5300_0000|0x5340_0000) {
        let bits=if max==u64::MAX {64_u32}else{32_u32};
        let immr=(word>>16)&63;
        let imms=(word>>10)&63;
        let input=q_value_in_width(before.read(rn),max);
        let value=if imms+1==immr && immr!=0 && immr<bits {
            let sh=bits-immr;
            input.and_then(|v|if v.hi <= (max >> sh) {
                Some(QInterval{lo:v.lo<<sh,hi:v.hi<<sh})
            } else {None})
        } else if imms==bits-1 && immr<bits {
            input.map(|v|QInterval{lo:v.lo>>immr,hi:v.hi>>immr})
        } else {None};
        state.write(rd,value);
        return;
    }
    // MADD Xd,Xn,Xm,Xa / MUL Xd,Xn,Xm (Ra=XZR).
    if word & 0xffe0_8000 == 0x9b00_0000 {
        let ra=((word>>10)&31) as usize;
        let a=before.read(rn);
        let b=before.read(rm);
        let c=before.read(ra);
        let value=(||{
            let x=a?; let y=b?; let z=c?;
            QInterval {lo:x.lo.checked_mul(y.lo)?.checked_add(z.lo)?,
                hi:x.hi.checked_mul(y.hi)?.checked_add(z.hi)?}.within(u64::MAX)
        })();
        state.write(rd,value);
        return;
    }
    // Pre/post-indexing changes the base. Preserve a concrete interval only
    // if the immediate update is proven non-wrapping.
    if let Some(access)=x_access(word) {
        if let Some(step)=access.post {
            state.write(access.base,if step>=0 {
                q_arith(before.read(access.base),step as u64,false,u64::MAX)
            } else {q_arith(before.read(access.base),step.unsigned_abs(),true,u64::MAX)});
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct QCompare {reg:usize,immediate:u64,is32:bool}
fn q_compare(word:u32,state:&QState) -> Option<QCompare> {
    // CMP Wn/Xn,#imm is SUBS (immediate) with Rd=ZR.
    if word & 0x7f00_001f == 0x7100_001f && ((word>>22)&3)<=1 {
        let reg=((word>>5)&31) as usize;
        if reg==31 {return None;}
        return Some(QCompare{reg,
            immediate:(((word>>10)&0xfff) as u64)<<(((word>>22)&1)*12),
            is32: word&0x8000_0000==0});
    }
    // CMP Xn/Wn,Xm/Wm, LSL #0. Right operand must be a singleton.
    if word & 0x7f20_fc1f == 0x6b00_001f {
        let reg=((word>>5)&31) as usize;
        let rhs=((word>>16)&31) as usize;
        if reg==31 {return None;}
        let is32=word&0x8000_0000==0;
        let immediate=state.read(rhs)?.exact()?;
        if is32 && immediate>u32::MAX as u64 {return None;}
        return Some(QCompare{reg,immediate,is32});
    }
    None
}
fn q_restrict(current:Option<QInterval>,min:u64,max:u64) -> Option<QInterval> {
    if min>max {return None;}
    let v=current.unwrap_or(QInterval{lo:0,hi:u64::MAX});
    let lo=v.lo.max(min); let hi=v.hi.min(max);
    (lo<=hi).then_some(QInterval{lo,hi})
}
// Returns None for an impossible CFG edge. All conditions not represented
// precisely are intentionally left unrefined, never discarded.
fn q_condition(state:&QState,reg:usize,value:u64,is32:bool,condition:u8) -> Option<QState> {
    let max=if is32 {u32::MAX as u64}else{u64::MAX};
    // Testing Wn constrains only the low 32 bits of Xn. Never narrow a
    // potentially wider Xn value to the low-word comparison interval.
    if is32 && state.read(reg).map(|v|v.hi>max).unwrap_or(true) {
        return Some(state.clone());
    }
    if value>max {return Some(state.clone());}
    let known=q_restrict(state.read(reg),0,max)?;
    let changed=match condition {
        0 => q_restrict(Some(known),value,value),                // EQ
        1 => {                                                  // NE
            if known.lo==known.hi && known.lo==value {None}
            else if known.lo==value {q_restrict(Some(known),value.saturating_add(1),max)}
            else if known.hi==value {q_restrict(Some(known),0,value.saturating_sub(1))}
            else {Some(known)}
        },
        2 => q_restrict(Some(known),value,max),                  // HS / CS
        3 => q_restrict(Some(known),0,value.saturating_sub(1)).filter(|_|value!=0), // LO / CC
        8 => q_restrict(Some(known),value.saturating_add(1),max).filter(|_|value!=max), // HI
        9 => q_restrict(Some(known),0,value),                    // LS
        _ => Some(known),
    }?;
    let mut result=state.clone();
    result.write(reg,Some(changed));
    Some(result)
}
fn q_edge(state:&QState,block:&Block,instructions:&[(u32,u64)],is_taken:bool) -> Option<QState> {
    if block.successors.len()!=2 {return Some(state.clone());}
    let &(last,_) = instructions.last()?;
    if last & 0xff00_0010 == 0x5400_0000 {
        // B.cond. Require CMP immediately before the branch, otherwise NZCV
        // may have come from any unmodeled instruction or predecessor.
        if instructions.len()<2 {return Some(state.clone());}
        let cmp=q_compare(instructions[instructions.len()-2].0,state);
        if let Some(cmp)=cmp {
            let cond=(last&15) as u8;
            let actual=if is_taken {cond} else {cond^1};
            return q_condition(state,cmp.reg,cmp.immediate,cmp.is32,actual);
        }
        return Some(state.clone());
    }
    if last & 0x7e00_0000 == 0x3400_0000 {
        // CBZ/CBNZ tests only the named register, independently of NZCV.
        let reg=(last&31) as usize;
        let is32=last & 0x8000_0000==0;
        let notzero=last & 0x0100_0000!=0;
        let condition=if (notzero==is_taken) {1} else {0};
        return q_condition(state,reg,0,is32,condition);
    }
    Some(state.clone())
}

// A narrow range may grow by one on every loop iteration. Waiting for the
// 4096-value span limit to be reached can take hundreds of thousands of
// transfers on a large CFG. Delayed widening promotes ONLY a changing
// register fact to unknown (the top of our lattice), never to a guessed bound.
// Keep enough exact joins to preserve the guarded 32-iteration fixture.
const Q_WIDEN_AFTER: usize = 128;
fn q_widen(previous:&QState, joined:&mut QState) -> usize {
    let mut invalidated=0;
    for reg in 0..31 {
        if previous.x[reg] != joined.x[reg] && joined.x[reg].is_some() {
            joined.x[reg]=None;
            invalidated+=1;
        }
    }
    invalidated
}
struct QSolution { before: Vec<Option<QState>>, visits:usize, widened_registers:usize }
fn q_solve(graph:&[Block],start:u64,code:&[u8]) -> Result<QSolution,String> {
    if graph.is_empty() || graph.len()>2048 {return Err("invalid bounds CFG size".into());}
    let instructions=df_compile_blocks(graph,start,code)?;
    let lookup=graph.iter().enumerate().map(|(i,b)|(b.start,i))
        .collect::<BTreeMap<u64,usize>>();
    let mut before=vec![None;graph.len()];
    let mut after=vec![None;graph.len()];
    before[0]=Some(QState::entry());
    let mut q=VecDeque::from([0_usize]);
    let mut queued=vec![false;graph.len()]; queued[0]=true;
    let mut updates=vec![0_usize;graph.len()];
    let mut widened_registers=0_usize;
    let mut visits=0;
    while let Some(at)=q.pop_front() {
        queued[at]=false;
        visits+=1;
        if visits>100_000 {return Err("bounds analysis iteration cap exceeded".into());}
        let Some(mut out)=before[at].clone() else {continue};
        for &(word,pc) in &instructions[at] {q_step(&mut out,word,pc);}
        if after[at].as_ref()==Some(&out) {continue;}
        after[at]=Some(out.clone());
        for (edge,&successor) in graph[at].successors.iter().enumerate() {
            let Some(&next)=lookup.get(&successor) else {continue;};
            let Some(edge_out)=q_edge(&out,&graph[at],&instructions[at],edge==0) else {continue;};
            let mut merged=if let Some(previous)=&before[next] {
                q_join(previous,&edge_out)
            } else {edge_out};
            if before[next].as_ref()!=Some(&merged) {
                updates[next]=updates[next].saturating_add(1);
                // On an expanding loop, a register may otherwise require
                // thousands of distinct intervals. Widening to unknown is
                // a sound over-approximation: no bounds claim is invented.
                if updates[next] > Q_WIDEN_AFTER {
                    if let Some(previous)=&before[next] {
                        widened_registers+=q_widen(previous,&mut merged);
                    }
                }
                if before[next].as_ref()!=Some(&merged) {
                    before[next]=Some(merged);
                    if !queued[next] {queued[next]=true;q.push_back(next);}
                }
            }
        }
    }
    Ok(QSolution{before,visits,widened_registers})
}

fn q_index(state:&QState,access:XAccess) -> Option<QInterval> {
    let Some((reg,option,scale))=access.index else {return Some(QInterval::one(0));};
    let value=state.read(reg)?;
    // Do not turn negative signed indices into large positive values.
    let limit=match option {
        2 => u32::MAX as u64, // UXTW
        3 => i64::MAX as u64, // UXTX, only proven nonnegative ranges
        6 => i32::MAX as u64, // SXTW, only when sign is known clear
        7 => i64::MAX as u64, // SXTX, only when sign is known clear
        _ => return None,
    };
    let value=value.within(limit)?;
    Some(QInterval{lo:value.lo.checked_mul(scale as u64)?,
        hi:value.hi.checked_mul(scale as u64)?})
}
fn q_frame_range(origin:&PState,indices:&QState,access:XAccess) -> Option<(i64,i64)> {
    let POrigin::Stack(base)=origin.read(access.base,true) else {return None;};
    let POrigin::Stack(sp)=origin.sp else {return None;};
    // The local frame is [current SP, entry SP). This proves only that bytes
    // are inside active stack storage, not that they belong to an array.
    if sp>=0 || sp < -M_STACK_LIMIT {return None;}
    let offset=q_index(indices,access)?;
    let start=i64::try_from((base as i128).checked_add(offset.lo as i128)?).ok()?;
    let end=i64::try_from((base as i128).checked_add(offset.hi as i128)?
        .checked_add(access.size as i128)?).ok()?;
    if start>=sp && end<=0 && start<end {Some((start,end))}else{None}
}

pub fn bounds_report(info:&BinaryInfo,address:u64) -> Result<String,String> {
    let (func,graph)=function_graph(info,address)?;
    let code=info.bytes_for(func);
    let bounds=q_solve(&graph,func.address,code)?;
    let provenance=p_solve(&graph,func.address,code)?;
    let compiled=p_compiled(&graph,func.address,code)?;
    let mut count=0_usize;
    let mut ranged=0_usize;
    let mut frame=0_usize;
    let mut rooted=0_usize;
    let mut lines=Vec::new();
    for (bi,instructions) in compiled.iter().enumerate() {
        let (Some(mut vals),Some(mut roots))=(bounds.before[bi].clone(),provenance.before[bi].clone())
            else {continue;};
        for &op in instructions {
            if let Some(access)=x_access(op.word) {
                count+=1;
                let origin=roots.read(access.base,true);
                rooted+=usize::from(origin.rooted());
                let index=q_index(&vals,access);
                ranged+=usize::from(index.is_some());
                let proved=q_frame_range(&roots,&vals,access);
                frame+=usize::from(proved.is_some());
                if lines.len()<100 {
                    let label=p_display(origin).unwrap_or_else(||
                        format!("x{}",access.base));
                    let span=match index {
                        Some(r) if r.lo==r.hi=>format!("index byte offset {}",r.lo),
                        Some(r)=>format!("index byte offset {}..={}",r.lo,r.hi),
                        None=>"index range unknown".into(),
                    };
                    let proof=match proved {
                        Some((a,b))=>format!("WITHIN ACTIVE FRAME entry_sp{a:+}..entry_sp{b:+}"),
                        None=>"frame bounds NOT proven".into(),
                    };
                    lines.push(format!("0x{:x}: {} {}B  base={label}; {span}; {proof}",
                        op.pc,if access.store {"store"}else{"load"},access.size));
                }
            }
            q_step(&mut vals,op.word,op.pc);
            p_step(&mut roots,op);
        }
    }
    let mut result=format!("Epoxite v0.q AArch64 conservative index and stack-frame bounds\n\
        function: {} @ 0x{:x} ({} bytes)\n\
        basic blocks: {}\nrange-solver visits: {}\n\
        register facts widened to unknown: {}\n\
        indexed/post-index accesses: {count}\n\
        rooted base origins: {rooted}\n\
        accesses with bounded byte-offset ranges: {ranged}\n\
        accesses within proven active stack-frame limits: {frame}\n\
        source-level array/object bounds proven: 0 (not inferred by this pass)\n\
        Bounds are conservative: unmodeled effects, wraparound, or uncertain joins\n\
        widen ranges to unknown. Frame containment DOES NOT prove array bounds,\n\
        alias freedom, initialized values, or that Rust indexing is safe.\n\n",
        func.name,func.address,func.size,graph.len(),bounds.visits,bounds.widened_registers);
    for line in lines {result.push_str(&line);result.push('\n');}
    if count>100 {result.push_str("... further accesses omitted\n");}
    Ok(result)
}

#[cfg(test)]
mod bounds_tests {
    use super::*;
    fn run(words:&[u32]) -> (Vec<Block>,Vec<u8>,QSolution) {
        let bytes=words.iter().flat_map(|w|w.to_le_bytes()).collect::<Vec<_>>();
        let func=Function{name:"fixture".into(),address:0,offset:0,size:bytes.len()};
        let graph=blocks(&func,&bytes).unwrap();
        let solved=q_solve(&graph,0,&bytes).unwrap();
        (graph,bytes,solved)
    }
    #[test]
    fn union_and_unknown_do_not_create_narrower_bounds() {
        let mut a=QState::entry();let mut b=QState::entry();
        a.x[1]=Some(QInterval{lo:2,hi:3});
        b.x[1]=Some(QInterval{lo:5,hi:8});
        assert_eq!(q_join(&a,&b).x[1],Some(QInterval{lo:2,hi:8}));
        b.x[1]=None;
        assert_eq!(q_join(&a,&b).x[1],None);
        b.x[1]=Some(QInterval{lo:9000,hi:9010});
        assert_eq!(q_join(&a,&b).x[1],None);
    }
    #[test]
    fn unsigned_condition_refines_only_justified_edges() {
        let s=QState::entry();
        // CMP X9,#12 constrains the entire 64-bit register, even if its
        // incoming value is unknown. The unsigned branch conditions are
        // therefore allowed to refine both edges.
        assert_eq!(q_condition(&s,9,12,false,3).unwrap().x[9],
            Some(QInterval{lo:0,hi:11}));
        assert_eq!(q_condition(&s,9,12,false,2).unwrap().x[9],
            Some(QInterval{lo:12,hi:u64::MAX}));
        // CMP W9,#12 examines only the low 32 bits of X9. If the upper
        // word is unknown, it is unsound to narrow the full X9 interval.
        assert_eq!(q_condition(&s,9,12,true,3),Some(s.clone()));
        assert_eq!(q_condition(&s,9,12,true,2),Some(s.clone()));
        // If a preceding W-register write has proved X9 zero-extended,
        // both sides of a 32-bit comparison can be refined safely.
        let mut bounded=QState::entry();
        bounded.x[9]=Some(QInterval{lo:0,hi:u32::MAX as u64});
        assert_eq!(q_condition(&bounded,9,12,true,3).unwrap().x[9],
            Some(QInterval{lo:0,hi:11}));
        assert_eq!(q_condition(&bounded,9,12,true,2).unwrap().x[9],
            Some(QInterval{lo:12,hi:u32::MAX as u64}));
        bounded.x[9]=Some(QInterval::one(12));
        assert!(q_condition(&bounded,9,12,true,3).is_none());
        assert_eq!(q_condition(&bounded,9,12,true,0).unwrap().x[9],
            Some(QInterval::one(12)));
    }
    #[test]
    fn wraparound_is_not_mistaken_for_a_small_interval() {
        let almost=Some(QInterval{lo:u64::MAX-1,hi:u64::MAX});
        assert_eq!(q_arith(almost,1,false,u64::MAX),None);
        assert_eq!(q_arith(Some(QInterval{lo:0,hi:3}),1,true,u64::MAX),None);
    }
    #[test]
    fn delayed_widening_cannot_fabricate_a_bound() {
        let mut previous=QState::entry();
        previous.x[8]=Some(QInterval{lo:0,hi:128});
        previous.x[19]=Some(QInterval::one(24));
        let mut joined=previous.clone();
        joined.x[8]=Some(QInterval{lo:0,hi:129});
        assert_eq!(q_widen(&previous,&mut joined),1);
        assert_eq!(joined.x[8],None); // unknown is more conservative
        assert_eq!(joined.x[19],Some(QInterval::one(24)));
    }
    #[test]
    fn large_multi_block_loop_converges_before_the_cap() {
        // 40 unconditional branch blocks make the old 4000-iteration
        // ascending interval chain exceed 100000 visits. The new delayed
        // widening must terminate while treating the loop value as unknown.
        // A64 encodings verified with Clang's AArch64 assembler.
        let mut words=vec![0xd280_0008_u32]; // MOV X8,#0
        words.extend(std::iter::repeat_n(0x1400_0001_u32,40)); // B +4
        words.push(0x9100_0508); // ADD X8,X8,#1
        words.push(0xf13e_811f); // CMP X8,#4000
        let pc_index=words.len() as i32;
        let disp=1_i32-pc_index; // back to first B
        words.push(0x5400_0003 | (((disp as u32)&0x7ffff)<<5)); // B.LO
        words.push(0xd65f_03c0); // RET
        let (graph,_,solved)=run(&words);
        assert!(graph.len()>=40);
        assert!(solved.visits<100_000);
        assert!(solved.widened_registers>0);
        let header=graph.iter().position(|b|b.start==4).unwrap();
        assert_eq!(solved.before[header].as_ref().unwrap().x[8],None);
    }
    #[test]
    fn stack_frame_is_not_same_as_array_object_bounds() {
        let mut p=PState::entry();
        p.sp=POrigin::Stack(-32);
        p.x[19]=POrigin::Stack(-32);
        let mut q=QState::entry();
        q.x[9]=Some(QInterval{lo:0,hi:15});
        // STRB W2,[X19,X9] uses one byte, no implicit allocation proof.
        let access=x_access(0x3829_6a62).unwrap();
        assert_eq!(access.base,19);
        assert_eq!(q_frame_range(&p,&q,access),Some((-32,-16)));
        q.x[9]=Some(QInterval{lo:0,hi:64});
        assert_eq!(q_frame_range(&p,&q,access),None);
    }
    #[test]
    fn masked_index_is_bounded_even_for_unknown_input() {
        let mut s=QState::entry();
        // Assembler-verified AND X9,X0,#15 encoding.
        let word=0x9240_0c09_u32;
        assert_eq!(q_decode_mask(word),Some(15));
        q_step(&mut s,word,0);
        assert_eq!(s.x[9],Some(QInterval{lo:0,hi:15}));
    }
    #[test]
    fn assembler_verified_masked_stack_access_is_within_frame() {
        // clang -target aarch64-linux-gnu -c: sub sp,#32; mov x19,sp;
        // and x9,x0,#15; strb w2,[x19,x9]; ldrb w0,[x19,x9]; restore; ret.
        let words:[u32;7]=[0xd100_83ff,0x9100_03f3,0x9240_0c09,
            0x3829_6a62,0x3869_6a60,0x9100_83ff,0xd65f_03c0];
        let (graph,bytes,range)=run(&words);
        let provenance=p_solve(&graph,0,&bytes).unwrap();
        let mut q=range.before[0].clone().unwrap();
        let mut p=provenance.before[0].clone().unwrap();
        for (i,&word) in words.iter().enumerate() {
            if i==3 || i==4 {
                let a=x_access(word).unwrap();
                assert_eq!(q_index(&q,a),Some(QInterval{lo:0,hi:15}));
                assert_eq!(q_frame_range(&p,&q,a),Some((-32,-16)));
            }
            let op=PInstruction{word,pc:(i*4) as u64,
                writes:ssa_register_effects(word,(i*4) as u64).0,
                full_unknown:ssa_register_effects(word,(i*4) as u64).1};
            q_step(&mut q,word,op.pc);
            p_step(&mut p,op);
        }
    }
    #[test]
    fn guard_refines_loop_carried_array_index() {
        // Assembler-verified loop: for index in 0..32 { sp[index]=0; }.
        let words:[u32;8]=[0xd101_03ff,0xd280_0008,0x3828_6bff,
            0x9100_0508,0xf100_811f,0x54ff_ffa3,0x9101_03ff,0xd65f_03c0];
        let (graph,bytes,range)=run(&words);
        let provenance=p_solve(&graph,0,&bytes).unwrap();
        let header=graph.iter().position(|b|b.start==8).unwrap();
        let q=range.before[header].clone().unwrap();
        let p=provenance.before[header].clone().unwrap();
        assert_eq!(q.x[8],Some(QInterval{lo:0,hi:31}));
        assert_eq!(q_frame_range(&p,&q,x_access(words[2]).unwrap()),Some((-64,-32)));
    }
    #[test]
    fn word_comparison_does_not_constrain_unknown_high_word() {
        let s=QState::entry();
        assert_eq!(q_condition(&s,9,10,true,3),Some(s.clone()));
        let mut wide=s.clone();wide.x[9]=Some(QInterval::one(1_u64<<40));
        assert_eq!(q_condition(&wide,9,10,true,3),Some(wide));
    }
    #[test]
    fn proof_requires_known_active_sp_and_exact_stack_base() {
        let mut p=PState::entry();
        p.x[19]=POrigin::Stack(-64);
        let mut q=QState::entry();q.x[9]=Some(QInterval{lo:0,hi:15});
        let access=x_access(0x3829_6a62).unwrap();
        assert_eq!(q_frame_range(&p,&q,access),None);
        p.sp=POrigin::Stack(-64);
        assert!(q_frame_range(&p,&q,access).is_some());
        p.x[19]=POrigin::StackDynamic;
        assert_eq!(q_frame_range(&p,&q,access),None);
    }
}

