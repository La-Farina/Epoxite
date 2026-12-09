// Epoxite v0.n: bounded symbolic memory addressing and an independently
// verified scaled-index induction-loop lowering. Included within the A64 flow
// module to share CFG, register versions, and indexed-load decoding.
// This is *not* full alias analysis, value ranges, or source-level type proof.

fn n_branch(word: u32, at: usize, bits: u32) -> Option<usize> {
    let raw = (word >> 5) & ((1_u32 << bits) - 1);
    let signed = ((raw << (32 - bits)) as i32) >> (32 - bits);
    usize::try_from((at as i64).checked_add(signed as i64)?).ok()
}

fn n_mov_zr(word: u32) -> Option<usize> {
    ((word & !31_u32) == 0xaa1f_03e0).then_some((word & 31) as usize)
}

fn n_mov_x0(word: u32) -> Option<usize> {
    (word & 0xffe0_ffff == 0xaa00_03e0).then_some(((word >> 16) & 31) as usize)
}

fn n_add_one(word: u32, reg: usize) -> bool {
    (word & 0xffc0_0000) == 0x9100_0000 &&
    ((word >> 22) & 3) == 0 &&
    ((word >> 10) & 0xfff) == 1 &&
    (word & 31) as usize == reg &&
    ((word >> 5) & 31) as usize == reg
}

// AAPCS64: X0 is pointer, X1 is count. This matcher requires exact
// instruction semantics, including zero path, destination aliases, comparison,
// branch targets, 32-bit zero-extending load, MADD and wraparound arithmetic.
// It accepts arbitrary scratch register numbers and never uses the symbol name.
pub fn recover_indexed_reduction(bytes: &[u8], name: &str) -> Option<String> {
    if bytes.len() != 13 * 4 || !name.bytes().all(|c|
        c.is_ascii_alphanumeric() || c == b'_') ||
        name.bytes().next()?.is_ascii_digit() || name.is_empty() { return None; }
    let w = bytes.chunks_exact(4).map(|p|
        u32::from_le_bytes(p.try_into().expect("four bytes"))).collect::<Vec<_>>();
    if w[0] & 0xff00_001f != 0xb400_0001 || n_branch(w[0],0,19)? != 10 {
        return None;
    }
    let index = n_mov_zr(w[1])?;
    let total = n_mov_zr(w[2])?;
    if index == total || index < 2 || total < 2 || index == 31 || total == 31 {
        return None;
    }
    let load = x_access(w[3])?;
    let element = load.rt;
    if load.store || load.size != 4 || load.base != 0 ||
       load.index != Some((index,3,4)) ||
       element < 2 || element == index || element == total || element == 31 {
        return None;
    }
    // MADD Xtotal, Xindex, Xelement, Xtotal; all terms are 64-bit.
    let madd = w[4];
    if madd & 0xffe0_8000 != 0x9b00_0000 ||
       (madd & 31) as usize != total ||
       ((madd >> 5) & 31) as usize != index ||
       ((madd >> 16) & 31) as usize != element ||
       ((madd >> 10) & 31) as usize != total { return None; }
    if !n_add_one(w[5],index) { return None; }
    // CMP X1, Xindex = SUBS XZR, X1, Xindex, LSL #0.
    let compare = w[6];
    if compare & 0xffe0_fc1f != 0xeb00_001f ||
       ((compare >> 5) & 31) != 1 ||
       ((compare >> 16) & 31) as usize != index { return None; }
    // B.NE back to the indexed load, not a different instruction.
    if w[7] & 0xff00_001f != 0x5400_0001 || n_branch(w[7],7,19)? != 3 {
        return None;
    }
    if n_mov_x0(w[8])? != total || w[9] != 0xd65f_03c0 ||
       n_mov_zr(w[10])? != total || n_mov_x0(w[11])? != total ||
       w[12] != 0xd65f_03c0 { return None; }
    Some(format!("/// # Safety\n\
         /// `data_addr` must point to `len` initialized u32 elements.\n\
         /// The entire array must remain readable for this call.\n\
         pub unsafe fn {name}(data_addr: u64, len: u64) -> u64 {{\n\
         \x20   let data = data_addr as usize as *const u32;\n\
         \x20   let mut total = 0_u64;\n\
         \x20   for index in 0..len {{\n\
         \x20       let element = unsafe {{ data.wrapping_add(index as usize).read_unaligned() }} as u64;\n\
         \x20       total = total.wrapping_add(index.wrapping_mul(element));\n\
         \x20   }}\n\
         \x20   total\n\
         }}\n"))
}

// Decode the expression *used by the memory instruction*. Even if origin
// tracking fails, the register/extension/scale parts are architecturally
// certain; the value or bounds of the register must remain unproven.
fn n_index_expression(reg: usize, option: u8, scale: usize, definition: SsaDef) -> String {
    let ext = match option {
        2 => "uxtw", 3 => "uxtx", 6 => "sxtw", 7 => "sxtx", _ => "unknown",
    };
    let version = ssa_version(definition);
    if scale == 1 { format!("{ext}(x{reg}@{version})") }
    else { format!("{ext}(x{reg}@{version}) * {scale}") }
}

fn n_base_expression(base: usize, value: DfValue, definition: SsaDef) -> (String,bool) {
    if let Some(text) = df_display_value(value) {
        let anchored = matches!(value, DfValue::StackOffset(_) |
            DfValue::Argument(_) | DfValue::ArgumentOffset(_,_) | DfValue::ImageAddress(_));
        (text,anchored)
    } else {
        (format!("{}@{}",if base==31 {"sp".to_string()} else {format!("x{base}")},
            ssa_version(definition)), false)
    }
}

/// The symbolic report separates verified addressing syntax from inferred
/// register origins. In particular, unproven bounds are NEVER labelled safe
/// stack-array subscripts or promoted to known byte values.
pub fn symbolic_arrays_report(info: &BinaryInfo, address: u64) -> Result<String,String> {
    let (func,graph) = function_graph(info,address)?;
    let bytes = info.bytes_for(func);
    let compiled = df_compile_blocks(&graph,func.address,bytes)?;
    let facts = df_solve(&graph,func.address,bytes)?;
    let versions = ssa_solve(&graph,func.address,bytes)?;
    let origins = p_solve(&graph,func.address,bytes)?;
    let mut accesses = 0_usize;
    let mut rooted = 0_usize;
    let mut frame_indexed = 0_usize;
    let mut fully_concrete = 0_usize;
    let mut annotations = Vec::new();
    for (i,instructions) in compiled.iter().enumerate() {
        let (Some(mut state),Some(mut defs),Some(mut origin_state)) =
            (facts.before[i].clone(),versions.before[i],origins.before[i].clone()) else {
            continue;
        };
        for &(word,pc) in instructions {
            if let Some(access) = x_access(word) {
                accesses += 1;
                let (mut base,mut proved) = n_base_expression(access.base,state.read(access.base,true),defs[
                    if access.base==31 {31} else {access.base}]);
                let origin = origin_state.read(access.base,true);
                if origin.rooted() {
                    base = p_display(origin).expect("rooted origins always have a label");
                    proved = true;
                }
                rooted += usize::from(proved);
                let address_text = if let Some(at) = x_stack_address(&state,access)
                    .or_else(||p_stack_address(&origin_state,access)) {
                    fully_concrete += 1;
                    format!("entry_sp{at:+} [proven frame offset]")
                } else if let Some((r,option,scale)) = access.index {
                    let idx = n_index_expression(r,option,scale,defs[r]);
                    if origin.frame() {
                        frame_indexed += 1;
                    }
                    format!("{base} + {idx} [bounds not proven]")
                } else {
                    format!("{base} [post-update {:+}; bounds not proven]",access.post.unwrap_or(0))
                };
                if annotations.len() < 96 {
                    annotations.push(format!("0x{pc:x}: {} {}B  {address_text}",
                        if access.store {"store"} else {"load"},access.size));
                }
            }
            // Reaching-definition versions advance on every architectural
            // GPR/SP write. Unsupported instructions conservatively assign
            // versions to all possibly affected registers.
            let (effects,full_unknown) = ssa_register_effects(word,pc);
            for (r,slot) in defs.iter_mut().enumerate() {
                if (effects >> r) & 1 != 0 { *slot=SsaDef::Instruction(pc); }
            }
            let before_base = x_access(word).map(|a|(a,state.read(a.base,true)));
            df_step(&mut state,word,pc,&mut DfStats::default());
            p_step(&mut origin_state,PInstruction {word,pc,writes:effects,full_unknown});
            if let Some((access,before)) = before_base {
                if let Some(step) = access.post {
                    state.write(access.base,x_base_after(before,step),true);
                }
            }
        }
    }
    let mut result = format!("Epoxite v0.o symbolic scalar array addresses\n\
        function: {} @ 0x{:x} ({} bytes)\n\
        indexed/post-index accesses: {accesses}\n\
        accesses with proven base origins: {rooted}\n\
        frame-rooted, variable-index accesses: {frame_indexed}\n\
        fully concrete stack accesses: {fully_concrete}\n\
        Address syntax is decoded from instructions; unknown register origins,\n\
        loop bounds, aliasing and allocation sizes are NOT inferred.\n\n",
        func.name,func.address,func.size);
    for line in annotations { result.push_str(&line);result.push('\n'); }
    Ok(result)
}

#[cfg(test)]
mod symbolic_tests {
    use super::*;
    const WEIGHTED: [u32;13] = [
        0xb400_0141,0xaa1f_03e9,0xaa1f_03e8,0xb869_780a,
        0x9b0a_2128,0x9100_0529,0xeb09_003f,0x54ff_ff81,
        0xaa08_03e0,0xd65f_03c0,0xaa1f_03e8,0xaa08_03e0,0xd65f_03c0,
    ];
    fn raw(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    #[test]
    fn recovers_independent_clang_optimized_weighted_array_loop() {
        let recovered = recover_indexed_reduction(&raw(&WEIGHTED),"raw_entry").unwrap();
        assert!(recovered.contains("index.wrapping_mul(element)"));
        assert!(recovered.contains("*const u32"));
        assert!(recovered.contains("pub unsafe fn raw_entry(data_addr: u64, len: u64) -> u64"));
    }
    #[test]
    fn rejects_changed_stride_register_width_and_branches() {
        let mut v=WEIGHTED;
        v[3] ^= 0x1000; // removes LSL #2 scaling
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
        v=WEIGHTED;
        v[4] ^= 0x8000; // changes MADD to MSUB
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
        v=WEIGHTED;
        v[7] ^= 0x20; // wrong loop target
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
        v=WEIGHTED;
        v[3] = 0x9400_0000; // BL, cannot recover
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
    }
    #[test]
    fn rejects_unsafe_aliases_and_wrong_empty_path() {
        let mut v=WEIGHTED;
        v[1] = v[2]; // index and accumulator would alias
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
        v=WEIGHTED;
        v[10] ^= 1; // wrong zero-path initialization
        assert!(recover_indexed_reduction(&raw(&v),"raw_entry").is_none());
        assert!(recover_indexed_reduction(&raw(&WEIGHTED),"not-valid").is_none());
        assert!(recover_indexed_reduction(&raw(&WEIGHTED[..12]),"raw_entry").is_none());
    }
    #[test]
    fn reports_signed_and_scaled_symbolic_index_with_precise_version() {
        let got = n_index_expression(9,3,4,SsaDef::Phi(0x100));
        assert!(got.contains("uxtx(x9@phi@0x100) * 4"));
        let (base,known) = n_base_expression(19,DfValue::StackOffset(-192),SsaDef::Entry);
        assert_eq!(base,"entry_sp-192");
        assert!(known);
        let (_,unknown) = n_base_expression(19,DfValue::Unknown,SsaDef::Entry);
        assert!(!unknown);
    }
}
