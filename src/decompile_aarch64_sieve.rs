//! Epoxite v0.b -- conservative AArch64 GCC -O0 sieve-shape lifting.
//!
//! This is a *bounded instruction-template recognizer*, not a general
//! control-flow decompiler. It validates every instruction and CFG edge of a
//! known loop shape before it can omit the compiler's stack-canary epilogue.
//! Binary layout relocation and the loop bound may vary within the checked
//! stack capacity. It never uses the symbol name to decide the algorithm.
//!
//! Unknown or differently compiled implementations return `None`.

/// The validated ARM64 template covers a stack-local byte sieve followed by
/// count-and-sum writes through two `u64` pointers. Its final BL is required
/// to resolve to `__stack_chk_fail` in the input ELF, never inferred from bytes.
const GCC_SIEVE: [u32; 95] = [
    0xd102c3ff, 0xa90a7bfd, 0x910283fd, 0xf90007e0, 0xf90003e1, 0xf00000e0,
    0xf947f400, 0xf9400001, 0xf9004fe1, 0xd2800001, 0xf9000bff, 0x14000008,
    0xf9400be0, 0x9100c3e1, 0x52800022, 0x38206822, 0xf9400be0, 0x91000400,
    0xf9000be0, 0xf9400be0, 0xf101901f, 0x54fffee9, 0x3900c3ff, 0x3900c7ff,
    0xd2800040, 0xf9000fe0, 0x14000018, 0xf9400fe0, 0x9100c3e1, 0x38606820,
    0x12000000, 0x7100001f, 0x540001e0, 0xf9400fe0, 0x9b007c00, 0xf90013e0,
    0x14000008, 0xf94013e0, 0x9100c3e1, 0x3820683f, 0xf94013e1, 0xf9400fe0,
    0x8b000020, 0xf90013e0, 0xf94013e0, 0xf101901f, 0x54fffee9, 0xf9400fe0,
    0x91000400, 0xf9000fe0, 0xf9400fe0, 0x9b007c00, 0xf101901f, 0x54fffcc9,
    0xf94007e0, 0xf900001f, 0xf94003e0, 0xf900001f, 0xf90017ff, 0x14000015,
    0xf94017e0, 0x9100c3e1, 0x38606820, 0x12000000, 0x7100001f, 0x54000180,
    0xf94007e0, 0xf9400000, 0x91000401, 0xf94007e0, 0xf9000001, 0xf94003e0,
    0xf9400001, 0xf94017e0, 0x8b000021, 0xf94003e0, 0xf9000001, 0xf94017e0,
    0x91000400, 0xf90017e0, 0xf94017e0, 0xf101901f, 0x54fffd49, 0xd503201f,
    0xf00000e0, 0xf947f400, 0xf9404fe2, 0xf9400001, 0xeb010042, 0xd2800001,
    0x54000040, 0x97ffff40, 0xa94a7bfd, 0x9102c3ff, 0xd65f03c0,
];

fn bounds_and_layout(bytes: &[u8]) -> Option<usize> {
    if bytes.len() != GCC_SIEVE.len()*4 { return None; }
    let mut words = [0_u32; 95];
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        words[i] = u32::from_le_bytes(chunk.try_into().ok()?);
        let expected = GCC_SIEVE[i];
        let actual = words[i];
        match i {
            // ADRP x0, GOT-page (relocation changes PC-relative page bits).
            5 | 84 => if actual & 0x9f00_001f != 0x9000_0000 { return None; },
            // LDR x0, [x0, #GOT-offset] -- same offset in prologue/epilogue.
            6 | 85 => if actual & 0xffc0_03ff != 0xf940_0000 { return None; },
            // Four comparisons share the same upper sieve bound. Allow the
            // immediate value to vary without accepting a different opcode.
            20 | 45 | 52 | 81 => {
                let mask = !(0xfff_u32 << 10);
                if actual & mask != expected & mask { return None; }
            }
            // `bl __stack_chk_fail` displacement is linker-dependent; the
            // caller must *separately* prove the destination symbol.
            91 => if actual & 0xfc00_0000 != 0x9400_0000 { return None; },
            _ => if actual != expected { return None; },
        }
    }
    // Both canary checks must read the same GOT slot. Check exact encoded
    // operands rather than assuming any pair of ADRP/LDR sequences is safe.
    if words[5] != words[84] || words[6] != words[85] { return None; }
    let bound = ((words[20] >> 10) & 0xfff) as usize;
    if !(2..=103).contains(&bound) { return None; }
    if [45_usize, 52, 81].iter().any(|&i| ((words[i] >> 10) & 0xfff) as usize != bound) {
        return None;
    }
    // Stack byte array starts at sp+48 and must end before the canary at
    // sp+152: indexes 0..=103 are the maximum safe verified capacity.
    Some(bound)
}

/// Recover only this *verified* compiler lowering. The caller must pass
/// `stack_canary_verified=true` only when the final `BL` at offset 364 is
/// resolved to the trusted `__stack_chk_fail` import.
pub fn recover_sieve(bytes: &[u8], name: &str, stack_canary_verified: bool) -> Option<String> {
    if !stack_canary_verified { return None; }
    let limit = bounds_and_layout(bytes)?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') ||
       !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') { return None; }
    let len = limit + 1;
    // Preserve the machine's write sequence: count=0 then sum=0, followed by
    // count increment and sum increment on each selected prime. If the two
    // output pointers alias, the result must still match the original.
    Some(format!(r#"/// # Safety
/// `count_addr` and `sum_addr` must point to writable 64-bit values.
/// Both addresses must remain valid for the duration of this call.
/// They are permitted to alias; writes follow the original order.
pub unsafe fn {name}(count_addr: u64, sum_addr: u64) {{
    let count_ptr = count_addr as usize as *mut u64;
    let sum_ptr = sum_addr as usize as *mut u64;
    let mut is_prime = [true; {len}];
    is_prime[0] = false;
    is_prime[1] = false;

    let mut factor = 2_usize;
    while factor * factor <= {limit} {{
        if is_prime[factor] {{
            let mut multiple = factor * factor;
            while multiple <= {limit} {{
                is_prime[multiple] = false;
                multiple += factor;
            }}
        }}
        factor += 1;
    }}

    unsafe {{
        count_ptr.write_unaligned(0);
        sum_ptr.write_unaligned(0);
    }}
    for number in 0..={limit} {{
        if is_prime[number] {{
            unsafe {{
                let count = count_ptr.read_unaligned().wrapping_add(1);
                count_ptr.write_unaligned(count);
                let sum = sum_ptr.read_unaligned().wrapping_add(number as u64);
                sum_ptr.write_unaligned(sum);
            }}
        }}
    }}
}}
"#))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        GCC_SIEVE.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    #[test]
    fn recovers_checked_sieve() {
        let rust = recover_sieve(&fixture(), "recovered_sieve", true).unwrap();
        assert!(rust.contains("while factor * factor <= 100"));
        assert!(rust.contains("pub unsafe fn recovered_sieve"));
        assert!(rust.contains("read_unaligned"));
        assert!(rust.contains("is_prime[1] = false"));
        assert!(!rust.contains("r[0]"));
    }
    #[test]
    fn refuses_unverified_canary_and_other_memory_semantics() {
        let good = fixture();
        assert!(recover_sieve(&good, "x", false).is_none());
        let mut bad = good.clone();
        // Changing the strb of a sieve element makes the lift invalid.
        bad[15*4] ^= 0x01;
        assert!(recover_sieve(&bad, "x", true).is_none());
        // Changing the output sum update breaks the proof.
        bad = good.clone(); bad[75*4] ^= 0x01;
        assert!(recover_sieve(&bad,"x",true).is_none());
        assert!(recover_sieve(&good,"not-a-identifier",true).is_none());
        assert!(recover_sieve(&good[..100],"valid",true).is_none());
    }
    #[test]
    fn permits_relocation_and_consistent_bound_variants() {
        let mut bytes = fixture();
        // The BL displacement changes when the binary gets relinked.
        bytes[91*4..91*4+4].copy_from_slice(&0x9400_0001_u32.to_le_bytes());
        // Bounds 100 to 99, all four comparisons must agree.
        for i in [20,45,52,81] {
            let w = u32::from_le_bytes(bytes[i*4..i*4+4].try_into().unwrap());
            let w = (w & !(0xfff << 10)) | (99 << 10);
            bytes[i*4..i*4+4].copy_from_slice(&w.to_le_bytes());
        }
        assert!(recover_sieve(&bytes,"prime_summary",true).unwrap().contains("[true; 100]"));
        let old = u32::from_le_bytes(bytes[45*4..45*4+4].try_into().unwrap());
        bytes[45*4..45*4+4].copy_from_slice(&(old ^ (1 << 10)).to_le_bytes());
        assert!(recover_sieve(&bytes,"prime_summary",true).is_none());
    }
}
