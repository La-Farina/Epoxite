// AArch64 call summaries. Follow only direct calls to executable mappings.
// Check the operation performed by the callee and the caller's use of the
// returned registers. Neither symbol names nor addresses identify helpers.
use super::*;
#[path = "lift_arm_tables.rs"]
mod tables;
pub(super) fn table_query(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    tables::infer(im, pc, a)
}
const RET: u32 = 0xd65f03c0;
fn target(pc: u64, op: u32, link: bool) -> Option<u64> {
    if op >> 26 != if link { 37 } else { 5 } {
        return None;
    }
    pc.checked_add_signed(((op as i32) << 6 >> 4) as i64)
}
fn fetch(im: &Image, pc: u64, n: usize) -> Option<Vec<u32>> {
    if pc % 4 != 0 || im.b.raw || !im.unlinked.is_empty() || n > 512 {
        return None;
    }
    let bytes = im.ranges.iter().find_map(|&(base, data, flags)| {
        if flags & 7 != 5 {
            return None;
        }
        data.get(usize::try_from(pc.checked_sub(base)?).ok()?..)?
            .get(..4 * n)
    })?;
    Some(
        bytes
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect(),
    )
}
fn at(pc: u64, j: usize) -> Option<u64> {
    pc.checked_add(4 * j as u64)
}
fn dest(pc: u64, a: &[u32], i: usize) -> Option<u64> {
    target(at(pc, i)?, *a.get(i)?, true)
}
fn tail(im: &Image, mut pc: u64) -> Option<u64> {
    for _ in 0..4 {
        let w = fetch(im, pc, 1)?[0];
        if w >> 26 != 5 {
            return Some(pc);
        }
        pc = target(pc, w, false)?;
    }
    None
}
fn imported(im: &Image, pc: u64, expected: &str) -> Option<()> {
    let code = fetch(im, pc, 1)?[0].to_le_bytes();
    let ins = arm::one(im, pc, &code, &[None; 32])?;
    (im.import_target(pc, &ins)?.0 == expected).then_some(())
}
// With a nonempty byte slice and alignment one both guards fall through.
// The pointer and requested byte count must reach malloc unchanged.
fn byte_alloc(im: &Image, pc: u64) -> Option<()> {
    let pc = tail(im, pc)?;
    let v = fetch(im, pc, 7)?;
    let [0xf100403f, 0xaa0003e2, 0x540000a8, 0xeb02003f, 0x54000068, 0xaa0203e0, jump] = v[..]
    else {
        return None;
    };
    imported(im, target(at(pc, 6)?, jump, false)?, "malloc")
}
fn shim(im: &Image, pc: u64) -> Option<()> {
    (fetch(im, pc, 1)?[0] == RET).then_some(())
}
fn vec_expr(s: &str) -> String {
    scalar("data: &[u8]", "Vec<u8>", s)
}
fn case_map(lo: u32, n: u32, xor: u32) -> Option<String> {
    if lo > 255 || n == 0 || n > 256 - lo || xor == 0 || xor > 255 {
        return None;
    }
    Some(match (lo,n,xor) {
        (97,26,32)=>vec_expr("data.to_ascii_uppercase()"),
        (65,26,32)=>vec_expr("data.to_ascii_lowercase()"),
        _=>vec_expr(&format!("data.iter().map(|&b| if ({lo}..={}).contains(&b) {{ b ^ {xor} }} else {{ b }}).collect()",lo+n-1))
    })
}
fn rev() -> String {
    vec_expr("data.iter().rev().copied().collect()")
}
fn lane(w: u32, base: u32) -> Option<u32> {
    if w & !0x703e0 != base {
        return None;
    }
    Some(((w >> 5) & 31) | ((w >> 11) & 224))
}
fn imm(w: u32, base: u32) -> Option<u32> {
    (w & !0x3fc00 == base).then(|| imm12(w))
}
// In a vectorized ASCII map the large and short loops compare a wrapped
// byte offset with a threshold. Check both against the scalar suffix.
fn transform(ops: &[u32]) -> Option<String> {
    let [0xf100827f, 0x54000062, 0xaa1f03e9, 0x14000015, revops @ ..] = ops else {
        let [0xf100827f, 0x54000062, 0xaa1f03e8, 0x1400001a, neg, len, 0x927d0669, bits, 0x927be668, 0x9100400a, 0x910042ab, 0x927be66c, body @ ..] =
            ops
        else {
            return None;
        };
        let (left, right, short, op) = match *body.get(9)? {
            0x6e231ca3 => (0x6e231ca3, 0x6e241cc4, 0x2e231c83, 0x4a0a016a),
            0x4ea31ca3 => (0x4ea31ca3, 0x4ea41cc4, 0x0ea31c83, 0x2a0a016a),
            _ => return None,
        };
        let body = body.strip_prefix(&[
            0xad7f9163, 0xf100818c, 0x9100816b, 0x4e208465, 0x4e208486, 0x6e253425, 0x6e263426,
            0x4e221ca5, 0x4e221cc6, left, right, 0xad3f9143, 0x9100814a, 0x54fffe61, 0xeb08027f,
            0x54000380, 0xb4000229,
        ])?;
        let [n2, l2, 0xaa0803e9, b2, 0x927dee68, 0xfc696aa3, 0x0e208464, 0x2e243424, 0x0e221c84, short_op, 0xfc296803, 0x91002129, 0xeb09011f, 0x54ffff01, 0xeb08027f, 0x54000160, mask, 0x38686aaa, sub, cmp, 0x1a9f312b, scalar_op, 0x3828680a, 0x91000508, 0xeb08027f, 0x54ffff01] =
            *body
        else {
            return None;
        };
        let lo = imm(sub, 0x5100014b)?;
        let n = imm(cmp, 0x7100017f)?;
        let xor = imm16(mask);
        if mask & !0x1fffe0 != 0x52800009
            || short_op != short
            || scalar_op != op
            || (op == 0x2a0a016a && (lo..lo + n).any(|b| b & xor != 0))
            || lane(*neg, 0x4f00e400)? != (256 - lo) & 255
            || lane(*len, 0x4f00e401)? != n
            || lane(*bits, 0x4f00e402)? != xor
            || *neg != n2 | 0x40000000
            || *len != l2 | 0x40000000
            || *bits != b2 | 0x40000000
            || (n2 | l2 | b2) & 0x40000000 != 0
        {
            return None;
        }
        return case_map(lo, n, xor);
    };
    // Two 16-byte loads in reverse order, REV64 and EXT exchange the
    // halves. The eight-byte and final one-byte loops must agree.
    let short = revops.strip_prefix(&[
        0x8b15026b, 0x927d066a, 0x927be669, 0xd100416b, 0x5280020c, 0x927be66d, 0xad7f8161,
        0x8b0c000e, 0xd10081ad, 0x9100818c, 0xd100816b, 0x4e200800, 0x4e200821, 0x6e004000,
        0x6e014021, 0xad3f85c0, 0xb5fffecd, 0xeb09027f, 0x540002a0, 0xb400034a,
    ])?;
    if short
        != [
            0xaa0903ea, 0x927dee69, 0xcb0a02ab, 0xcb090108, 0xd100216b, 0xfc736960, 0xd100216b,
            0x0e200800, 0xfc2a6800, 0x9100214a, 0xeb0a013f, 0x54ffff41, 0xeb09027f, 0x540000c0,
            0x385ffd0a, 0xeb15011f, 0x3829680a, 0x91000529, 0x54ffff81,
        ]
    {
        return None;
    }
    Some(rev())
}
fn mapped(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0xa9bd7bfd, 0xf9000bf5, 0xa9024ff4, 0x910003fd, 0xaa0103f3, 0xaa0803f4, empty, 0xaa0003f5, _, 0xaa1303e0, 0x52800021, _, fail, 0xf100227f, rest @ .., 0x52800020, 0xaa1303e1, error] =
        a
    else {
        return None;
    };
    if error >> 26 != 37 || *fail != 0xb4000000 | ((a.len() as u32 - 15) << 5) {
        return None;
    }
    shim(im, dest(pc, a, 8)?)?;
    byte_alloc(im, dest(pc, a, 11)?)?;
    let out = [
        0xa9000293, 0xf9000a93, 0xa9424ff4, 0xf9400bf5, 0xa8c37bfd, RET,
    ];
    let (head, skip, rest) = match *empty {
        0xb4000161 => (rest, 0x14000038, rest),
        0xb4000181 => (
            rest.strip_prefix(&[0x8b1302a8])?,
            0x1400002c,
            rest.strip_suffix(&[0xcb090108, 0x17fffff4])?,
        ),
        _ => return None,
    };
    let (r, j, op) = if *empty == 0xb4000181 {
        (0xaa1f03e9, 0x14000029, 0xf100827f)
    } else {
        (0xaa1f03e8, 0x14000030, 0xf100827f)
    };
    let dup = match head {
        [0x540000a2, z, b, 0x52800020, t, ..] if *z == r && *b == j && *t == skip => false,
        [0x54000142, z, b, 0x52800020, t @ ..] if *z == r && *b == j + 5 && t.starts_with(&out) => {
            true
        }
        _ => return None,
    };
    let start = if dup { 10 } else { 5 } + usize::from(*empty == 0xb4000181);
    let body = rest.get(start..)?.strip_suffix(&out)?;
    if body.first() != Some(&op) || body.get(2) != Some(&r) {
        return None;
    }
    transform(body)
}

// RangeInclusive with a stored start of one and a fresh exhaustion flag.
fn inclusive(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0xd10083ff, 0xa9017bfd, 0x910043fd, 0x52800028, 0x390033ff, 0x290083e8, 0x910013e0, _, 0xa9417bfd, 0x910083ff, RET] =
        a
    else {
        return None;
    };
    if fetch(im, dest(pc, a, 7)?, 22)?
        != [
            0x39402008, 0x37000088, 0x29402009, 0x6b09010a, 0x54000062, 0x2a1f03e0, RET,
            0x54000149, 0x2a2903eb, 0x5100094a, 0x0b0b010b, 0x1b092d6c, 0x9baa7d6a, 0x0b090189,
            0x8b4a052a, 0x2a0803e9, 0x14000002, 0x2a1f03ea, 0x6b08013f, 0x1a9f0128, 0x0b0a0100,
            RET,
        ]
    {
        return None;
    }
    Some(scalar(
        "n: u32",
        "u32",
        "let n = u64::from(n);\n    (n * (n + 1) / 2) as u32",
    ))
}
pub(super) fn recover(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    if im.b.raw || !im.unlinked.is_empty() {
        return None;
    }
    boxed_word(im, pc, a)
        .or_else(|| word_map(im, pc, a))
        .or_else(|| scalar_map(im, pc, a))
        .or_else(|| outlined_filter(im, pc, a))
        .or_else(|| mapped(im, pc, a))
        .or_else(|| inclusive(im, pc, a))
        .or_else(|| linear(im, pc, a))
        .or_else(|| utf8(im, pc, a))
        .or_else(|| filtered(im, pc, a))
}

// The RawVec result helper checks size and alignment, handles the empty
// vector with a dangling pointer, and writes the pointer only on success.
// Validate both paths with unit stride. Verify the nonempty allocation
// actually reaches malloc. The zeroed variant is unreachable with w1=0.
fn allocation(im: &Image, pc: u64) -> Option<()> {
    let code = fetch(im, pc, 43)?;
    let [0xa9bc7bfd, 0xf9000bf7, 0xa90257f6, 0xa9034ff4, 0x910003fd, 0x9bc07c69, 0xaa0803f3, 0xeb0903ff, 0x54000261, 0x9b007c76, 0xd2f00008, 0xaa0203f4, 0xcb020108, 0xaa0003f5, 0xeb0802df, 0x54000188, 0xb40001d6, 0x2a0103f7, _, 0xaa1603e0, 0xaa1403e1, 0x36000197, _, 0xb4000180, 0xaa1f03e8, 0xa9008275, 0x1400000b, 0x52800028, 0xf900067f, 0x14000008, 0xaa1f03e8, 0xa900d27f, 0x14000005, _, 0xb5fffec0, 0xa900da74, 0x52800028, 0xf9000268, 0xa9434ff4, 0xf9400bf7, 0xa94257f6, 0xa8c47bfd, RET] =
        code[..]
    else {
        return None;
    };
    shim(im, dest(pc, &code, 18)?)?;
    byte_alloc(im, dest(pc, &code, 33)?)
}
const RESERVE: [u32; 7] = [
    0xaa0103e2, 0xf9400801, 0xf9400008, 0xcb010108, 0xeb08005f, 0x54000048, RET,
];
// For an exact-size map, reserve(capacity) with length zero is a no-op.
// Verify this guard before using the known output allocation.
fn linear(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let (b, base);
    let (data, wrapped) = if let [0x8b010001, branch] = *a {
        base = target(at(pc, 1)?, branch, false)?;
        let head = fetch(im, base, 3)?;
        let len = match head[..] {
            [0xd10143ff, 0xa9027bfd, 0xa90357f6] => 48,
            [0xd10143ff, 0xa9027bfd, 0xf9001bf5] => 42,
            _ => return None,
        };
        b = fetch(im, base, len)?;
        (&b[..], true)
    } else {
        base = pc;
        (a, false)
    };
    let (alloc, reserve, expr) = match data {
        [0xd10143ff, 0xa9027bfd, 0xa90357f6, 0xa9044ff4, 0x910083fd, 0xaa0103f5, 0xaa0003f4, 0xaa0803f3, 0xcb000036, 0x910023e8, 0xcb000020, 0x2a1f03e1, 0x52800022, 0x52800023, _, 0xa94083e8, 0xf100051f, 0x540003a0, 0xf9400fe8, 0xcb1402a1, 0xf9000fff, 0xa900a3e0, 0x910023e0, _, 0xf9400fe8, 0xeb15029f, 0x54000180, 0xf9400be9, mask, 0x3840168b, sub, cmp, 0x1a9f314c, 0xf10006d6, combine, 0x3828692b, 0x91000508, 0x54ffff01, 0x3cc083e0, 0x3d800260, 0xf9000a68, 0xa9444ff4, 0xa94357f6, 0xa9427bfd, 0x910143ff, RET, 0xf9400fe1, _]
            if wrapped && mask & !0x1fffe0 == 0x5280000a =>
        {
            (14, 23, {
                let lo = imm(*sub, 0x5100016c)?;
                let width = imm(*cmp, 0x7100019f)?;
                let mask = imm16(*mask);
                // OR and XOR agree if every selected bit was originally clear.
                if *combine != 0x4a0b018b
                    && !(*combine == 0x2a0b018b && (lo..lo + width).all(|b| b & mask == 0))
                {
                    return None;
                }
                case_map(lo, width, mask)?
            })
        }
        [0xd10143ff, 0xa9027bfd, 0xf9001bf5, 0xa9044ff4, 0x910083fd, 0xaa0103f4, 0xaa0003f5, 0xaa0803f3, 0x910023e8, count, 0x2a1f03e1, 0x52800022, 0x52800023, _, 0xa94083e8, 0xf100051f, 0x54000300, 0xf9400fe8, remaining, 0xf9000fff, 0xa900a3e0, 0x910023e0, _, 0xf9400fe8, body @ .., 0x3cc083e0, 0x3d800260, 0xf9000a68, 0xa9444ff4, 0xf9401bf5, 0xa9427bfd, 0x910143ff, RET, 0xf9400fe1, _] =>
        {
            match (wrapped, *count, *remaining, body) {
                (
                    true,
                    0xcb000020,
                    0xcb150281,
                    [0xeb1402bf, 0x540000e0, 0xf9400be9, 0x385ffe8a, 0xeb15029f, 0x3828692a, 0x91000508, 0x54ffff81],
                ) => (),
                (
                    false,
                    0xaa0103e0,
                    0xaa1403e1,
                    [0xb4000114, 0xf9400be9, 0xd10006aa, 0x3874694b, 0xf1000694, 0x3828692b, 0x91000508, 0x54ffff81],
                ) => (),
                _ => return None,
            }
            (13, 22, rev())
        }
        _ => return None,
    };
    dest(base, data, data.len() - 1)?;
    if fetch(im, dest(base, data, reserve)?, 7)? != RESERVE {
        return None;
    }
    allocation(im, dest(base, data, alloc)?)?;
    Some(expr)
}

// Rust's UTF-8 validator. A call followed by a Result tag test alone is
// insufficient. Check every width entry, the ASCII scan, the special
// lead-byte ranges and the success and error exits of the helper.
fn width_table(t: &[u8]) -> bool {
    t.len() == 256
        && t.iter().enumerate().all(|(byte, &w)| {
            w == match byte {
                0..=127 => 1,
                194..=223 => 2,
                224..=239 => 3,
                240..=244 => 4,
                _ => 0,
            }
        })
}
fn utf8(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0xd100c3ff, 0xa9027bfd, 0x910083fd, 0x910023e8, _, 0xf94007e8, 0xf100011f, 0x1a9f17e0, 0xa9427bfd, 0x9100c3ff, RET] =
        a
    else {
        return None;
    };
    let p = dest(pc, a, 4)?;
    let h = fetch(im, p, 156)?;
    let table = select::address(at(p, 5)?, h[5], h[6], 12)?;
    if !width_table(&owned::read_only(im, table, 256)?)
        || h[..5] != [0xf1003c29, 0x9a8933ea, 0xb4001021, 0x91001c0b, 0xaa1f03e9]
    {
        return None;
    }
    let multibyte = h[7..].strip_prefix(&[
        0x927df16b, 0xcb00016b, 0x14000004, 0x910005a9, 0xeb01013f, 0x54000ee2, 0x38e9680d,
        0x37f802cd, 0x4b09016d, 0xf24009bf, 0x54000080, 0x91000529, 0x17fffff8, 0x91004129,
        0xeb0a013f, 0x540000c2, 0x8b09000d, 0xa94035ae, 0xaa0e01ad, 0xf201c1bf, 0x54ffff20,
        0xeb01013f, 0x54fffdc2, 0x38e9680d, 0x37fffd8d, 0x91000529, 0xeb09003f, 0x54ffff81,
        0x14000060,
    ])?;
    let long = multibyte.strip_prefix(&[
        0x92401dae, 0x12001dad, 0x386e698e, 0x710011df, 0x54000300, 0x71000ddf, 0x54000140,
        0x710009df, 0x54000c01, 0x9100052d, 0xeb0101bf, 0x54000ae2, 0x38ed680e, 0x310105df,
        0x54fffb0d, 0x14000059,
    ])?;
    // E0, ED, F0 and F4 need a narrower second-byte interval.
    let cont = long.strip_prefix(&[
        0x9100052e, 0xeb0101df, 0x54000a02, 0x386e680e, 0x710381bf, 0x54000260, 0x13001dce,
        0x7103b5bf, 0x54000301, 0x310185df, 0x540006ed, 0x1400004d, 0x9100052e, 0xeb0101df,
        0x54000882, 0x386e680e, 0x7103c1bf, 0x54000160, 0x13001dce, 0x7103d1bf, 0x54000241,
        0x3101c5df, 0x540002ed, 0x14000041, 0x121b09cd, 0x710281bf, 0x540004e0, 0x1400003d,
        0x510241cd, 0x7100c1bf, 0x540001e3, 0x14000039, 0x510385af, 0x710031ff, 0x54000302,
        0x310101df, 0x540003ab, 0x14000033,
    ])?;
    let out = cont.strip_prefix(&[
        0x5103c5ad, 0x710009bf, 0x5280002d, 0x54000608, 0x310101df, 0x5280002e, 0x540003aa,
        0x9100092d, 0xeb0101bf, 0x54000462, 0x38ed680d, 0x310105bf, 0x540002ac, 0x91000d2d,
        0xeb0101bf, 0x540003a2, 0x38ed680e, 0x310101df, 0x54fff3cb, 0x14000027, 0x121f19ad,
        0x7103b9bf, 0x5280002d, 0x54000381, 0x310101df, 0x5280002e, 0x5400012a, 0x9100092d,
        0xeb0101bf, 0x540001e2, 0x38ed680e, 0x310105df, 0x54fff20d,
    ])?;
    let error = [
        0xf9000509, 0x52800029, 0x3900410e, 0x3900450d, 0xf9000109, RET,
    ];
    let out = out
        .strip_prefix(&[0x5280002e, 0x5280004d])?
        .strip_prefix(&error)?;
    let out = out
        .strip_prefix(&[
            0xa9008500, 0xf900011f, RET, 0xf9000509, 0x52800029, 0x3900411f, 0x3900450d,
            0xf9000109, RET, 0x5280002d, 0x5280002e,
        ])?
        .strip_prefix(&error)?;
    if out.strip_prefix(&[0x5280002e, 0x5280006d])? != error {
        return None;
    }
    Some(scalar(
        "data: &[u8]",
        "bool",
        "std::str::from_utf8(data).is_ok()",
    ))
}

// When capacity is exhausted, the original vector is known to have a
// nonzero allocation. Follow only the alignment-one reallocation path.
fn byte_realloc(im: &Image, pc: u64) -> Option<()> {
    let pc = tail(im, pc)?;
    let v = fetch(im, pc, 17)?;
    let [0xd10103ff, 0xa9017bfd, 0xa90257f6, 0xa9034ff4, 0x910043fd, 0xaa0303f3, 0xaa0103f4, 0xf100405f, 0x54000128, 0xeb13005f, 0x540000e8, 0xaa1303e1, 0xa9434ff4, 0xa94257f6, 0xa9417bfd, 0x910103ff, j] =
        v[..]
    else {
        return None;
    };
    imported(im, target(at(pc, 16)?, j, false)?, "realloc")
}
fn reserve_one(im: &Image, p: u64) -> Option<()> {
    let r = fetch(im, p, 10)?;
    if !r.starts_with(&RESERVE) || r[7..9] != [0x52800023, 0x52800024] {
        return None;
    }
    let slow = target(at(p, 9)?, r[9], false)?;
    let h = fetch(im, slow, 8)?;
    if !matches!(
        h[..],
        [
            0xa9bf7bfd,
            0x910003fd,
            _,
            0xb100041f,
            0x54000061,
            0xa8c17bfd,
            RET,
            _
        ]
    ) {
        return None;
    }
    dest(slow, &h, 7)?;
    let grow = dest(slow, &h, 2)?;
    let g = fetch(im, grow, 40)?;
    // max(capacity * 2, length + 1, minimum_capacity)
    if !matches!(
        g[..],
        [
            0xb5000064,
            0xaa1f03e0,
            RET,
            0xab010048,
            0x54ffffa2,
            0xd10103ff,
            0xa9027bfd,
            0xf9001bf3,
            0x910083fd,
            0xf9400009,
            0xaa0303e2,
            0xaa0403e3,
            0xf9000fa0,
            0xd37ff92a,
            0xeb09051f,
            0x52800089,
            0x9a8a8108,
            0xf110049f,
            0x5280010a,
            0x9a9f3529,
            0xf100049f,
            0x9a890149,
            0xeb09011f,
            0x9a898113,
            0x910023e8,
            0xaa1303e1,
            _,
            0xf94007e8,
            0xf100051f,
            0x54000061,
            0xa94107e0,
            0x14000005,
            0xf9400be8,
            0xf9400fa9,
            0x92800000,
            0xa9002133,
            0xa9427bfd,
            0xf9401bf3,
            0x910103ff,
            RET
        ]
    ) {
        return None;
    }
    let finish = dest(grow, &g, 26)?;
    let f = fetch(im, finish, 63)?;
    if f[..35]
        != [
            0xd10103ff, 0xa9017bfd, 0xf90013f5, 0xa9034ff4, 0x910043fd, 0xaa0803f3, 0x9bc17c68,
            0xaa1f03e9, 0x5280010a, 0xeb0803ff, 0x52800028, 0x540005a1, 0x9b017c74, 0xd2f0000b,
            0xaa0203f5, 0xcb02016b, 0xeb0b029f, 0x540004e8, 0xb4000103, 0xf9400008, 0xb40000e8,
            0x9b037d08, 0xf9400400, 0x910023e9, 0xf9000fb5, 0x14000003, 0xaa1f03e8, 0x910063a9,
            0xf9000128, 0xf9400fa8, 0xb4000108, 0xf94007e1, 0xb4000121, 0xaa1503e2, 0xaa1403e3,
        ]
        || f[36..38] != [0xb5000160, 0x1400000f]
        || f[47..]
            != [
                0xaa1f03e8, 0xf9000660, 0x14000005, 0xaa1503e0, 0xb5ffff80, 0x52800028, 0xf9000675,
                0x5280020a, 0xaa1403e9, 0xf82a6a69, 0xf9000268, 0xa9434ff4, 0xf94013f5, 0xa9417bfd,
                0x910103ff, RET,
            ]
    {
        return None;
    }
    byte_realloc(im, dest(finish, &f, 35)?)
}
fn grow_one(im: &Image, p: u64) -> Option<()> {
    // Two calling conventions for finish_grow. The second keeps the
    // old capacity and pointer in registers until the call.
    let g = fetch(im, p, 28)?;
    let (call, n) = match g[..] {
        [0xd10103ff, 0xa9027bfd, 0xa9034ff4, 0x910083fd, 0xf9400009, 0x9100042a, 0x52800108, 0xaa0003f3, 0xd37ff929, 0xeb09015f, 0x9a819529, 0xf100213f, 0x9a888134, 0x910023e8, 0xaa1403e1, _, ..] => {
            (15, 33)
        }
        [0xd10103ff, 0xa9027bfd, 0xa9034ff4, 0x910083fd, 0xa9400808, 0x9100042b, 0x52800109, 0xaa0003f3, 0x910023e0, 0xd37ff90a, 0xeb0a017f, 0x9a81954a, 0xaa0803e1, 0xf100215f, 0x9a898154, 0xaa1403e3, _, ..] => {
            (16, 39)
        }
        _ => return None,
    };
    if g[call + 1..call + 11]
        != [
            0xf94007e8, 0xf100051f, 0x540000e0, 0xf9400be8, 0xa9002274, 0xa9434ff4, 0xa9427bfd,
            0x910103ff, RET, 0xa94107e0,
        ]
    {
        return None;
    }
    dest(p, &g, call + 11)?;
    let finish = dest(p, &g, call)?;
    let f = fetch(im, finish, n)?;
    let realloc = match f[..] {
        [0xa9be7bfd, 0xa9014ff4, 0x910003fd, 0xaa0803f3, 0xb7f80181, 0xaa0103f4, 0xf9400001, 0xb40001a1, 0xf9400400, 0x52800022, 0xaa1403e3, _, 0xb40001a0, 0xaa1f03e8, 0xf9000660, 0x1400000c, ..]
            if n == 33 && f[28..] == [0xf8296a74, 0xf9000268, 0xa9414ff4, 0xa8c27bfd, RET] =>
        {
            11
        }
        [0xa9be7bfd, 0xa9014ff4, 0x910003fd, 0xaa0003f4, 0xb7f801e3, 0xaa0303f3, 0xb4000281, 0xaa0203e0, 0x52800022, 0xaa1303e3, _, 0xb4000280, 0xf9000680, 0x52800209, 0xf8296a93, 0xf900029f, 0xa9414ff4, 0xa8c27bfd, RET, ..]
            if n == 39 =>
        {
            10
        }
        _ => return None,
    };
    byte_realloc(im, dest(finish, &f, realloc)?)
}
const FILTER_START: [u32; 6] = [
    0xd10183ff, 0xa9027bfd, 0xf9001bf7, 0xa90457f6, 0xa9054ff4, 0x910083fd,
];
const FILTER_END: [u32; 6] = [
    0xa9454ff4, 0xf9401bf7, 0xa94457f6, 0xa9427bfd, 0x910183ff, RET,
];
fn filtered(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    // Require the same skipped byte in the initial scan and steady loop.
    // Prove the loop appends exactly once on inequality and preserves order.
    let omit = if let [0x8b010001, j] = *a {
        let p = target(at(pc, 1)?, j, false)?;
        let head = fetch(im, p, 23)?;
        if !head.starts_with(&FILTER_START) {
            return None;
        }
        let [0xaa0103f4, 0xaa0003f5, 0xaa0803f3, 0xeb1402bf, z, 0x384016b6, cmp, 0x54ffff80, 0x910023e8, 0x52800100, 0x2a1f03e1, 0x52800022, 0x52800023, _, 0xa94083e8, 0xf100051f, fail] =
            head[6..]
        else {
            return None;
        };
        let k = imm(cmp, 0x710002df)?;
        let (n, call) = match (z, fail) {
            (0x54000460, 0x540004a0) => (61, 43),
            (0x54000420, 0x54000460) => (59, 38),
            (0x54000440, 0x54000480) => (60, 39),
            _ => return None,
        };
        let g = fetch(im, p, n)?;
        let body = g[23..n - 2].strip_suffix(&FILTER_END)?.strip_suffix(&[
            0x52800028, 0xf9000a7f, 0xa900227f, 0x14000005, 0x3cc083e0, 0xf9400fe8, 0x3d800260,
            0xf9000a68,
        ])?;
        match body {
            [0xf9400fe8, 0x39000116, 0xa900a3e0, 0x52800028, 0xf9000fe8, 0xeb1402bf, 0x54000260, 0x384016b6, test, 0x54ffff80, 0xf9400ff7, 0xf94007e8, 0xeb0802ff, 0x54000081, 0x910023e0, 0x52800021, _, 0xf9400be8, 0x38376916, 0x910006e8, 0x17fffff0]
                if *test == cmp => {}

            [0xf9400fe8, 0x52800029, 0x39000116, 0xa900a3e0, 0x14000004, 0xf9400be8, 0x910006e9, 0x38376916, 0xf9000fe9, 0xeb1402bf, 0x54000200, 0x384016b6, test, 0x54ffff80, 0xf9400ff7, 0xf94007e8, 0xeb0802ff, 0x54fffe81, 0x910023e0, 0x52800021, _, 0x17fffff0]
                if *test == cmp =>
            {
                ()
            }
            [0xf9400fe8, 0x39000116, 0x52800036, 0xa900a3e0, 0xf9000ff6, 0xeb1402bf, 0x54000240, 0x384016b7, test, 0x54ffff80, 0xf94007e8, 0xeb0802df, 0x54000081, 0x910023e0, 0x52800021, _, 0xf9400be8, 0x38366917, 0x910006d6, 0x17fffff1]
                if imm(*test, 0x710002ff)? == k =>
            {
                ()
            }
            _ => return None,
        }
        if g[n - 2] != 0xf9400fe1 {
            return None;
        }
        dest(p, &g, n - 1)?;
        allocation(im, dest(p, &g, 19)?)?;
        reserve_one(im, dest(p, &g, call)?)?;
        k
    } else {
        if !matches!(a.len(), 57 | 62) || !a.starts_with(&FILTER_START) {
            return None;
        }
        let [0xaa0003f4, 0xaa0803f3, 0x8b010016, 0xb40003e1, 0x38401695, 0xd1000421, cmp, 0x54ffff80, _, 0x52800100, 0x52800021, _, fail, 0x39000015, 0x52800108, 0x52800035, 0xa90083e8, 0xf9000ff5, 0xeb16029f, done, 0x38401697, test, 0x54ffff80, 0xf94007e8, 0xeb0802bf, 0x54000080, 0x38356817, 0x910006b5, 0x17fffff5, 0x910023e0, 0xaa1503e1, _, 0xf9400be0, 0x17fffff9, 0x52800028, 0xf9000a7f, 0xa900227f, end @ .., 0x52800020, 0x52800101, _] =
            &a[6..]
        else {
            return None;
        };
        let k = imm(*cmp, 0x710002bf)?;
        if imm(*test, 0x710002ff)? != k {
            return None;
        }
        let empty = end
            .strip_suffix(&FILTER_END)?
            .strip_suffix(&[0x3cc083e0, 0xf9400fe8, 0x3d800260, 0xf9000a68])?;
        if !((*fail == 0xb4000480 && *done == 0x54000260 && empty == [0x14000005])
            || (*fail == 0xb4000520 && *done == 0x54000300 && empty == FILTER_END))
        {
            return None;
        }
        shim(im, dest(pc, a, 14)?)?;
        byte_alloc(im, dest(pc, a, 17)?)?;
        grow_one(im, dest(pc, a, 37)?)?;
        dest(pc, a, a.len() - 1)?;
        k
    };
    Some(vec_expr(&format!(
        "data.iter().copied().filter(|&byte| byte != {omit}).collect()"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupted_width_entries_are_rejected() {
        let mut widths = [0; 256];
        widths[..128].fill(1);
        widths[194..224].fill(2);
        widths[224..240].fill(3);
        widths[240..245].fill(4);
        assert!(width_table(&widths));
        for n in 0..256 {
            widths[n] ^= 1;
            assert!(!width_table(&widths));
            widths[n] ^= 1
        }
    }
    #[test]
    fn valid_transforms_and_ranges() {
        assert!(case_map(97, 26, 32).unwrap().contains("to_ascii_uppercase"));
        assert!(case_map(65, 26, 32).unwrap().contains("to_ascii_lowercase"));
        assert!(case_map(201, 56, 1).is_none());
        assert!(case_map(112, 5, 4).unwrap().contains("112..=116"));
    }
}

// A successful allocation of one word, followed by exactly one store.
// Verify the shim and the allocator's fast path for size == alignment.
fn boxed_word(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0xa9be7bfd, 0xf9000bf3, 0x910003fd, 0x2a0003f3, _, 0x52800080, 0x52800081, _, 0xb40000a0, 0xb9000013, 0xf9400bf3, 0xa8c27bfd, RET, 0x52800080, 0x52800081, _] =
        *a
    else {
        return None;
    };
    shim(im, dest(pc, a, 4)?)?;
    byte_alloc(im, dest(pc, a, 7)?)?;
    dest(pc, a, 15)?;
    Some(scalar("value: u32", "Box<u32>", "Box::new(value)"))
}

// Vectorized map with a separate scalar remainder. Prove matching constants,
// element stride, capacity and length. A nonempty &[u32] has at least four bytes.
// Rust sometimes passes the end pointer to an outlined exact-size iterator.
// In both forms, try_allocate_in receives (count, false, 4, 4). Verify every
// pointer step, both exits and the three fields of the returned vector.
fn scalar_map(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let (pc, body, call, op) = if let [0x8b010801, b] = *a {
        let p = target(at(pc, 1)?, b, false)?;
        let ins = fetch(im, p, 38)?;
        let [0xd10143ff, 0xa9027bfd, 0xa90357f6, 0xa9044ff4, 0x910083fd, 0xcb000029, 0xaa0103f6, 0xaa0003f4, 0xd342fd33, 0xaa0803f5, 0x910023e8, 0x2a1f03e1, 0x52800082, 0x52800083, 0xaa1303e0, _, 0xa94083e8, 0xf100051f, 0x54000240, 0xf9400fe8, 0xeb16029f, 0x54000100, 0xaa0803e9, 0xaa1303ea, 0xb840468b, 0xf100054a, op, 0xb800452b, 0x54ffff81, 0xa90022a0, 0xf9000ab3, 0xa9444ff4, 0xa94357f6, 0xa9427bfd, 0x910143ff, RET, 0xf9400fe1, _] =
            ins[..]
        else {
            return None;
        };
        (p, ins, 15, op)
    } else {
        let [0xd10143ff, 0xa9027bfd, 0xf9001bf5, 0xa9044ff4, 0x910083fd, 0xaa0103f4, 0xaa0003f5, 0xaa0803f3, 0x910023e8, 0xaa0103e0, 0x2a1f03e1, 0x52800082, 0x52800083, _, 0xa94083e8, 0xf100051f, 0x54000220, 0xf9400fe8, 0xb4000114, 0xaa0803e9, 0xaa1403ea, 0xb84046ab, 0xf100054a, op, 0xb800452b, 0x54ffff81, 0xa9002260, 0xf9000a74, 0xa9444ff4, 0xf9401bf5, 0xa9427bfd, 0x910143ff, RET, 0xf9400fe1, _] =
            *a
        else {
            return None;
        };
        (pc, a.to_vec(), 13, op)
    };
    allocation(im, dest(pc, &body, call)?)?;
    dest(pc, &body, body.len() - 1)?;
    let method = match op & !0x3ffc00 {
        0x1100016b => "wrapping_add",
        0x5100016b => "wrapping_sub",
        _ => return None,
    };
    Some(scalar(
        "data: &[u32]",
        "Vec<u32>",
        format!(
            "data.iter().map(|&item| item.{method}({})).collect()",
            imm12(op)
        ),
    ))
}

fn word_map(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0xa9bd7bfd, 0xa90157f6, 0xa9024ff4, 0x910003fd, 0xaa0103f3, 0xaa0803f4, 0xb4000181, 0xaa0003f5, 0xd37ef676, _, 0xaa1603e0, 0x52800081, _, fail, 0xf100227f, split, 0xaa1f03e8, jump, 0x52800080, head @ .., 0x927de66b, 0xad7f8941, 0xf100216b, 0x9100814a, 0x4ea08421, 0x4ea08442, 0xad3f8921, 0x91008129, 0x54ffff21, 0x14000008, 0x52800080, 0xaa1603e1, _, 0xb8687aa9, add, 0xb8287809, 0x91000508, 0xeb08027f, 0x54ffff61, 0xa9000293, 0xf9000a93, 0xa9424ff4, 0xa94157f6, 0xa8c37bfd, RET] =
        a
    else {
        return None;
    };
    // Either branch to the final stores or return through their exact duplicate.
    // The second form shifts both forward branch targets by five words.
    let (fail, jump, init) = match (*split, head) {
        (0x540000a2, [0x14000019, i @ ..]) if i.len() == 5 => (*fail, *jump, i),
        (0x540000a2, [0x14000018, i @ ..]) if i.len() == 4 => (*fail, *jump, i),
        (0x54000142, [0xa9000293, 0xf9000a93, 0xa9424ff4, 0xa94157f6, 0xa8c37bfd, RET, i @ ..]) => {
            (fail.checked_sub(5 << 5)?, jump.checked_sub(5)?, i)
        }
        _ => return None,
    };
    let k = match (fail, jump, init) {
        (0xb40002c0, 0x14000015, [mov, 0x91004009, 0x910042aa, 0x4e040d00, 0x927de668])
            if mov & !0x1fffe0 == 0x52800008 =>
        {
            imm16(*mov)
        }
        (0xb40002a0, 0x14000014, [mov, 0x927de668, 0x91004009, 0x910042aa])
            if mov & !0x703e0 == 0x4f000400 =>
        {
            ((mov >> 11) & 224) | ((mov >> 5) & 31)
        }
        _ => return None,
    };
    if add & !0x3ffc00 != 0x11000129 || k != imm12(*add) {
        return None;
    }
    shim(im, dest(pc, a, 9)?)?;
    byte_alloc(im, dest(pc, a, 12)?)?;
    dest(pc, a, a.len() - 13)?;
    Some(scalar(
        "data: &[u32]",
        "Vec<u32>",
        format!(
            "data.iter().map(|&item| item.wrapping_add({})).collect()",
            k
        ),
    ))
}

// An outlined filter using direct RawVec reservation. The slow path is
// reached only after a successful initial allocation with capacity eight.
fn outlined_filter(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let [0x8b010001, j] = *a else { return None };
    let p = target(at(pc, 1)?, j, false)?;
    let mut v = fetch(im, p, 60)?;
    // Fold a duplicated restore sequence only after checking both branches.
    let split = v[46..52] == FILTER_END;
    if split {
        let full = fetch(im, p, 65)?;
        if full[56..62] != FILTER_END || full[18] != 0xb4000580 || full[25] != 0x54000360 {
            return None;
        }
        dest(p, &full, 64)?;
        v[18] = 0xb40004e0;
        v[25] = 0x540002c0;
        v[46] = 0x14000005;
        v[47..59].copy_from_slice(&full[52..64]);
    }
    let [0xaa0103f4, 0xaa0003f5, 0xaa0803f3, 0xeb1402bf, 0x54000420, 0x384016b6, cmp, 0x54ffff80, _, 0x52800100, 0x52800021, _, 0xb40004e0, 0x39000016, 0x52800108, 0x52800036, 0xa90083e8, 0xf9000ff6, 0xeb1402bf, 0x540002c0, 0x384016b7, test, 0x54ffff80, 0xf94007e8, 0xeb0802df, 0x54000080, 0x38366817, 0x910006d6, 0x17fffff5, 0x910023e0, 0xaa1603e1, 0x52800022, 0x52800023, 0x52800024, _, 0xf9400be0, 0x17fffff6, 0x52800028, 0xf9000a7f, 0xa900227f, 0x14000005, 0x3cc083e0, 0xf9400fe8, 0x3d800260, 0xf9000a68] =
        *v.strip_prefix(&FILTER_START)?.get(..45)?
    else {
        return None;
    };
    if v[51..57] != FILTER_END || v[57..59] != [0x52800020, 0x52800101] {
        return None;
    }
    let k = imm(cmp, 0x710002df)?;
    if k > 255 || imm(test, 0x710002ff)? != k {
        return None;
    }
    shim(im, dest(p, &v, 14)?)?;
    byte_alloc(im, dest(p, &v, 17)?)?;
    if !split {
        dest(p, &v, 59)?;
    }
    let grow = dest(p, &v, 40)?;
    let g = fetch(im, grow, 38)?;
    if g[4] == 0xaa0403e5 {
        grow_direct(im, grow, &g)?;
        return Some(vec_expr(&format!(
            "data.iter().copied().filter(|&byte| byte != {k}).collect()"
        )));
    }
    if !matches!(
        g[..],
        [
            0xd10103ff,
            0xa9027bfd,
            0xa9034ff4,
            0x910083fd,
            0xb5000064,
            0xaa1f03e0,
            _,
            0xab010048,
            0x54ffffa2,
            0xf9400009,
            0x5280010a,
            0xaa0303e2,
            0xaa0403e3,
            0xaa0003f4,
            0xd37ff929,
            0xeb09011f,
            0x9a898108,
            0xf110049f,
            0x52800089,
            0x9a9f3529,
            0xf100049f,
            0x9a890149,
            0xeb09011f,
            0x9a898113,
            0x910023e8,
            0xaa1303e1,
            _,
            0xf94007e8,
            0xf100051f,
            0x540000e0,
            0xf9400be8,
            0xa9002293,
            0xa9434ff4,
            0xa9427bfd,
            0x910103ff,
            RET,
            0xa94107e0,
            _
        ]
    ) {
        return None;
    }
    dest(grow, &g, 6)?;
    dest(grow, &g, 37)?;
    let end = dest(grow, &g, 26)?;
    let f = fetch(im, end, 46)?;
    if !matches!(
        f[..],
        [
            0xa9bd7bfd,
            0xf9000bf5,
            0xa9024ff4,
            0x910003fd,
            0xaa0803f3,
            0x9bc17c68,
            0xaa1f03e9,
            0x5280010a,
            0xeb0803ff,
            0x52800028,
            0x540003c1,
            0x9b017c74,
            0xd2f0000b,
            0xaa0203f5,
            0xcb02016b,
            0xeb0b029f,
            0x54000308,
            0xf9400008,
            0xb4000108,
            0x9b037d01,
            0xf9400400,
            0xaa1503e2,
            0xaa1403e3,
            _,
            0xb5000180,
            0x14000007,
            0xb4000134,
            _,
            0xaa1403e0,
            0xaa1503e1,
            _,
            0xb50000a0,
            0x52800028,
            0xf9000675,
            0x14000004,
            0xaa1503e0,
            0xaa1f03e8,
            0xf9000660,
            0x5280020a,
            0xaa1403e9,
            0xf82a6a69,
            0xf9000268,
            0xa9424ff4,
            0xf9400bf5,
            0xa8c37bfd,
            RET
        ]
    ) {
        return None;
    }
    byte_realloc(im, dest(end, &f, 23)?)?;
    Some(vec_expr(&format!(
        "data.iter().copied().filter(|&byte| byte != {k}).collect()"
    )))
}

// In this ABI the nonempty buffer is passed as a pair of registers
// (old capacity, old pointer), with the result returned through x0.
fn grow_direct(im: &Image, p: u64, g: &[u32]) -> Option<()> {
    if !matches!(
        g,
        [
            0xd10103ff,
            0xa9027bfd,
            0xa9034ff4,
            0x910083fd,
            0xaa0403e5,
            0xb5000064,
            0xaa1f03e0,
            _,
            0xab010048,
            0x54ffffa2,
            0xa9400801,
            0x5280010a,
            0xaa0303e4,
            0xaa0003f4,
            0x910023e0,
            0xd37ff829,
            0xeb09011f,
            0x9a898108,
            0xf11004bf,
            0x52800089,
            0x9a9f3529,
            0xf10004bf,
            0x9a890149,
            0xeb09011f,
            0x9a898113,
            0xaa1303e3,
            _,
            0xf94007e8,
            0xf100051f,
            0x540000e0,
            0xf9400be8,
            0xa9002293,
            0xa9434ff4,
            0xa9427bfd,
            0x910103ff,
            RET,
            0xa94107e0,
            _
        ]
    ) {
        return None;
    }
    dest(p, g, 7)?;
    dest(p, g, 37)?;
    let target = dest(p, g, 26)?;
    let f = fetch(im, target, 45)?;
    if !matches!(
        f[..],
        [
            0xa9bd7bfd,
            0xf9000bf5,
            0xa9024ff4,
            0x910003fd,
            0x9bc37ca8,
            0xaa0003f3,
            0xaa1f03e9,
            0x5280010a,
            0xeb0803ff,
            0x52800028,
            0x540003a1,
            0x9b037cb4,
            0xd2f0000b,
            0xaa0403f5,
            0xcb04016b,
            0xeb0b029f,
            0x540002e8,
            0xb4000101,
            0x9b017ca1,
            0xaa0203e0,
            0xaa1503e2,
            0xaa1403e3,
            _,
            0xb5000180,
            0x14000007,
            0xb4000134,
            _,
            0xaa1403e0,
            0xaa1503e1,
            _,
            0xb50000a0,
            0x52800028,
            0xf9000675,
            0x14000004,
            0xaa1503e0,
            0xaa1f03e8,
            0xf9000660,
            0x5280020a,
            0xaa1403e9,
            0xf82a6a69,
            0xf9000268,
            0xa9424ff4,
            0xf9400bf5,
            0xa8c37bfd,
            RET
        ]
    ) {
        return None;
    }
    byte_realloc(im, dest(target, &f, 22)?)
}
