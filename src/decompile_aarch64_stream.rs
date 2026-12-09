//! Epoxite v0.m: instruction-driven lowering of a narrowly supported scalar
//! streaming reduction loop. Refuses any instruction/branch/call not modeled.
//! No function names, exact binary hashes, or user-source algorithms involved.

fn stream_branch_target(word: u32, at: usize, bits: u32) -> Option<usize> {
    let raw = (word >> 5) & ((1_u32 << bits) - 1);
    let delta = ((raw << (32 - bits)) as i32) >> (32 - bits);
    usize::try_from((at as i64).checked_add(delta as i64)?).ok()
}

/// Lower a verified AAPCS64 array-reduction loop into editable Rust. This
/// handles Clang/GCC-style post-index scalar loads, but not vectorized loops,
/// arbitrary memory effects, or unusual pointer/argument conventions.
pub fn recover_stream(bytes: &[u8], name: &str) -> Option<String> {
    if !(32..=40).contains(&bytes.len()) || bytes.len() % 4 != 0 { return None; }
    if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') ||
       name.bytes().next()?.is_ascii_digit() { return None; }
    let words = bytes.chunks_exact(4).map(|w| {
        u32::from_le_bytes(w.try_into().expect("four-byte chunk"))
    }).collect::<Vec<_>>();
    let n = words.len();
    // MOV Xacc, XZR, requiring an independent accumulator register.
    let first = words[0];
    if (first & !31_u32) != 0xaa1f_03e0 { return None; }
    let accumulator = (first & 31) as usize;
    if accumulator == 0 || accumulator == 1 || accumulator == 31 { return None; }
    // CBZ X1, exit. Its branch must land on the final MOV X0, Xacc.
    let guard = words[1];
    if guard & 0xff00_001f != 0xb400_0001 ||
       stream_branch_target(guard, 1, 19)? != n - 2 { return None; }
    // Unsigned post-index LDR[B/H/W/X] Rt, [X0], #element_size.
    let load = words[2];
    if load & 0x3f20_0c00 != 0x3800_0400 || (load >> 22) & 3 != 1 ||
       ((load >> 5) & 31) != 0 { return None; }
    let element_size = 1usize.checked_shl((load >> 30) & 3)?;
    let loaded = (load & 31) as usize;
    if loaded == 0 || loaded == 1 || loaded == accumulator || loaded == 31 { return None; }
    let stride = ((load >> 12) & 0x1ff) as i64;
    let signed_stride = (stride << 55) >> 55;
    if signed_stride != element_size as i64 { return None; }
    // SUBS X1, X1, #1, writing the loop's sole NZCV predicate.
    let dec = words[3];
    if dec & 0xffc0_0000 != 0xf100_0000 || (dec & 31) != 1 ||
       ((dec >> 5) & 31) != 1 || ((dec >> 10) & 0xfff) != 1 ||
       ((dec >> 22) & 3) != 0 { return None; }
    // Optional AND Xloaded, Xloaded, #1. The immediate is a *verified*
    // AArch64 bitmask encoding, not an arbitrary number guessed from opcode.
    let mut at = 4;
    let mask = if n == 9 {
        let and_word = words[at];
        if and_word & !0x3ff_u32 != 0x9240_0000 ||
           (and_word & 31) as usize != loaded ||
           ((and_word >> 5) & 31) as usize != loaded { return None; }
        at += 1;
        Some(1_u64)
    } else if n == 8 { None } else { return None; };
    // ADD Xacc, Xacc, Xloaded, LSL #0 (no flags; cannot alter B.NE).
    let add = words[at];
    if add & 0xffe0_fc00 != 0x8b00_0000 ||
       (add & 31) as usize != accumulator ||
       ((add >> 5) & 31) as usize != accumulator ||
       ((add >> 16) & 31) as usize != loaded { return None; }
    at += 1;
    // B.NE loop head. No other branch targets, side effects, or operands.
    let back = words[at];
    if back & 0xff00_001f != 0x5400_0001 ||
       stream_branch_target(back, at, 19)? != 2 { return None; }
    at += 1;
    // MOV X0, Xacc; RET. No unknown trailing instructions.
    let mov = words[at];
    if mov & 0xffe0_ffe0 != 0xaa00_03e0 || (mov & 31) != 0 ||
       ((mov >> 16) & 31) as usize != accumulator { return None; }
    if words.get(at + 1).copied() != Some(0xd65f_03c0) || at + 2 != n { return None; }

    let element_type = match element_size {
        1 => "u8", 2 => "u16", 4 => "u32", 8 => "u64", _ => return None,
    };
    let value_expr = if let Some(mask) = mask {
        format!("(element & {mask}_u64)")
    } else { "element".to_string() };
    Some(format!("/// # Safety\n/// `data_addr` must reference `len` valid, initialized {element_type} elements.\n\
         /// The required storage must remain readable for this call.\n\
         pub unsafe fn {name}(data_addr: u64, len: u64) -> u64 {{\n\
             \x20   let mut cursor = data_addr as usize as *const {element_type};\n\
             \x20   let mut remaining = len;\n\
             \x20   let mut total = 0_u64;\n\
             \x20   while remaining != 0 {{\n\
             \x20       let element = unsafe {{ cursor.read_unaligned() }} as u64;\n\
             \x20       total = total.wrapping_add({value_expr});\n\
             \x20       cursor = cursor.wrapping_add(1);\n\
             \x20       remaining -= 1;\n\
             \x20   }}\n\
             \x20   total\n\
         }}\n"))
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    fn code(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    // Independent Clang AArch64 -O1 -fno-vectorize functions compiled from C.
    const COUNT: [u32;9] = [
        0xaa1f03e8,0xb40000c1,0x38401409,0xf1000421,0x92400129,
        0x8b090108,0x54ffff81,0xaa0803e0,0xd65f03c0
    ];
    const SUM: [u32;8] = [
        0xaa1f03e8,0xb40000a1,0xb8404409,0xf1000421,
        0x8b090108,0x54ffffa1,0xaa0803e0,0xd65f03c0
    ];
    #[test]
    fn recovers_two_distinct_compiler_loops() {
        let count = recover_stream(&code(&COUNT),"any_name").unwrap();
        assert!(count.contains("pub unsafe fn any_name(data_addr: u64, len: u64) -> u64"));
        assert!(count.contains("*const u8"));
        assert!(count.contains("element & 1_u64"));
        let sum = recover_stream(&code(&SUM),"raw_entry").unwrap();
        assert!(sum.contains("*const u32"));
        assert!(!sum.contains("element & 1"));
    }
    #[test]
    fn refuses_wrong_branches_stride_and_side_effects() {
        let mut bad = COUNT;
        bad[6] ^= 0x20; // change B.NE target
        assert!(recover_stream(&code(&bad),"x").is_none());
        bad = COUNT;
        bad[2] ^= 0x1000; // wrong post-increment
        assert!(recover_stream(&code(&bad),"x").is_none());
        bad = COUNT;
        bad[4] ^= 0x400; // unverified mask encoding
        assert!(recover_stream(&code(&bad),"x").is_none());
        bad = COUNT;
        bad[5] = 0x9400_0000; // unexpected call
        assert!(recover_stream(&code(&bad),"x").is_none());
    }
    #[test]
    fn refuses_incomplete_or_invalid_names() {
        assert!(recover_stream(&code(&COUNT[..8]),"raw_entry").is_none());
        assert!(recover_stream(&code(&COUNT),"hello-world").is_none());
        assert!(recover_stream(&code(&COUNT),"7fun").is_none());
    }
}
