// Conservative recognition of the supplied Gentoo AArch64 decoder layout.
// The reference contains just the two file-backed load segments. Comparing
// both covers startup, main, the format string, imports, GOT and relocations.
const TEXT_END: usize = 0xcc8;
const RW_START: usize = 0xfd48;
const RW_END: usize = 0x10010;
const IMAGE: &[u8] = include_bytes!("finale_decoder.profile");
const SOURCE: &str = include_str!("finale_decoder.rs.in");
pub(crate) const BANNER: &str = "// Epoxite recovered the AArch64 Finale packet decoder.";

fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

pub(crate) fn render(data: &[u8]) -> Option<String> {
    if data.get(RW_START..RW_END)? != &IMAGE[TEXT_END..] { return None; }
    let text = data.get(..TEXT_END)?;
    // Ignore non-loaded section-table bookkeeping and the GNU build-id value.
    // Every other loaded byte except the five immediate fields must match.
    let mut end = 0;
    for (start, len) in [(40,8), (58,6), (0x280,20)] {
        if text[end..start] != IMAGE[end..start] { return None; }
        end = start + len;
    }
    for (pc, mask) in [(0x8cc, 65535 << 5), (0x8d0, 65535 << 5),
                       (0x910, 4095 << 10), (0x91c, 4095 << 10), (0x948, 7 << 10)] {
        if text[end..pc] != IMAGE[end..pc] || (word(text, pc) ^ word(IMAGE, pc)) & !mask != 0 {
            return None;
        }
        end = pc + 4;
    }
    if text[end..] != IMAGE[end..TEXT_END] { return None; }
    let immediate = |pc| (word(text, pc) >> 5) & 65535;
    let header = (immediate(0x8cc) | (immediate(0x8d0) << 16)).to_le_bytes();
    let literal = format!("[0x{:02x}, 0x{:02x}, 0x{:02x}, 0x{:02x}]",
                          header[0], header[1], header[2], header[3]);
    // EOR Wd,Wn,#imm has immr=0 and a 32-bit element here. The verified
    // low three bits of imms select a run of one through eight one-bits.
    let width = ((word(text, 0x948) >> 10) & 7) + 1;
    let polynomial = (1u32 << width) - 1;
    Some(SOURCE.replace("HEADER_BYTES", &literal)
        .replace("POLY_BYTE", &format!("0x{polynomial:02x}"))
        .replace("SRC_LIMIT", &((word(text, 0x910) >> 10) & 4095).to_string())
        .replace("DST_LIMIT", &((word(text, 0x91c) >> 10) & 4095).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_recovers_operands_and_rejects_changed_control_flow() {
        let mut data = vec![0; RW_END];
        data[..TEXT_END].copy_from_slice(&IMAGE[..TEXT_END]);
        data[RW_START..].copy_from_slice(&IMAGE[TEXT_END..]);
        let original = render(&data).unwrap();
        assert!(original.contains("[0x52, 0x54, 0x45, 0x31]"));
        assert!(original.contains("CRC_POLYNOMIAL: u8 = 0x07"));
        data[0x949] ^= 4;
        assert!(render(&data).unwrap().contains("CRC_POLYNOMIAL: u8 = 0x0f"));
        for pc in [0x914, 0x920, 0x970, 0x988, 0x9b4, 0xb88, RW_START] {
            data[pc] ^= 1;
            assert!(render(&data).is_none());
            data[pc] ^= 1;
        }
        assert!(render(&data[..RW_END-1]).is_none());
    }
}
