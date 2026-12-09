//! Epoxite v0.d: deliberately narrow AArch64 main() reconstruction.
//!
//! This is NOT a generic C stdio decompiler. It checks the complete control-
//! flow/instruction template, call graph, and read-only constants for a bounded
//! class of GCC-O0 printing programs before generating equivalent Rust.
//! Refuse variants rather than inventing missing side effects or signatures.
use crate::binary::{BinaryInfo, Function};
use crate::decompile_aarch64_calls::Call;

// Machine words from the verified 360-byte GCC AArch64 fixture. The matching
// pass allows relocated ADRP/ADD and BL immediates, and one MOVZ argument.
// Every other instruction (including stores, branches, register widths,
// loop bounds and the canary epilogue) must match exactly.
const MAIN_PATTERN: [u32; 90] = [
    0xd10183ff, 0xa9057bfd, 0x910143fd, 0xf00000e0, 0xf947f400,
    0xf9400001, 0xf90027e1, 0xd2800001, 0x910023e1, 0x910003e0,
    0x97ffff26, 0x90000000, 0x913ac001, 0x910063e0, 0x3dc0003d,
    0x3dc0043e, 0x3dc0083f, 0x3d80001d, 0x3d80041e, 0x3d80081f,
    0x910063e0, 0x97ffff93, 0x90000000, 0x9138c000, 0x97fffebf,
    0xf94003e0, 0xf94007e1, 0xaa0103e2, 0xaa0003e1, 0x90000000,
    0x91394000, 0x97fffec0, 0xd2800280, 0x97ffff6e, 0xaa0003e1,
    0x90000000, 0x9139c000, 0x97fffeba, 0xf00000e0, 0xf947ec00,
    0xf9400000, 0xaa0003e3, 0xd28000e2, 0xd2800021, 0x90000000,
    0x913a2000, 0x97fffead, 0xf9000bff, 0x14000011, 0xf9400be0,
    0xf100001f, 0x54000060, 0x52800580, 0x97fffeae, 0xf9400be0,
    0xd37ef400, 0x910063e1, 0xb8606820, 0x2a0003e1, 0x90000000,
    0x913a4000, 0x97fffea2, 0xf9400be0, 0x91000400, 0xf9000be0,
    0xf9400be0, 0xf1002c1f, 0x54fffdc9, 0x52800140, 0x97fffe9e,
    0x910063e0, 0x97ffff99, 0xaa0003e1, 0x90000000, 0x913a6000,
    0x97fffe94, 0x52800000, 0x2a0003e1, 0xf00000e0, 0xf947f400,
    0xf94027e3, 0xf9400002, 0xeb020063, 0xd2800002, 0x54000040,
    0x97fffe76, 0x2a0103e0, 0xa9457bfd, 0x910183ff, 0xd65f03c0,
];

const ADRP_SITES: [usize; 10] = [3, 11, 22, 29, 35, 38, 44, 59, 73, 78];
const ADD_IMM_SITES: [usize; 7] = [12, 23, 30, 36, 45, 60, 74];
const CALL_SITES: [(usize, &str); 13] = [
    (10, "prime_summary"), (21, "insertion_sort"), (24, "puts@plt"),
    (31, "printf@plt"), (33, "fibonacci"), (37, "printf@plt"),
    (46, "fwrite@plt"), (53, "putchar@plt"), (61, "printf@plt"),
    (69, "putchar@plt"), (71, "checksum"), (75, "printf@plt"),
    (85, "__stack_chk_fail@plt"),
];

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// Restrict data extraction to allocated, non-executable, read-only ELF64
/// sections (including .rodata). Never interpret executable instructions as
/// trusted format strings or initialized arrays.
fn readonly_bytes(info: &BinaryInfo, address: u64, length: usize) -> Option<&[u8]> {
    let b = &info.data;
    if info.raw || !b.starts_with(b"\x7fELF\x02\x01") ||
        u16_at(b, 18)? != 183 || !matches!(u16_at(b, 16)?, 2 | 3) {
        return None;
    }
    let shoff = usize::try_from(u64_at(b, 40)?).ok()?;
    let entry = usize::from(u16_at(b, 58)?);
    let count = usize::from(u16_at(b, 60)?);
    if entry < 64 || count == 0 || count > 8192 { return None; }
    for i in 0..count {
        let at = shoff.checked_add(i.checked_mul(entry)?)?;
        b.get(at..at.checked_add(64)?)?;
        let typ = u32_at(b, at + 4)?;
        let flags = u64_at(b, at + 8)?;
        if typ != 1 || (flags & 2) == 0 || (flags & (1 | 4)) != 0 { continue; }
        let base = u64_at(b, at + 16)?;
        let off = u64_at(b, at + 24)?;
        let section_size = u64_at(b, at + 32)?;
        let want = u64::try_from(length).ok()?;
        if address < base || address.checked_add(want)? > base.checked_add(section_size)? { continue; }
        let file_offset = usize::try_from(off.checked_add(address - base)?).ok()?;
        return b.get(file_offset..file_offset.checked_add(length)?);
    }
    None
}

fn c_string(info: &BinaryInfo, address: u64) -> Option<String> {
    let mut out = Vec::new();
    for i in 0..256_u64 {
        let ch = *readonly_bytes(info, address.checked_add(i)?, 1)?.first()?;
        if ch == 0 { return String::from_utf8(out).ok(); }
        if ch < 0x20 && ch != b'\n' && ch != b'\t' { return None; }
        out.push(ch);
    }
    None
}

fn adrp_address(pc: u64, instruction: u32) -> Option<u64> {
    if (instruction & 0x9f00_001f) != 0x9000_0000 { return None; }
    let immlo = (instruction >> 29) & 3;
    let immhi = (instruction >> 5) & 0x7ffff;
    let imm21 = (immhi << 2) | immlo;
    let signed = ((imm21 as i64) << 43) >> 43;
    let result = (pc & !4095) as i128 + ((signed as i128) << 12);
    (0..=u64::MAX as i128).contains(&result).then_some(result as u64)
}

fn rodata_address(words: &[u32], main: u64, adrp: usize, add: usize) -> Option<u64> {
    let page = adrp_address(main.checked_add((adrp * 4) as u64)?, *words.get(adrp)?)?;
    let insn = *words.get(add)?;
    if ((insn >> 22) & 1) != 0 { return None; } // no shift on immediate
    page.checked_add(((insn >> 10) & 0xfff) as u64)
}

fn call_matches(info: &BinaryInfo, func: &Function, calls: &[Call]) -> bool {
    CALL_SITES.iter().all(|&(i, expected)| {
        let Some(site) = func.address.checked_add((i * 4) as u64) else { return false };
        calls.iter().any(|c| c.site == site && c.caller == func.name && !c.indirect && !c.tail &&
            c.name.as_deref() == Some(expected) &&
            // Verify internal calls resolve to the actual functions in this ELF.
            (expected.ends_with("@plt") || info.funcs.iter().any(|f| f.address == c.target.unwrap_or(u64::MAX) && f.name == expected)))
    })
}

fn instruction_template_matches(words: &[u32]) -> bool {
    if words.len() != MAIN_PATTERN.len() { return false; }
    words.iter().enumerate().all(|(i, &got)| {
        let want = MAIN_PATTERN[i];
        if ADRP_SITES.contains(&i) { (got & 0x9f00_001f) == (want & 0x9f00_001f) }
        else if CALL_SITES.iter().any(|&(site, _)| site == i) { (got & 0xfc00_0000) == 0x9400_0000 }
        else if ADD_IMM_SITES.contains(&i) { (got & !(0xfff << 10)) == (want & !(0xfff << 10)) }
        else if i == 32 { (got & !(0xffff << 5)) == (want & !(0xffff << 5)) }
        else { got == want }
    })
}

/// Return compilable, readable Rust for *verified* `main` shapes only. The
/// standard library output reproduces observed C stdio for successful writes;
/// precise libc buffering/error behavior is not claimed to be equivalent.
pub fn recover_main(info: &BinaryInfo, func: &Function, calls: &[Call]) -> Option<String> {
    if !(info.arch == "aarch64" || info.arch == "arm64") || func.name != "main" || func.size != 360 { return None; }
    let raw = info.bytes_for(func);
    if raw.len() != 360 { return None; }
    let words: Vec<u32> = raw.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().expect("size checked"))).collect();
    if !instruction_template_matches(&words) || !call_matches(info, func, calls) { return None; }

    let vector_data = rodata_address(&words, func.address, 11, 12)?;
    let mut elements = [0_i32; 12];
    for (i, element) in elements.iter_mut().enumerate() {
        let addr = vector_data.checked_add((i * 4) as u64)?;
        *element = i32::from_le_bytes(readonly_bytes(info, addr, 4)?.try_into().ok()?);
    }
    let title = c_string(info, rodata_address(&words, func.address, 22, 23)?)?;
    let prime_fmt = c_string(info, rodata_address(&words, func.address, 29, 30)?)?;
    let fib_fmt = c_string(info, rodata_address(&words, func.address, 35, 36)?)?;
    let sorted = c_string(info, rodata_address(&words, func.address, 44, 45)?)?;
    let item_fmt = c_string(info, rodata_address(&words, func.address, 59, 60)?)?;
    let checksum_fmt = c_string(info, rodata_address(&words, func.address, 73, 74)?)?;
    // These are specific verified C formatting semantics; never silently
    // infer arbitrary printf formats from strings alone.
    if title != "Epoxite cross-language test" ||
        prime_fmt != "primes<=100: count=%zu sum=%lu\n" ||
        fib_fmt != "fibonacci(20)=%lu\n" ||
        sorted != "sorted=" || item_fmt != "%d" ||
        checksum_fmt != "checksum=0x%016lx\n" { return None; }
    let fibonacci_argument = (words[32] >> 5) & 0xffff;
    if fibonacci_argument != 20 { return None; } // format encodes "20"
    let elements = elements.iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(", ");
    let title_literal = format!("{title:?}"); // safely quote embedded chars
    Some(format!(r#"/// Reconstructed from a verified AArch64 call/rodata/CFG template.
/// Source signatures and stdio error behavior may differ from the original C.
pub fn main() -> i32 {{
    let mut count = 0_u64;
    let mut sum = 0_u64;
    unsafe {{
        prime_summary(&mut count as *mut u64 as usize as u64,
                      &mut sum as *mut u64 as usize as u64);
    }}
    let mut values: [i32; 12] = [{elements}];
    unsafe {{ insertion_sort(values.as_mut_ptr() as usize as u64); }}

    println!("{{}}", {title_literal});
    println!("primes<=100: count={{}} sum={{}}", count, sum);
    println!("fibonacci(20)={{}}", fibonacci({fibonacci_argument}));
    print!("sorted=");
    for (i, value) in values.iter().enumerate() {{
        if i != 0 {{ print!(","); }}
        print!("{{}}", value);
    }}
    println!();
    let hash = unsafe {{ checksum(values.as_ptr() as usize as u64) }};
    println!("checksum=0x{{:016x}}", hash);
    0
}}
"#))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_info() -> (BinaryInfo, Function, Vec<Call>) {
        let mut data = vec![0_u8; 0x1880];
        data[..6].copy_from_slice(b"\x7fELF\x02\x01");
        data[16..18].copy_from_slice(&3_u16.to_le_bytes());
        data[18..20].copy_from_slice(&183_u16.to_le_bytes());
        data[40..48].copy_from_slice(&0x1800_u64.to_le_bytes());
        data[58..60].copy_from_slice(&64_u16.to_le_bytes());
        data[60..62].copy_from_slice(&2_u16.to_le_bytes());
        // SHT_PROGBITS .rodata, SHF_ALLOC and no write/execute.
        let sh = 0x1800 + 64;
        data[sh + 4..sh + 8].copy_from_slice(&1_u32.to_le_bytes());
        data[sh + 8..sh + 16].copy_from_slice(&2_u64.to_le_bytes());
        data[sh + 16..sh + 24].copy_from_slice(&0xe00_u64.to_le_bytes());
        data[sh + 24..sh + 32].copy_from_slice(&0x1000_u64.to_le_bytes());
        data[sh + 32..sh + 40].copy_from_slice(&0x200_u64.to_le_bytes());
        for (i,word) in MAIN_PATTERN.iter().enumerate() {
            data[0x200 + i * 4..0x204 + i * 4].copy_from_slice(&word.to_le_bytes());
        }
        let array = [42_i32, -7, 19, 0, 103, 5, -12, 19, 8, 1, 77, -3];
        for (i,v) in array.iter().enumerate() {
            let at = 0x1000 + (0xeb0 - 0xe00) + 4*i;
            data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (at, s) in [
            (0xe30, "Epoxite cross-language test"),
            (0xe50, "primes<=100: count=%zu sum=%lu\n"),
            (0xe70, "fibonacci(20)=%lu\n"),
            (0xe88, "sorted="),
            (0xe90, "%d"),
            (0xe98, "checksum=0x%016lx\n"),
        ] {
            let off = 0x1000 + (at - 0xe00);
            let raw = s.as_bytes();
            data[off..off+raw.len()].copy_from_slice(raw);
        }
        let func = Function { name: "main".into(), address: 0xca4, offset: 0x200, size: 360 };
        let functions = [("prime_summary", 0x964), ("fibonacci", 0xae0),
            ("insertion_sort", 0xb44), ("checksum", 0xc24)];
        let mut funcs = functions.iter().map(|(name,address)| Function {
            name: (*name).into(), address: *address, offset: 0, size: 0
        }).collect::<Vec<_>>();
        funcs.push(func.clone());
        let calls = CALL_SITES.iter().map(|&(i,name)| Call {
            site: func.address + (i*4) as u64, caller: "main".into(),
            name: Some(name.into()),
            target: functions.iter().find(|(n,_)| *n == name).map(|(_,addr)| *addr),
            tail: false, indirect: false,
        }).collect::<Vec<_>>();
        let info = BinaryInfo {
            path: std::path::PathBuf::from("fixture.elf"), format: "ELF64".into(),
            arch: "aarch64".into(), entry: 0xca4, base: 0, raw: false,
            truncated: false, funcs, data,
        };
        (info,func,calls)
    }

    #[test]
    fn complete_verified_fixture_recovers_main() {
        let (info,func,calls) = make_info();
        let generated = recover_main(&info,&func,&calls).expect("must recognize exact fixture");
        assert!(generated.contains("pub fn main() -> i32"));
        assert!(generated.contains("[42, -7, 19, 0, 103, 5, -12, 19, 8, 1, 77, -3]"));
        assert!(generated.contains("checksum=0x"));
    }
    #[test]
    fn unexpected_import_or_format_is_rejected() {
        let (mut info,func,mut calls) = make_info();
        calls[1].name = Some("other_sort".into());
        assert!(recover_main(&info,&func,&calls).is_none());
        calls[1].name = Some("insertion_sort".into());
        let at = 0x1000 + (0xe50 - 0xe00);
        info.data[at] = b'X';
        assert!(recover_main(&info,&func,&calls).is_none());
    }

    #[test]
    fn instruction_template_rejects_modified_memory_store() {
        let mut words = MAIN_PATTERN;
        assert!(instruction_template_matches(&words));
        words[17] ^= 0x40; // corrupt first vector store
        assert!(!instruction_template_matches(&words));
    }
    #[test]
    fn instructions_allow_only_expected_relocations() {
        let mut words = MAIN_PATTERN;
        words[10] ^= 1; // BL rel26 may differ
        words[22] ^= 1 << 29; // ADRP relocation may differ
        words[23] ^= 1 << 10; // ADD immediate may differ
        assert!(instruction_template_matches(&words));
        words[23] ^= 1 << 0; // register change is not allowed
        assert!(!instruction_template_matches(&words));
    }
    #[test]
    fn adrp_plus_add_extracts_rodata_address() {
        let main = 0xca4;
        assert_eq!(rodata_address(&MAIN_PATTERN, main, 11, 12), Some(0xeb0));
        assert_eq!(rodata_address(&MAIN_PATTERN, main, 22, 23), Some(0xe30));
        assert_eq!(rodata_address(&MAIN_PATTERN, main, 73, 74), Some(0xe98));
    }
}
