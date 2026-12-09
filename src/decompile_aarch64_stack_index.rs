// Epoxite v0.o: readable source for a completely verified, stack-local byte
// store/reload through an explicitly bounded masked index. This matcher is
// deliberately narrow: it rejects any extra instruction, side effect, change
// of addressing mode, or uncertainty about the local frame size.
fn o_valid_name(name: &str) -> bool {
    !name.is_empty() &&
    name.as_bytes().first().is_some_and(|c|c.is_ascii_alphabetic() || *c == b'_') &&
    name.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'_') &&
    !matches!(name,"as"|"async"|"await"|"break"|"const"|"continue"|
        "crate"|"dyn"|"else"|"enum"|"extern"|"false"|"fn"|"for"|
        "if"|"impl"|"in"|"let"|"loop"|"match"|"mod"|"move"|
        "mut"|"pub"|"ref"|"return"|"self"|"Self"|"static"|
        "struct"|"super"|"trait"|"true"|"type"|"unsafe"|
        "use"|"where"|"while"|"yield"|"try"|"gen")
}

pub fn recover_local_byte_array(bytes: &[u8], name: &str) -> Option<String> {
    if bytes.len() != 28 || !o_valid_name(name) { return None; }
    let words = bytes.chunks_exact(4).map(|p|
        u32::from_le_bytes(p.try_into().expect("four bytes"))).collect::<Vec<_>>();
    let w = &words;
    // SUB SP,SP,#size with an unshifted immediate and no flags.
    if w[0] & 0xffc0_03ff != 0xd100_03ff { return None; }
    let frame = ((w[0] >> 10) & 0xfff) as usize;
    if frame < 16 || frame > 256 || !frame.is_power_of_two() { return None; }
    // ADD Xbase,SP,#0.  Base must not overwrite the two input registers.
    if w[1] & !31_u32 != 0x9100_03e0 { return None; }
    let base = (w[1] & 31) as usize;
    if !(2..=30).contains(&base) { return None; }
    // AND Xindex,X0,#(frame-1), in the full-width A64 logical-immediate
    // encoding with N=1 and immr=0. This mathematically proves 0<=index<frame.
    if w[2] & 0xff80_0000 != 0x9200_0000 ||
       ((w[2] >> 5) & 31) != 0 || ((w[2] >> 16) & 63) != 0 ||
       ((w[2] >> 22) & 1) != 1 { return None; }
    let index = (w[2] & 31) as usize;
    if index < 2 || index == base || index == 31 { return None; }
    let nbits = ((w[2] >> 10) & 63) + 1;
    if nbits >= 32 || (1_usize << nbits) != frame { return None; }
    // STRB W1,[Xbase,Xindex] and LDRB W0,[Xbase,Xindex].  No alias,
    // sign-extension, writeback, or hidden instructions are permitted.
    let store = x_access(w[3])?;
    let load = x_access(w[4])?;
    if !store.store || store.rt != 1 || store.base != base ||
       store.index != Some((index,3,1)) || store.post.is_some() || store.size != 1 ||
       load.store || load.rt != 0 || load.base != base ||
       load.index != Some((index,3,1)) || load.post.is_some() || load.size != 1 { return None; }
    // ADD SP,SP,#size; RET X30. Anything else is an unknown side effect.
    if w[5] & 0xffc0_03ff != 0x9100_03ff ||
       ((w[5] >> 10) & 0xfff) as usize != frame ||
       w[6] != 0xd65f_03c0 { return None; }
    Some(format!("/// Recovered from a fully checked, bounded local byte-array access.\n\
         /// The original source variable names are unknown.\n\
         pub fn {name}(index: u64, value: u64) -> u64 {{\n\
         \x20   let at = (index & {}_u64) as usize;\n\
         \x20   let mut buffer = [0_u8; {frame}];\n\
         \x20   buffer[at] = value as u8;\n\
         \x20   u64::from(buffer[at])\n\
         }}\n",frame-1))
}

#[cfg(test)]
mod bounded_array_tests {
    use super::*;
    const CLANG16: [u32;7] = [
        0xd100_43ff,0x9100_03e8,0x9240_0c09,0x3829_6901,
        0x3869_6900,0x9100_43ff,0xd65f_03c0,
    ];
    const CLANG32: [u32;7] = [
        0xd100_83ff,0x9100_03e8,0x9240_1009,0x3829_6901,
        0x3869_6900,0x9100_83ff,0xd65f_03c0,
    ];
    fn to_bytes(words:&[u32]) -> Vec<u8> {
        words.iter().flat_map(|w|w.to_le_bytes()).collect()
    }
    #[test]
    fn recovers_independent_clang_stack_arrays_in_readable_rust() {
        let a=recover_local_byte_array(&to_bytes(&CLANG16),"raw_entry").unwrap();
        assert!(a.contains("pub fn raw_entry(index: u64, value: u64) -> u64"));
        assert!(a.contains("let mut buffer = [0_u8; 16]"));
        assert!(a.contains("buffer[at] = value as u8"));
        let b=recover_local_byte_array(&to_bytes(&CLANG32),"stack_index").unwrap();
        assert!(b.contains("[0_u8; 32]"));
        assert!(b.contains("index & 31_u64"));
    }
    #[test]
    fn requires_bounded_mask_and_matching_frame() {
        let mut bad=CLANG16;
        bad[2] ^= 0x400; // change AND mask
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
        bad=CLANG16; bad[0] ^= 0x400; // change frame allocation only
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
        bad=CLANG16; bad[5] ^= 0x400; // bad restoration
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
    }
    #[test]
    fn rejects_wrong_access_aliases_and_side_effects() {
        let mut bad=CLANG16;
        bad[3] ^= 0x20; // different base
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
        bad=CLANG16; bad[4] ^= 0x10000; // different index
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
        bad=CLANG16; bad[4]=0x9400_0000; // call
        assert!(recover_local_byte_array(&to_bytes(&bad),"x").is_none());
        assert!(recover_local_byte_array(&to_bytes(&CLANG16[..6]),"x").is_none());
        assert!(recover_local_byte_array(&to_bytes(&CLANG16),"bad-name").is_none());
    }
}
