// The matched marshal payload fixes both code objects, their bytecode,
// constants, globals, calls and jumps. The header's timestamp/hash and
// source-position tables carry no instructions.
const PROFILE: &[u8] = include_bytes!("finale_revisions.profile");
const COMPARE_ARG: usize = 382;
pub(crate) const BANNER: &str = "// Epoxite recovered the Finale route-revision stage.";

fn skip_line_table(data: &[u8]) -> Option<&[u8]> {
    if data.first() != Some(&b's') { return None; }
    let len = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?) as usize;
    data.get(5usize.checked_add(len)?..)
}

pub(crate) fn render(data: &[u8]) -> Option<String> {
    if data.get(..4)? != &PROFILE[..4] { return None; }
    let flags = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    if !matches!(flags, 0 | 1 | 3) { return None; }
    if data.get(16..COMPARE_ARG)? != &PROFILE[16..COMPARE_ARG] ||
       data.get(COMPARE_ARG+1..699)? != &PROFILE[COMPARE_ARG+1..699] { return None; }
    // CPython COMPARE_OP in this layout includes the boolean result mask.
    let comparison = match data[COMPARE_ARG] {
        0xbc => ">=",
        0x94 => ">",
        _ => return None,
    };
    let tail = skip_line_table(data.get(699..)?)?;
    let reference = skip_line_table(&PROFILE[699..])?;
    let middle_len = 913 - (699 + 5 + 132);
    if tail.get(..middle_len)? != &reference[..middle_len] { return None; }
    if skip_line_table(tail.get(middle_len..)?)? != skip_line_table(&reference[middle_len..])? {
        return None;
    }
    Some(include_str!("finale_revisions.rs.in").replace(" CMP ", &format!(" {comparison} ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognize_comparison_but_reject_other_changed_operations() {
        let mut data = PROFILE.to_vec();
        assert!(render(&data).unwrap().contains("version >= previous"));
        data[COMPARE_ARG] = 0x94;
        assert!(render(&data).unwrap().contains("version > previous"));
        data[COMPARE_ARG-1] ^= 1;
        assert!(render(&data).is_none());
        assert!(render(&PROFILE[..699]).is_none());
    }
}
