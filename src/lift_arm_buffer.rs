// Constant writes made after a checked allocation. Require proof of the
// allocator path, result layout, every written byte, and the error branch.
use super::super::detail::select::adr;
use super::*;

fn put(dst: &mut [Option<u8>], at: usize, src: &[u8]) -> Option<()> {
    for (out, &b) in dst
        .get_mut(at..at.checked_add(src.len())?)?
        .iter_mut()
        .zip(src)
    {
        if out.replace(b).is_some_and(|old| old != b) {
            return None;
        }
    }
    Some(())
}
fn mov(w: u32, d: u32) -> Option<u64> {
    (w & !0x1fffe0 == 0x52800000 | d).then(|| u64::from((w >> 5) & 65535))
}
pub(super) fn fixed(im: &Image, pc: u64, a: &[u32]) -> Option<Model> {
    if a.len() < 18 || a.len() > 72 || im.b.raw || !im.unlinked.is_empty() {
        return None;
    }
    let addr = |i: usize| pc.checked_add(i as u64 * 4);
    let call = |i: usize| -> Option<Inst> {
        if a.get(i)? >> 26 != 0x25 {
            return None;
        }
        let ins = arm_owned::instruction(im, addr(i)?)?.1;
        matches!(ins.flow, Flow::Call(_)).then_some(ins)
    };
    let (begin, end, stride, count, heap) = match a {
        [0xa9be7bfd, 0xf9000bf3, 0x910003fd, 0xaa0803f3, _, size, align, _, guard, .., 0xf9400bf3, 0xa8c27bfd, 0xd65f03c0, ea, es, _] =>
        {
            let shim = call(4)?;
            let Flow::Call(dst) = shim.flow else {
                return None;
            };
            if !im
                .import_target(dst, &shim)
                .is_some_and(|(s, _)| rust_shim(s))
                && arm_owned::instruction(im, dst)?.0 != 0xd65f03c0
            {
                return None;
            }
            let n = mov(*size, 0)?;
            let stride = mov(*align, 1)?;
            if !matches!(stride, 1 | 2 | 4 | 8)
                || n % stride != 0
                || mov(*ea, 0)? != stride
                || mov(*es, 1)? != n
                || *guard != 0xb4000000 | (((a.len() as u32) - 3 - 8) << 5)
            {
                return None;
            }
            call(a.len() - 1)?;
            arm_alloc(im, &call(7)?, n, stride)?;
            (9, a.len() - 6, stride, n / stride, 0usize)
        }
        [0xd10103ff, 0xa9027bfd, 0xf9001bf3, 0x910083fd, 0xaa0803f3, 0x910023e8, size, 0x2a1f03e1, align, width, _, 0xa94083e8, 0xf100051f, guard, .., 0xa9427bfd, 0xf9401bf3, 0x910103ff, 0xd65f03c0, 0xf9400fe1, _] =>
        {
            let n = mov(*size, 0)?;
            let stride = mov(*align, 2)?;
            if !matches!(stride, 1 | 2 | 4 | 8)
                || mov(*width, 3)? != stride
                || n * stride > 128
                || n == 0
                || *guard != 0x54000000 | (((a.len() as u32) - 2 - 13) << 5)
            {
                return None;
            }
            let Flow::Call(target) = call(10)?.flow else {
                return None;
            };
            call(a.len() - 1)?;
            arm_owned::allocation(im, target, n, stride)?;
            (14, a.len().checked_sub(6)?, stride, n, 8usize)
        }
        _ => return None,
    };
    let mut dst = vec![None; (count * stride) as usize];
    let mut r = [None; 32];
    let mut v: [Option<Vec<u8>>; 32] = Default::default();
    let mut pointer = heap == 0;
    let (mut pair, mut length) = (false, false);
    for j in begin..end {
        let w = a[j];
        let d = (w & 31) as usize;
        let s = ((w >> 5) & 31) as usize;
        let k = ((w >> 10) & 4095) as usize;
        let scratch = (8..=17).contains(&d) && d != heap;
        if w == 0xd503201f {
            continue;
        }
        if w == 0xf9400fe8 && heap == 8 && !pointer {
            pointer = true;
        } else if heap == 8
            && pair
            && pointer
            && j + 2 == end
            && mov(w, 8) == Some(count)
            && a[j + 1] == 0xf9000a68
        {
            // The heap pointer has been saved. Its register is now reused as length.
            r[8] = Some(count)
        } else if w & !31 == 0xa9000260 && heap == 0 && !pair && r[d] == Some(count) {
            pair = true
        } else if w == 0xa9002260 && heap == 8 && pointer && !pair {
            pair = true
        } else if w & !31 == 0xf9000a60 && r[d] == Some(count) && !length {
            length = true
        } else if scratch && w & 0x1f000000 == 0x10000000 {
            r[d] = Some(adr(addr(j)?, w, d as u32)?)
        } else if scratch && w & 0xffc00000 == 0x91000000 {
            r[d] = Some(r[s]?.checked_add(k as u64)?)
        } else if scratch && matches!(w & 0x7f800000, 0x52800000 | 0x72800000) {
            let shift = ((w >> 21) & 3) * 16;
            let bits = if w >> 31 == 0 { 32 } else { 64 };
            if shift >= bits {
                return None;
            }
            let x = u64::from(w >> 5 & 65535) << shift;
            let prev = if w & 0x20000000 != 0 { r[d]? } else { 0 };
            r[d] = Some(((prev & !(65535u64 << shift)) | x) & mask(bits as u8));
        } else if scratch && w & 0xffc00000 == 0xf9400000 {
            let at = r[s]?.checked_add(k as u64 * 8)?;
            r[d] = Some(read(&read_only(im, at, 8)?, 0, 8)?);
        } else if matches!(w & 0xffc00000, 0xfd400000 | 0x3dc00000 | 0xbd400000) {
            let sz = match w >> 24 {
                0xfd => 8,
                0xbd => 4,
                _ => 16,
            };
            v[d] = Some(read_only(im, r[s]?.checked_add(k as u64 * sz)?, sz)?)
        } else if pointer && s == heap {
            match w & 0xffc00000 {
                0xfd000000 | 0x3d800000 | 0xbd000000 => {
                    let sz = match w >> 24 {
                        0xfd => 8,
                        0xbd => 4,
                        _ => 16,
                    };
                    put(&mut dst, k * sz, v[d].as_ref()?.get(..sz)?)?;
                }
                0xad000000 => {
                    let off = ((w >> 15) & 127) as usize * 16;
                    for (i, t) in [d, ((w >> 10) & 31) as usize].into_iter().enumerate() {
                        put(&mut dst, off + i * 16, v[t].as_ref()?.get(..16)?)?;
                    }
                }
                _ if matches!(w & 0x3fc00000, 0x39000000) || w & 0x3fe00c00 == 0x38000000 => {
                    let sz = 1usize << (w >> 30);
                    let off = if w & 0x01000000 != 0 {
                        k * sz
                    } else {
                        ((w >> 12) & 511) as usize
                    };
                    put(&mut dst, off, &r[d]?.to_le_bytes()[..sz])?;
                }
                _ => return None,
            }
        } else {
            return None;
        }
    }
    if !length || !pair || !pointer {
        return None;
    }
    finish_typed(dst, stride)
}
