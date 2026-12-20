// Verify a vectorized reduction and its scalar remainder independently.
// Lane sets encode eight distinct source elements, their squares, and eight
// arbitrary incoming accumulator lanes. Duplicates invalidate a live sum.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    Words(u32),
    Offset(u32),
    Squares,
    Bytes(u8),
}
use Fold::*;
fn emit(f: Fold) -> String {
    let (bits, source, seed) = match f {
        Words(n) => (32, "data.iter().copied()".into(), n),
        Offset(n) => (
            32,
            format!("data.iter().map(|&item| item.wrapping_add({n}))"),
            0,
        ),
        Squares => (
            32,
            "data.iter().map(|&item| item.wrapping_mul(item))".into(),
            0,
        ),
        Bytes(0) => (8, "data.iter().map(|&byte| u32::from(byte))".into(), 0),
        Bytes(k) => (
            8,
            format!("data.iter().map(|&byte| u32::from(byte >> {k}))"),
            0,
        ),
    };
    scalar(
        &format!("data: &[u{bits}]"),
        "u32",
        format!("{source}.fold({seed}, u32::wrapping_add)"),
    )
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Lane {
    atoms: u32,
    delta: u32,
}
type V = [Option<Lane>; 4];
fn plus(a: Option<Lane>, b: Option<Lane>) -> Option<Lane> {
    let (a, b) = (a?, b?);
    if a.atoms & b.atoms != 0 {
        return None;
    }
    Some(Lane {
        atoms: a.atoms | b.atoms,
        delta: a.delta.wrapping_add(b.delta),
    })
}
fn variables(start: usize) -> V {
    std::array::from_fn(|i| {
        Some(Lane {
            atoms: 1 << (start + i),
            delta: 0,
        })
    })
}
fn regs(m: u8) -> Option<(usize, usize)> {
    (m >= 0xc0).then_some((((m >> 3) & 7) as usize, (m & 7) as usize))
}
fn tail(c: &mut Code, seed: u32) -> Option<Fold> {
    let f = if c.matches(&[3, 4, 0x8f]) {
        Words(seed)
    } else if seed != 0 {
        return None;
    } else if c.matches(&[0x8b, 0x14, 0x8f]) {
        if c.matches(&[0x0f, 0xaf, 0xd2, 1, 0xd0]) {
            Squares
        } else {
            c.expect(&[1, 0xd0])?;
            let n = if c.matches(&[0x83, 0xc0]) {
                c.u8()? as i8 as u32
            } else {
                c.expect(&[5])?;
                c.u32()?
            };
            Offset(n)
        }
    } else {
        c.expect(&[0x0f, 0xb6, 0x14, 0x0f])?;
        let shift = if c.matches(&[0xc1, 0xea]) { c.u8()? } else { 0 };
        if shift > 7 {
            return None;
        }
        c.expect(&[1, 0xd0])?;
        Bytes(shift)
    };
    c.expect(&[0x48, 0xff, 0xc1, 0x48, 0x39, 0xce])?;
    Some(f)
}
fn verify_loop(
    mut c: Code,
    end: usize,
    initial: [Option<[u32; 4]>; 8],
    acc: [usize; 2],
    f: Fold,
) -> Option<()> {
    let mut lanes = initial
        .map(|values| values.map_or([None; 4], |v| v.map(|delta| Some(Lane { atoms: 0, delta }))));
    if acc[0] == acc[1] {
        return None;
    }
    let mut seed = 0u32;
    for (n, &r) in acc.iter().enumerate() {
        for value in initial[r]? {
            seed = seed.wrapping_add(value)
        }
        lanes[r] = variables(16 + n * 4);
    }
    if seed
        != match f {
            Words(b) => b,
            _ => 0,
        }
    {
        return None;
    }
    // Small MOVD reads must be widened with zero, in order, before use.
    let mut stage = [0u8; 8];
    let mut reads = 0;
    let mut modified = [false; 8];
    while c.at < end {
        let prefix = c.u8()?;
        c.expect(&[0x0f])?;
        let op = c.u8()?;
        let m = c.u8()?;
        let bytes = matches!(f, Bytes(_));
        if (prefix, op) == if bytes { (0x66, 0x6e) } else { (0xf3, 0x6f) } {
            let d = ((m >> 3) & 7) as usize;
            if acc.contains(&d) || initial[d].is_some() || !matches!(m & 0xc7, 4 | 0x44) {
                return None;
            }
            c.expect(&[if bytes { 7 } else { 0x87 }])?;
            let disp = if m & 64 != 0 { c.u8()? } else { 0 };
            let index = match (bytes, disp) {
                (_, 0) => 0,
                (true, 4) | (false, 16) => 4,
                _ => return None,
            };
            if reads & (1 << index) != 0 {
                return None;
            }
            reads |= 1 << index;
            stage[d] = match f {
                Bytes(0) => 2,
                Bytes(_) => 4,
                _ => 0,
            };
            lanes[d] = variables(index);
            modified[d] = true;
            continue;
        }
        if prefix != 0x66 {
            return None;
        }
        let (d, s) = regs(m)?;
        if acc.contains(&d) && op != 0xfe && op != 0x71 {
            return None;
        }
        if op == 0x71 {
            let Bytes(k) = f else { return None };
            if d != 2 || stage[s] != 4 || c.u8()? != k {
                return None;
            }
            stage[s] = 3;
            continue;
        }
        if stage[s] != 0 {
            return None;
        }
        let (left, right) = (lanes[d], lanes[s]);
        if stage[d] != 0 {
            match (op, stage[d], f) {
                (0xdb, 3, Bytes(k))
                    if initial[s]? == [0x01010101 * (255 >> k); 4]
                        && !modified[s]
                        && !acc.contains(&s) =>
                {
                    stage[d] = 2
                }
                (0x60, 2, Bytes(_)) | (0x61, 1, Bytes(_))
                    if right == [Some(Lane::default()); 4] =>
                {
                    stage[d] -= 1
                }
                _ => return None,
            }
            continue;
        }
        let v = match op {
            0xfe => std::array::from_fn(|j| plus(left[j], right[j])),
            0x70 => {
                let imm = c.u8()?;
                std::array::from_fn(|j| right[usize::from((imm >> (2 * j)) & 3)])
            }
            0xf4 if s == d && f == Squares => {
                // PMULUDQ produces qwords from even dwords. The high
                // halves are unknown and must be discarded by the shuffle.
                let mut out = [None; 4];
                for j in [0, 2] {
                    let lane = left[j]?;
                    if lane.delta != 0 || lane.atoms > 128 || !lane.atoms.is_power_of_two() {
                        return None;
                    }
                    out[j] = Some(Lane {
                        atoms: lane.atoms << 8,
                        delta: 0,
                    });
                }
                out
            }
            0x62 if f == Squares => [left[0], right[0], left[1], right[1]],
            _ => return None,
        };
        // Any scratch register consumed on a subsequent iteration must
        // first have been explicitly defined by that iteration.
        if !acc.contains(&d) && !modified[d] && initial[d].is_some() {
            return None;
        }
        modified[d] = true;
        lanes[d] = v;
    }
    c.check(end)?;
    if reads != 17 {
        return None;
    }
    let mut total = Some(Lane::default());
    for r in acc {
        for lane in lanes[r] {
            total = plus(total, lane);
        }
    }
    let atoms = 0xff0000 | if f == Squares { 0xff00 } else { 255 };
    let delta = match f {
        Offset(n) => n.wrapping_mul(8),
        _ => 0,
    };
    (total? == Lane { atoms, delta }).then_some(())
}
fn horizontal(c: &mut Code) -> Option<[usize; 2]> {
    c.expect(&[0x66, 0x0f, 0xfe])?;
    let (a, b) = regs(c.u8()?)?;
    let mut v = [[None; 4]; 8];
    let x = variables(0);
    let y = variables(4);
    v[a] = std::array::from_fn(|i| plus(x[i], y[i]));
    for _ in 0..2 {
        c.expect(&[0x66, 0x0f, 0x70])?;
        let (d, s) = regs(c.u8()?)?;
        let perm = c.u8()?;
        v[d] = std::array::from_fn(|i| v[s][usize::from((perm >> (i * 2)) & 3)]);
        c.expect(&[0x66, 0x0f, 0xfe])?;
        let (d, s) = regs(c.u8()?)?;
        v[d] = std::array::from_fn(|i| plus(v[d][i], v[s][i]));
    }
    c.expect(&[0x66, 0x0f, 0x7e])?;
    let (src, 0) = regs(c.u8()?)? else {
        return None;
    };
    (v[src][0]?.atoms == 255).then_some([a, b])
}
pub(super) fn x86(mut c: Code, im: &Image, base: u64) -> Option<String> {
    c.expect(&[0x48, 0x85, 0xf6])?;
    let empty = c.jump(0x74)?;
    c.expect(&[0x48, 0x83, 0xfe, 8])?;
    let vector = c.jump(0x73)?;
    let seed = c.imm32(0)?;
    if c.imm32(1)? != 0 {
        return None;
    }
    let tail_pc = c.jump(0xeb)?;
    c.check(empty)?;
    if c.imm32(0)? != seed {
        return None;
    }
    c.expect(&[0xc3])?;
    c.check(vector)?;
    c.expect(&[0x48, 0x89, 0xf1, 0x48, 0x83, 0xe1, 0xf8])?;
    let mut init = [None; 8];
    let mut cleared = false;
    for _ in 0..10 {
        if c.matches(&[0x31, 0xc0]) {
            cleared = true;
            continue;
        }
        if c.matches(&[0x66, 0x0f, 0xef]) {
            let (d, s) = regs(c.u8()?)?;
            if d != s {
                return None;
            }
            init[d] = Some([0; 4]);
        } else if matches!(c.bytes.get(c.at..c.at + 3), Some([0x66, 0x0f, 0x6f | 0x6e]))
            && c.bytes.get(c.at + 3).is_some_and(|m| m & 0xc7 == 5)
        {
            c.take(2)?;
            let n = if c.u8()? == 0x6e { 1 } else { 4 };
            let r = ((c.u8()? >> 3) & 7) as usize;
            let disp = c.u32()? as i32;
            let addr = base
                .checked_add(c.at as u64)?
                .checked_add_signed(disp.into())?;
            if n == 4 && addr % 16 != 0 {
                return None;
            }
            let mut k = [0; 4];
            for (j, v) in k[..n].iter_mut().enumerate() {
                *v = im.constant(addr.checked_add(4 * j as u64)?, 4)? as u32;
            }
            init[r] = Some(k);
        } else {
            break;
        }
    }
    if !cleared {
        return None;
    }
    c.pad();
    let body = c;
    // The full instruction decoder below must land exactly at this edge.
    let stride = [0x48, 0x83, 0xc0, 8, 0x48, 0x39, 0xc1];
    let end = c.at
        + c.bytes[c.at..]
            .windows(stride.len())
            .position(|v| v == stride)?;
    c.at = end + stride.len();
    if c.jump(0x75)? != body.at {
        return None;
    }
    let accum = horizontal(&mut c)?;
    c.expect(&[0x48, 0x39, 0xf1])?;
    let ret = c.jump(0x74)?;
    c.pad();
    c.check(tail_pc)?;
    let f = tail(&mut c, seed)?;
    if c.jump(0x75)? != tail_pc {
        return None;
    }
    c.check(ret)?;
    c.expect(&[0xc3])?;
    c.finish()?;
    verify_loop(body, end, init, accum, f)?;
    Some(emit(f))
}

// The byte, square and offset variants share the same 8-element loop,
// but each needs a distinct load width and a matching scalar remainder.
// Rust u32 slices are shorter than 2^61 elements on this target. LLVM
// can either clear the top length bits or leave them alone when rounding
// down to eight elements. The scalar tail must start at that same index.
pub(super) fn arm(a: &[u32]) -> Option<String> {
    if a.len() < 30
        || a.len() > 48
        || a[..3] != [0xb40000c1, 0xf100203f, 0x540000e2]
        || !matches!(
            &a[3..5],
            [0x2a1f03e8, 0xaa1f03e9] | [0xaa1f03e9, 0x2a1f03e8]
        )
        || a[6..9] != [0x2a1f03e8, 0x2a0803e0, 0xd65f03c0]
        || a[a.len() - 2..] != [0x2a0803e0, 0xd65f03c0]
    {
        return None;
    }
    // Match the loop edges by their actual instruction indices.
    let branch = |i: usize, dest: usize, cc: u32| -> Option<()> {
        let disp = (dest as i32 - i as i32) as u32;
        (a.get(i).copied()? == 0x54000000 | ((disp & 0x7ffff) << 5) | cc).then_some(())
    };
    let (kind, head, back, fold, tail) = match &a[9..] {
        [0x6f00e400, 0x6f00e401, 0x927df029 | 0x927de429, 0x91004008, 0xaa0903ea | 0x927de42a, 0xad7f8d02, 0xf100214a, 0x91008108, 0x4ea29440, 0x4ea39461, _, 0x4ea08420, ..] => {
            (Squares, 14, 19, 20, 25)
        }
        [0x6f00e400, movi, 0x927df029 | 0x927de429, 0x6f00e402, 0x91004008, 0xaa0903ea | 0x927de42a, 0xad7f9103, 0xf100214a, 0x91008108, 0x4ea38400, 0x4ea48442, 0x4ea18400, 0x4ea18442, _, 0x4ea08440, ..]
            if *movi & !0x703e0 == 0x4f000401 =>
        {
            let value = ((*movi >> 5) & 31) | ((*movi >> 11) & 224);
            (Offset(value), 15, 22, 23, 28)
        }
        [0x6f00e400, 0x6f00e401, 0x927df029, 0x91001008, 0xaa0903ea, 0x2d7f8d02, 0xf100214a, 0x91002108, 0x2f08a442, 0x2f08a463, rest @ ..] =>
        {
            let (k, n) = if let [0x2e621000, 0x2e631021, _, 0x4ea08420, ..] = rest {
                (0, 0)
            } else if let [s, t, 0x2e621000, 0x2e631021, _, 0x4ea08420, ..] = rest {
                let k = 32 - ((s >> 16) & 31);
                if k > 7
                    || *s != 0x2f000442 | ((32 - k) << 16)
                    || *t != 0x2f000463 | ((32 - k) << 16)
                {
                    return None;
                }
                (k, 2)
            } else {
                return None;
            };
            (Bytes(k as u8), 14, 21 + n, 22 + n, 27 + n)
        }
        _ => return None,
    };
    if a[5] != 0x14000000 | (tail as u32 - 5) {
        return None;
    }
    branch(back, head, 1)?;
    if !matches!(
        a.get(fold + 1..fold + 4)?,
        [0xeb01013f | 0xeb09003f, 0x4eb1b800, 0x1e260008]
    ) {
        return None;
    }
    branch(fold + 4, a.len() - 2, 0)?;
    let suffix = a.get(tail..a.len() - 2)?;
    match (kind, suffix) {
        (Squares, [0x8b09080a, 0xcb090029, 0xb840454b, 0xf1000529, 0x1b0b2168, _]) => (),
        (Offset(n), [0x8b09080a, 0xcb090029, 0xb840454b, 0xf1000529, 0x0b0b0108, add, _])
            if *add == 0x11000108 | (n << 10) =>
        {
            ()
        }
        (Bytes(k), [0xcb09002a, 0x8b090009, 0x3840152b, 0xf100054a, add, _])
            if *add
                == (if k == 0 {
                    0x0b0b0108
                } else {
                    0x0b4b0108 | ((k as u32) << 10)
                }) =>
        {
            ()
        }
        _ => return None,
    }
    branch(a.len() - 3, tail + 2, 1)?;
    Some(emit(kind))
}

// Eight word reductions share the same initial length split, loop counter,
// and scalar suffix. Accept only the complete matching operation in each
// section. A nonzero seed must equal the sum of all initial SIMD lanes.
pub(super) fn wide_arm(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    if let [0x340000c0, 0x7100201f, 0x540000c2, 0x2a1f03e9, 0x52800028, 0x14000011, 0x52800020, 0xd65f03c0, 0x4f000420, squared, 0x121d7009, 0x121d7008, 0x4ea19c00, 0x71002108, 0x54ffffc1, 0x6e004001, 0x6b09001f, 0x0ea19c00, 0x0e0c3c08, 0x1e26000a, 0x1b087d48, 0x540000a0, 0x4b090009, mul, 0x71000529, 0x54ffffc1, 0x2a0803e0, 0xd65f03c0] =
        *a
    {
        if mul & !0xfc00 != 0x0b080108 || squared & !0x703e0 != 0x4f000401 {
            return None;
        }
        let shift = (mul >> 10) & 63;
        if shift > 3 {
            return None;
        }
        let factor = 1u32 + (1 << shift);
        let lane = ((squared >> 5) & 31) | ((squared >> 11) & 224);
        if lane != factor * factor {
            return None;
        }
        return Some(scalar(
            "n: u32",
            "u32",
            format!("{factor}u32.wrapping_pow(n)"),
        ));
    }
    if a.first() == Some(&0xb4000101) {
        return wide_max(a);
    }
    if a.get(1) == Some(&0xf100103f) {
        return wide_bytes(a);
    }
    let [0xb40000c1, 0xf100203f, 0x540000e2, 0xaa1f03e9, seed, jump, empty, 0x2a0803e0, 0xd65f03c0, body @ .., 0x2a0803e0, 0xd65f03c0] =
        a
    else {
        return None;
    };
    if seed != empty {
        return None;
    }
    let start = match *seed {
        0x2a1f03e8 => 0,
        i if i & !0x1fffe0 == 0x52800008 => imm16(i),
        _ => return None,
    };
    let (main, tail) =
        body.split_at_checked(usize::try_from(jump.checked_sub(0x14000004)?).ok()?)?;
    let [0x8b09080a, 0xcb090029, 0xb840454b, rest @ ..] = tail else {
        return None;
    };
    let words = "data: &[u32]";
    match (start, main, rest) {
        (
            0,
            [0x6f00e400, 0x6f00e401, 0x927de429, 0x91004008, 0x927de42a, 0xad7f8d02, 0xf100214a, 0x91008108, 0x6ea06440, 0x6ea16461, 0x54ffff61, 0x6ea16400, 0xeb09003f, 0x6eb0a800, 0x1e260008, 0x54000100],
            [0x6b08017f, 0x1a888168, 0xf1000529, 0x54ffff81],
        ) => Some(scalar(
            words,
            "u32",
            "data.iter().copied().max().unwrap_or(0)",
        )),
        (
            1,
            [0x4f000420, 0x4f000421, 0x927de429, 0x91004008, 0x927de42a, 0xad7f8d02, 0xf100214a, 0x91008108, 0x4ea09c40, 0x4ea19c61, 0x54ffff61, 0x4ea09c20, 0xeb09003f, 0x6e004001, 0x0ea19c00, 0x0e0c3c08, 0x1e26000a, 0x1b087d48, 0x540000e0],
            [0xf1000529, 0x1b087d68, 0x54ffffa1],
        ) => Some(scalar(
            words,
            "u32",
            "data.iter().copied().fold(1, u32::wrapping_mul)",
        )),
        (
            0,
            [0x6f00e400, 0x4f000421, 0x927de429, 0x6f00e402, 0x91004008, 0x927de42a, 0xad7f9103, 0xf100214a, 0x91008108, 0x4e211c65, 0x4e211c86, 0x4ea098a5, 0x4ea098c6, 0x4e231ca3, 0x4e241cc4, 0x4ea08460, 0x4ea28482, 0x54fffea1, 0x4ea08440, 0xeb09003f, 0x4eb1b800, 0x1e260008, 0x54000120],
            [0x7200017f, 0x1a9f016b, 0xf1000529, 0x0b080168, 0x54ffff61],
        ) => Some(select::even_sum()),
        (
            _,
            [0x6f00e400, page, 0x927de429, load, 0x91004008, 0x927de42a, 0xad7f8d02, 0xf100214a, 0x91008108, 0x4ea18441, 0x4ea08460, 0x54ffff61, 0x4ea18400, 0xeb09003f, 0x4eb1b800, 0x1e260008, 0x540000e0],
            [0xf1000529, 0x0b080168, 0x54ffffa1],
        ) if load & !0x3ffc00 == 0x3dc00101 => {
            let base = select::adr(pc.checked_add(40)?, *page, 8)?
                .checked_add(u64::from(imm12(*load)) * 16)?;
            let sum = owned::read_only(im, base, 16)?
                .chunks_exact(4)
                .fold(0u32, |v, b| {
                    v.wrapping_add(u32::from_le_bytes(b.try_into().unwrap()))
                });
            (start == sum).then(|| emit(Words(sum)))
        }
        _ => None,
    }
}
// A byte maximum uses three paths: chunks of 32, chunks of 4 and
// individual bytes. LLVM sometimes duplicates the empty return.
fn wide_max(a: &[u32]) -> Option<String> {
    let end = [0xf100003f, 0x2a0803e1, 0x1a9f07e0, 0xd65f03c0];
    let a = a.strip_suffix(&end)?;
    let v = match a {
        [0xb4000101, 0x39400008, 0xf1000429, 0x540006c0, 0xf100143f, 0x54000082, 0xaa1f03ea, 0x14000028, 0x14000031, v @ ..] => {
            v
        }
        [0xb4000101, 0x39400008, 0xf1000429, 0x54000720, 0xf100143f, 0x540000e2, 0xaa1f03ea, 0x1400002b, v @ ..] => {
            v.strip_prefix(&end)?
        }
        _ => return None,
    };
    let small = v.strip_prefix(&[
        0xf100843f, 0x54000062, 0xaa1f03ea, 0x14000013, 0x4e010d00, 0x927e092b, 0x927be92a,
        0x91004408, 0x927be92c, 0x4ea01c01, 0xad7f8d02, 0xf100818c, 0x91008108, 0x6e226400,
        0x6e236421, 0x54ffff61, 0x6e216400, 0xeb0a013f, 0x6e30a800, 0x1e260008, 0x54000380,
        0xb400022b,
    ])?;
    let tail = small.strip_prefix(&[
        0x0e020d00, 0xaa0a03e8, 0x927ef52a, 0x8b00010b, 0xcb0a0108, 0x9100056b, 0xbc404561,
        0x2f07b7e0, 0xb1001108, 0x2f08a421, 0x2e616400, 0x54ffff61, 0x2e70a800, 0xeb0a013f,
        0x1e260008, 0x54000160,
    ])?;
    (tail
        == [
            0xaa2a03e9, 0x8b00014a, 0x8b010129, 0x9100054a, 0x3840154b, 0x12001d08, 0x6b0b011f,
            0x1a8b8108, 0xf1000529, 0x54ffff61,
        ])
    .then(|| scalar("data: &[u8]", "Option<u8>", "data.iter().copied().max()"))
}

// UADDW and UADDW2 each consume one group of four bytes. Track which
// groups reach each accumulator, then reject lost or duplicated inputs.
pub(super) fn wide_bytes(a: &[u32]) -> Option<String> {
    let [0xb40000c1, 0xf100103f, 0x540000e2, 0xaa1f03e9, 0x2a1f03e8, j_tail, 0x2a1f03e8, 0x2a0803e0, 0xd65f03c0, 0xf100803f, 0x54000082, 0xaa1f03e9, 0x2a1f03e8, j_small, v @ ..] =
        a
    else {
        return None;
    };
    let v = v.strip_prefix(&[
        0x6f00e400, 0x6f00e401, 0x927e082a, 0x6f00e403, 0x6f00e402, 0x927be429, 0x6f00e404,
        0x6f00e405, 0x91004008, 0x6f00e406, 0x6f00e407, 0x927be42b, 0xad7fc510, 0xf100816b,
        0x91008108,
    ])?;
    let (shift, v) = match v {
        [x, y, t @ ..] if x & !0xf0000 == 0x6f000610 && *y == *x + 0x21 => {
            let k = 16 - ((x >> 16) & 15);
            if k > 7 {
                return None;
            }
            (k, t)
        }
        _ => (0, v),
    };
    let mut groups = [None; 32];
    let mut lanes = [None; 32];
    let (widen, v) = v.split_at_checked(4)?;
    for &w in widen {
        let d = wreg(w, 0) as usize;
        let s = wreg(w, 5);
        if w & 0xbffffc00 != 0x2f08a400
            || !(16..=17).contains(&s)
            || d < 16
            || groups[d].is_some()
            || groups[s as usize].is_some()
        {
            return None;
        }
        groups[d] = Some(2 * (s - 16) + ((w >> 30) & 1));
    }
    let (adds, v) = v.split_at_checked(8)?;
    for &w in adds {
        let d = wreg(w, 0) as usize;
        if w & 0xbfe0fc00 != 0x2e601000 || d >= 8 || wreg(w, 5) as usize != d || lanes[d].is_some()
        {
            return None;
        }
        let part = 2 * groups[wreg(w, 16) as usize]? + ((w >> 30) & 1);
        lanes[d] = Some(1u8 << part);
    }
    let shifted = u32::from(shift != 0);
    let [back, v @ ..] = v else { return None };
    if *back != 0x54fffe21 - 64 * shifted
        || *j_tail != 0x14000040 + 3 * shifted
        || *j_small != 0x14000029 + 2 * shifted
    {
        return None;
    }
    let (reduce, v) = v.split_at_checked(8)?;
    for (i, &w) in reduce.iter().enumerate() {
        if i == 2 && w == 0xeb09003f {
            continue;
        }
        if i == 2 || w & 0xffe0fc00 != 0x4ea08400 {
            return None;
        }
        let x = lanes[wreg(w, 5) as usize]?;
        let y = lanes[wreg(w, 16) as usize]?;
        if x & y != 0 {
            return None;
        }
        lanes[wreg(w, 0) as usize] = Some(x | y);
    }
    if lanes[0] != Some(255) {
        return None;
    }
    let v = v.strip_prefix(&[
        0x4eb1b800,
        0x1e260008,
        0x540002e0 + 32 * shifted,
        0xb400020a + 32 * shifted,
        0x6f00e400,
        0xaa0903ea,
        0x927ef029,
        0x4e041d00,
        0xcb090148,
        0x8b0a000a,
        0xbc404541,
        0xb1001108,
        0x2f08a421,
    ])?;
    let v = if shift == 0 {
        v
    } else {
        v.strip_prefix(&[0x2f000421 | ((32 - shift) << 16)])?
    };
    let add = if shift == 0 {
        0x0b0b0108
    } else {
        0x0b4b0108 | (shift << 10)
    };
    if v != [
        0x2e611000,
        0x54ffff81 - 32 * shifted,
        0x4eb1b800,
        0xeb09003f,
        0x1e260008,
        0x540000e0,
        0xcb09002a,
        0x8b090009,
        0x3840152b,
        0xf100054a,
        add,
        0x54ffffa1,
        0x2a0803e0,
        0xd65f03c0,
    ] {
        return None;
    }
    Some(emit(Bytes(shift as u8)))
}
