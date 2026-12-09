// Recover a 64-bit two-register Fibonacci recurrence with a constant countdown.
use std::fmt::Write as _;

fn direct_target(word: u32, at: usize) -> Option<i64> {
    let (value, bits) = if word & 0x7c00_0000 == 0x1400_0000 {
        (word & 0x03ff_ffff, 26)
    } else if word & 0xff00_0010 == 0x5400_0000 || word & 0x7e00_0000 == 0x3400_0000 {
        ((word >> 5) & 0x7ffff, 19)
    } else if word & 0x7e00_0000 == 0x3600_0000 {
        ((word >> 5) & 0x3fff, 14)
    } else {
        return None;
    };
    let displacement = ((value << (32 - bits)) as i32) >> (32 - bits);
    Some(at as i64 + i64::from(displacement))
}

fn register_copy(word: u32) -> Option<(u32, u32)> {
    (word & 0xffe0_ffe0 == 0xaa00_03e0)
        .then_some((word & 31, (word >> 16) & 31))
}

fn iterations(words: &[u32], head: usize, targets: &std::collections::BTreeMap<i64, Vec<usize>>) -> Option<u64> {
    let body = words.get(head..head + 5)?;
    let (temp, next) = register_copy(body[0])?;
    let (current, copied_temp) = register_copy(body[3])?;
    let counter = body[1] & 31;
    let regs = [temp, next, current, counter];
    if regs.iter().enumerate().any(|(i,r)| *r == 31 || regs[..i].contains(r)) ||
        copied_temp != temp ||
        body[1] != (0xf100_0400 | counter << 5 | counter) ||
        body[4] != 0x54ff_ff81 {
        return None;
    }
    let add = |a: u32,b: u32| 0x8b00_0000u32 | b << 16 | a << 5 | next;
    if body[2] != add(next,current) && body[2] != add(current,next) { return None; }

    let mut values = [None;3];
    let mut begin = head;
    while values.contains(&None) {
        begin = begin.checked_sub(1)?;
        let w = words[begin];
        if w == 0xd503_201f { continue; }
        if w & 0xff80_0000 != 0xd280_0000 { return None; }
        let slot = [current,next,counter].iter().position(|r| *r == (w & 31))?;
        if values[slot].is_some() { return None; }
        values[slot] = Some(u64::from((w >> 5) & 0xffff) << (16*((w >> 21) & 3)));
    }
    let count = values[2]?;
    if values[0] != Some(0) || values[1] != Some(1) || count == 0 { return None; }
    // A branch to the first initializer is fine. All later entries must have
    // executed the entire setup, except for the verified loop backedge.
    for (&dest, sources) in targets.range((begin as i64+1)..=(head as i64+4)) {
        if sources.iter().any(|&src| dest != head as i64 || src != head+4) { return None; }
    }
    Some(count)
}

pub(crate) fn append_regions(source: &mut String, code: &[u8], base: u64, emitted: &mut std::collections::BTreeSet<u64>) {
    if code.len()%4 != 0 || !code.chunks_exact(4).any(|p| p == 0x54ff_ff81u32.to_le_bytes().as_slice()) { return; }
    let words: Vec<_> = code.chunks_exact(4).map(|p| u32::from_le_bytes([p[0],p[1],p[2],p[3]])).collect();
    let mut targets = std::collections::BTreeMap::<i64, Vec<usize>>::new();
    for (pc,&word) in words.iter().enumerate() {
        // Only the ordinary RET encoding is modeled among indirect transfers.
        if word & 0xfe00_0000 == 0xd600_0000 && word != 0xd65f_03c0 { return; }
        if let Some(to) = direct_target(word,pc) { targets.entry(to).or_default().push(pc); }
    }
    for (head,body) in words.windows(5).enumerate() {
        if body[4] != 0x54ff_ff81 { continue; }
        let Some(count) = iterations(&words,head,&targets) else { continue; };
        let Some(pc) = base.checked_add(head as u64 * 4) else { continue; };
        if !emitted.insert(pc) { continue; }
        writeln!(source,"\n/// Fibonacci loop at 0x{pc:x}, within function 0x{base:x}.").unwrap();
        writeln!(source,"pub mod epoxite_fibonacci_{pc:x} {{").unwrap();
        writeln!(source,"    pub const ITERATIONS: u64 = {count};").unwrap();
        source.push_str(r#"
    pub fn fibonacci_pair(steps: u64) -> (u64, u64) {
        let (mut current, mut next) = (0u64, 1u64);
        for _ in 0..steps {
            (current, next) = (next, current.wrapping_add(next));
        }
        (current, next)
    }

    pub fn recovered_value() -> u64 {
        fibonacci_pair(ITERATIONS).0
    }
}
"#);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CODE: [u32;8] = [0xd2800002,0xd2800281,0xd2800020,0xaa0003e3,
        0xf1000421,0x8b020000,0xaa0303e2,0x54ffff81];
    fn render(words: &[u32]) -> String {
        let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut s=String::new();
        append_regions(&mut s,&bytes,0x1000,&mut std::collections::BTreeSet::new());
        s
    }
    #[test] fn count_comes_from_code() {
        let mut v=CODE;
        assert!(render(&v).contains("epoxite_fibonacci_100c"));
        v[1]=0xd2800061;
        assert!(render(&v).contains("ITERATIONS: u64 = 3;"));
    }
    #[test] fn reject_zero_count_clobbers_and_side_entries() {
        for (i,w) in [(1,0xd2800001),(3,0xaa0003e2),(4,0xd1000421),(5,0x0b020000),(7,0x54ffff80)] {
            let mut v=CODE; v[i]=w;
            assert!(render(&v).is_empty());
        }
        let mut bypass=vec![0xb4000089]; bypass.extend(CODE);
        assert!(render(&bypass).is_empty());
    }
}
