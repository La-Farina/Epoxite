//! Recover map/reduce loops. Decode the scalar tail first. A vector path
//! only qualifies if it implements the same reduction for every lane.
use super::*;
const RET: u32 = 0xd65f03c0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Map {
    Id,
    Plus(u32),
    Times(u32),
    Xor(u32),
    Mask(u32),
    Or(u32),
    Rol(u32),
    Shr(u32),
    Reverse,
    Swap,
    Square,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    Sum,
    Xor,
    Max,
    Rotate(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    bytes: bool,
    map: Map,
    reduce: Fold,
}
impl Plan {
    fn emit(self) -> String {
        let e = match self.map {
            Map::Id => "v".into(),
            Map::Plus(k) => format!("v.wrapping_add({k})"),
            Map::Times(k) => format!("v.wrapping_mul({k})"),
            Map::Xor(k) => format!("v ^ {k}"),
            Map::Mask(k) => format!("v & {k}"),
            Map::Or(k) => format!("v | {k}"),
            Map::Rol(k) => format!("v.rotate_left({k})"),
            Map::Shr(k) => format!("v >> {k}"),
            Map::Reverse => "v.reverse_bits()".into(),
            Map::Swap => "v.swap_bytes()".into(),
            Map::Square => "v.wrapping_mul(v)".into(),
        };
        let (param, item) = if self.bytes {
            ("data: &[u8]", format!("u32::from({e})"))
        } else {
            ("data: &[u32]", e)
        };
        let fold = match self.reduce {
            Fold::Max => "max().unwrap_or(0)".into(),
            Fold::Sum => "fold(0, u32::wrapping_add)".into(),
            Fold::Xor => "fold(0, |acc, item| acc ^ item)".into(),
            Fold::Rotate(n) => {
                format!("fold(0u32, |acc, item| acc.rotate_right({n}).wrapping_add(item))")
            }
        };
        scalar(param, "u32", format!("data.iter().map(|&v| {item}).{fold}"))
    }
}
// One aligned post-index load and exactly one decrement. The back edge
// has to target the load, never the setup or an inner arithmetic operation.
fn back(op: u32, distance: usize) -> bool {
    op == 0x54000001 | (((distance as u32).wrapping_neg() & 0x7ffff) << 5)
}
fn logical(op: u32) -> Option<u32> {
    crate::decompile_aarch64_ir::decode_mask(0, (op >> 16) & 63, (op >> 10) & 63, 32)
        .map(|k| k as u32)
}
fn transform(
    a: &[u32],
    r: u32,
    bytes: bool,
    mut narrow: bool,
    constant: Option<(u32, u32)>,
) -> Option<Map> {
    let rr = (r << 5) | r;
    let a = if bytes && a.len() > 1 && a.last() == Some(&(0x12001c00 | rr)) {
        narrow = true;
        &a[..a.len() - 1]
    } else {
        a
    };
    if let Some((c, k)) = constant {
        return (a == [0x4a000000 | rr | (c << 16)] && (!bytes || k < 256)).then_some(Map::Xor(k));
    }
    let map = match *a {
        [] => Map::Id,
        [i] if i & !0x3ffc00 == 0x11000000 | rr && (!bytes || narrow) => {
            Map::Plus(imm12(i) & if bytes { 255 } else { u32::MAX })
        }
        [i] if i & !0x3ffc00 == 0x12000000 | rr => {
            Map::Mask(logical(i)? & if bytes { 255 } else { u32::MAX })
        }
        [i] if i & !0x3ffc00 == 0x32000000 | rr && (!bytes || logical(i)? < 256) => {
            Map::Or(logical(i)?)
        }
        [i] if !bytes && i & !0x7c00 == 0x0b000000 | rr | (r << 16) => {
            Map::Times((1u32 << ((i >> 10) & 31)) + 1)
        }
        [i] if !bytes && i == 0x1b007c00 | rr | (r << 16) => Map::Square,
        [i] if !bytes && i == 0x5ac00800 | rr => Map::Swap,
        [i] if i & !0x1f0000 == 0x53007c00 | rr && (!bytes || ((i >> 16) & 31) < 8) => {
            Map::Shr((i >> 16) & 31)
        }
        [i] if !bytes && i & !0x7c00 == 0x13800000 | rr | (r << 16) => {
            Map::Rol((32 - ((i >> 10) & 31)) % 32)
        }
        [i, j] if bytes && i == 0x5ac00000 | rr && j == 0x53187c00 | rr => Map::Reverse,
        [i, j]
            if bytes
                && narrow
                && i & !0x1f0000 == 0x53007c00 | (r << 5) | (r + 1)
                && j & !0x7c00 == 0x2a000000 | (r << 16) | ((r + 1) << 5) | r
                && ((i >> 16) & 31) + ((j >> 10) & 31) == 8
                && ((i >> 16) & 31) > 0
                && ((j >> 10) & 31) > 0 =>
        {
            Map::Rol((j >> 10) & 31)
        }
        _ => return None,
    };
    Some(map)
}

fn loop_body(
    a: &[u32],
    ptr: u32,
    ctr: u32,
    acc: u32,
    r: u32,
    constant: Option<(u32, u32)>,
) -> Option<Plan> {
    let (&load, ops) = a.split_first()?;
    let (&edge, ops) = ops.split_last()?;
    if !back(edge, ops.len() + 1) {
        return None;
    }
    let bytes = match load ^ ((ptr << 5) | r) {
        0xb8404400 => false,
        0x38401400 => true,
        _ => return None,
    };
    let dec = 0xf1000400 | (ctr << 5) | ctr;
    if let [ref t @ .., cmp, sel, last] = *ops {
        if last == dec
            && cmp == 0x6b00001f | (r << 5) | (acc << 16)
            && sel == 0x1a808000 | (r << 5) | (acc << 16) | acc
        {
            return Some(Plan {
                bytes,
                map: transform(t, r, bytes, false, constant)?,
                reduce: Fold::Max,
            });
        }
    }
    let (rotate, ops) = match ops {
        [i, t @ ..] if i & !0x7c00 == 0x13800000 | (acc << 16) | (acc << 5) | acc => {
            (Some((i >> 10) & 31), t)
        }
        t => (None, t),
    };
    if let (Some((c, k)), [x, d, y]) = (constant, ops) {
        if *x == 0x4a000000 | (c << 16) | (acc << 5) | acc
            && *d == dec
            && (*y == 0x4a000000 | (r << 16) | (acc << 5) | acc
                || *y == 0x4a000000 | (acc << 16) | (r << 5) | acc)
            && rotate.is_none()
            && (!bytes || k < 256)
        {
            return Some(Plan {
                bytes,
                map: Map::Xor(k),
                reduce: Fold::Xor,
            });
        }
    }
    let (t, &combine) = ops
        .strip_prefix(&[dec])?
        .split_last()
        .map(|(i, s)| (s, i))?;
    let pair = (r << 16) | (acc << 5) | acc;
    let flipped = (acc << 16) | (r << 5) | acc;
    let ext = combine == 0x0b200000 | pair;
    let reduce = if combine == 0x0b000000 | pair || combine == 0x0b000000 | flipped || ext && bytes
    {
        rotate.map_or(Fold::Sum, Fold::Rotate)
    } else if rotate.is_none() && (combine == 0x4a000000 | pair || combine == 0x4a000000 | flipped)
    {
        Fold::Xor
    } else if rotate.is_none() && constant.is_none() && combine & 0x3f83ff == pair {
        let kind = combine & 0xffc00000;
        let reduce = match kind & 0xff000000 {
            0x0b000000 => Fold::Sum,
            0x4a000000 => Fold::Xor,
            _ => return None,
        };
        let n = (combine >> 10) & 31;
        let map = match kind {
            0x4a400000 | 0x0b400000 if bytes && t == [0x5ac00000 | (r << 5) | r] && n == 24 => {
                Map::Reverse
            }
            0x4a400000 | 0x0b400000 if (!bytes || n < 8) && t.is_empty() => Map::Shr(n),
            0x4ac00000 if !bytes && t.is_empty() => Map::Rol((32 - n) % 32),
            _ => return None,
        };
        return Some(Plan { bytes, map, reduce });
    } else {
        return None;
    };
    Some(Plan {
        bytes,
        map: transform(t, r, bytes, ext, constant)?,
        reduce,
    })
}
fn simple(a: &[u32]) -> Option<Plan> {
    match a {
        [0x2a1f03e8, z, body @ .., 0x2a0803e0, RET]
            if *z == 0xb4000001 | (((body.len() + 1) as u32) << 5) =>
        {
            loop_body(body, 0, 1, 8, 9, None)
        }
        [z, 0xaa0003e8, 0x2a1f03e0, k, body @ .., RET, 0x2a1f03e0, RET]
            if *z == 0xb4000001 | (((body.len() + 5) as u32) << 5)
                && k & !0x1fffe0 == 0x52800009 =>
        {
            loop_body(body, 8, 1, 0, 10, Some((9, imm16(*k))))
        }
        _ => None,
    }
}
// Each bit represents four elements. Bits 0..7 identify arbitrary incoming
// accumulators and bits 8..15 identify disjoint groups of new data. Verifying
// both sets on the back edge gives an induction proof for any number of chunks.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
enum V {
    #[default]
    Unknown,
    Const(u32),
    Table(u16),
    Pending(u16),
    Data(u16, Map),
    Left(u16, u32),
    Acc(u16),
}
fn guard(ok: bool) -> Option<()> {
    ok.then_some(())
}
fn lane(i: u32) -> u32 {
    ((i >> 5) & 31) | ((i >> 11) & 224)
}
fn group(v: V, high: bool, count: u32) -> Option<u16> {
    let V::Data(bits, _) = v else { return None };
    guard(bits.count_ones() == count * 2)?;
    let lo = ((1u16 << count) - 1) << bits.trailing_zeros();
    Some(if high { bits ^ lo } else { lo })
}
impl Plan {
    fn merge(self, a: V, b: V) -> Option<V> {
        let mask = |v: V| match v {
            V::Acc(z) => Some(z),
            V::Data(z, k) if k == self.map && z.count_ones() == 1 => Some(z),
            _ => None,
        };
        let (x, y) = (mask(a)?, mask(b)?);
        guard(x & y == 0)?;
        Some(V::Acc(x | y))
    }
    fn opcode(self) -> Option<u32> {
        match self.reduce {
            Fold::Sum => Some(0x4ea08400),
            Fold::Xor => Some(0x6e201c00),
            Fold::Max => Some(0x6ea06400),
            _ => None,
        }
    }
    fn step(self, regs: &mut [V; 32], i: u32) -> Option<()> {
        use V::*;
        let (d, l, r) = (
            (i & 31) as usize,
            ((i >> 5) & 31) as usize,
            ((i >> 16) & 31) as usize,
        );
        guard(!(8..16).contains(&d))?;
        let (a, b, old) = (regs[l], regs[r], regs[d]);
        let op = i & !0x1f03ff;
        let size = if self.bytes { 8 } else { 32 };
        let raw = |v| {
            if let Data(z, Map::Id) = v {
                (z.count_ones() == if self.bytes { 4 } else { 1 }).then_some(z)
            } else {
                None
            }
        };
        let mut result = None;
        if !self.bytes && i & !0x703ff == 0x4f001400 {
            result = Some(Data(raw(old)?, Map::Or(lane(i))));
        } else if !self.bytes && i & !0x3ff == 0x6e200800 {
            result = Some(Data(raw(a)?, Map::Swap));
        } else if self.bytes && i & !0x3ff == 0x6e605800 {
            result = Some(Data(raw(a)?, Map::Reverse));
        } else if self.bytes && i & !0x400003ff == 0x2f08a400 {
            let Data(_, k) = a else { return None };
            result = Some(Data(group(a, i & 0x40000000 != 0, 2)?, k));
        } else if self.bytes && op == 0x4e000000 {
            let (Data(z, k), Table(bits)) = (a, b) else {
                return None;
            };
            guard(z.count_ones() == 4)?;
            result = Some(Data(bits.checked_shl(z.trailing_zeros())?, k));
        } else if self.bytes && op & !0x40000000 == 0x2e601000 && self.reduce == Fold::Sum {
            let Data(_, k) = b else { return None };
            result = self.merge(a, Data(group(b, i & 0x40000000 != 0, 1)?, k));
        } else if i & !0x3f03ff == 0x4f005400 {
            let imm = (i >> 16) & 63;
            guard(imm > size && imm < 2 * size)?;
            result = Some(Left(raw(a)?, imm - size));
        } else if matches!(i & !0x3f03ff, 0x6f000400 | 0x6f001400) {
            let imm = (i >> 16) & 63;
            guard(imm > size && imm < 2 * size)?;
            let z = raw(a)?;
            let shift = 2 * size - imm;
            result = if i & 0x1000 == 0 {
                Some(Data(z, Map::Shr(shift)))
            } else if old == Left(z, size - shift) {
                Some(Data(z, Map::Rol(size - shift)))
            } else if !self.bytes && self.reduce == Fold::Sum {
                self.merge(old, Data(z, Map::Shr(shift)))
            } else {
                None
            };
        } else if !self.bytes && op == 0x4ea09400 && self.reduce == Fold::Sum {
            let Const(k) = b else { return None };
            result = self.merge(old, Data(raw(a)?, Map::Times(k)));
        } else if !self.bytes && op == 0x4ea09c00 && a == b {
            result = Some(Data(raw(a)?, Map::Square));
        } else if let Const(k) = b {
            if let Pending(bits) = a {
                guard(
                    !self.bytes
                        && op == 0x6e201c00
                        && self.reduce == Fold::Xor
                        && self.map == Map::Xor(k),
                )?;
                regs[d] = Acc(bits);
                return Some(());
            }
            let z = raw(a)?;
            let map = match op {
                0x4e201c00 => Map::Mask(k),
                0x6e201c00 => Map::Xor(k),
                0x4ea01c00 => Map::Or(k),
                0x4e208400 if self.bytes => Map::Plus(k),
                0x4ea08400 if !self.bytes => Map::Plus(k),
                0x4ea09c00 if !self.bytes => Map::Times(k),
                _ => return None,
            };
            result = Some(Data(z, map));
        } else if op == self.opcode()? {
            // LLVM may group (acc ^ item) ^ mask. Require the exact
            // mask before this temporary can become a live accumulator.
            result = match (a, b) {
                (Acc(x), Data(y, Map::Id))
                    if !self.bytes
                        && self.reduce == Fold::Xor
                        && matches!(self.map, Map::Xor(_))
                        && x & y == 0 =>
                {
                    Some(Pending(x | y))
                }
                _ => self.merge(a, b),
            };
        }
        regs[d] = result?;
        Some(())
    }
    fn horizontal(self, a: &[u32], r: u32, small: bool) -> Option<()> {
        let mut code = a.to_vec();
        let cmp = code.iter().position(|i| *i == 0xeb09003f)?;
        code.remove(cmp);
        match self.reduce {
            Fold::Sum => guard(code == [0x4eb1b800 | (r << 5), 0x1e260008]),
            Fold::Max => guard(code == [0x6eb0a800 | (r << 5), 0x1e260008]),
            Fold::Xor => {
                let t = if self.bytes && !small { 11 } else { 10 };
                guard(
                    r == 0
                        && code
                            == [
                                0x6e004001,
                                0x2e211c00,
                                0x9e660008,
                                0xd360fd00 | t,
                                0x4a000108 | (t << 16),
                            ],
                )
            }
            _ => None,
        }
    }
    fn large(self, im: &Image, pc: u64, code: &[u32]) -> Option<()> {
        let data = if self.bytes { 8 } else { 2 };
        let mut v = [V::Unknown; 32];
        let mut pending = [None; 32];
        let mut scalar = None;
        let mut count = 0;
        let mut setup = Vec::new();
        let ld = code.iter().position(|i| i & !0x7c1f == 0xad7f8100)?;
        let (init, chunk) = code.split_at(ld);
        let mut fixed = 0u32;
        for (j, &i) in init.iter().enumerate() {
            let d = (i & 31) as usize;
            if matches!(
                i,
                0x927de429 | 0x91004008 | 0x927de42a | 0x927e082a | 0x927be429 | 0x927be42b
            ) {
                setup.push(i);
                fixed |= 1 << d;
                continue;
            }
            if self.bytes && (8..=11).contains(&d) && i & 0x9f000000 == 0x90000000 {
                guard(fixed & (1 << d) == 0)?;
                pending[d] = Some(select::adr(pc.checked_add(j as u64 * 4)?, i, d as u32)?);
                continue;
            }
            if !self.bytes && i & !0x1fffe0 == 0x52800008 && fixed & 256 == 0 {
                scalar = Some(imm16(i));
                continue;
            }
            guard(!(8..16).contains(&d) && v[d] == V::Unknown)?;
            v[d] = if i & !31 == 0x6f00e400 {
                guard(count < data)?;
                count += 1;
                V::Acc(1 << (count - 1))
            } else if self.bytes && i & 0xffc00000 == 0x3dc00000 {
                // TBL must place four different bytes into the low byte of
                // four u32 lanes and zero all remaining bytes.
                let n = ((i >> 5) & 31) as usize;
                guard(fixed & (1 << n) == 0)?;
                let addr = pending[n]?.checked_add(u64::from(imm12(i)) * 16)?;
                let mut seen = 0u16;
                for l in 0..4 {
                    let val = im.constant(addr.checked_add(l * 4)?, 4)?;
                    let idx = (val & 255) as u32;
                    guard(idx < 16 && (1..=3).all(|b| ((val >> (b * 8)) & 255) >= 16))?;
                    seen |= 1 << idx;
                }
                let index = seen.trailing_zeros();
                guard(index < 16 && index % 4 == 0 && seen == 15 << index)?;
                V::Table(1 << (index / 4))
            } else if !self.bytes && i & !31 == 0x4e040d00 && fixed & 256 == 0 {
                V::Const(scalar?)
            } else if i & !0x703ff == if self.bytes { 0x4f00e400 } else { 0x4f000400 } {
                V::Const(lane(i))
            } else {
                return None;
            };
        }
        let expected: &[u32] = if self.bytes {
            &[0x927e082a, 0x927be429, 0x91004008, 0x927be42b]
        } else {
            &[0x927de429, 0x91004008, 0x927de42a]
        };
        guard(setup == expected && count == data)?;
        let entry = v;
        let (&load, body) = chunk.split_first()?;
        let (a, b) = ((load & 31) as usize, ((load >> 10) & 31) as usize);
        guard(
            a != b
                && v[a] == V::Unknown
                && v[b] == V::Unknown
                && !(8..16).contains(&a)
                && !(8..16).contains(&b),
        )?;
        let unit = if self.bytes { 15 } else { 1 };
        v[a] = V::Data(unit << 8, Map::Id);
        v[b] = V::Data(unit << (8 + data / 2), Map::Id);
        let edge = body.iter().position(|i| i & 0xff00001f == 0x54000001)?;
        guard(back(body[edge], edge + 1))?;
        let mut bump = Vec::new();
        for &i in &body[..edge] {
            if matches!(i, 0x91008108 | 0xf100214a | 0xf100816b) {
                bump.push(i)
            } else {
                self.step(&mut v, i)?
            }
        }
        guard(bump == [if self.bytes { 0xf100816b } else { 0xf100214a }, 0x91008108])?;
        let mut live = 0;
        for (j, x) in entry.into_iter().enumerate() {
            match x {
                V::Acc(_) => {
                    let V::Acc(z) = v[j] else { return None };
                    guard(live & z == 0)?;
                    live |= z;
                }
                // An even number of identical splatted XOR masks cancel
                // in the horizontal reduction. Keep only the pre-mask pairs.
                V::Unknown => {
                    if !matches!(v[j], V::Pending(_)) {
                        v[j] = V::Unknown
                    }
                }
                _ => guard(v[j] == x)?,
            }
        }
        let all = ((1 << data) - 1) * 257;
        guard(live == all)?;
        let mut rem = &body[edge + 1..];
        let mut cmp = false;
        for _ in 1..data {
            if rem.first() == Some(&0xeb09003f) && !cmp {
                cmp = true;
                rem = &rem[1..]
            }
            let (&i, next) = rem.split_first()?;
            guard(i & !0x1f03ff == self.opcode()?)?;
            let d = (i & 31) as usize;
            guard(!(8..16).contains(&d))?;
            let pair = (v[((i >> 5) & 31) as usize], v[((i >> 16) & 31) as usize]);
            v[d] = match pair {
                (V::Pending(x), V::Pending(y)) if self.reduce == Fold::Xor && x & y == 0 => {
                    V::Acc(x | y)
                }
                (x, y) => self.merge(x, y)?,
            };
            rem = next;
        }
        guard(v[0] == V::Acc(all))?;
        if cmp {
            let mut end = vec![0xeb09003f];
            end.extend_from_slice(rem);
            self.horizontal(&end, 0, false)
        } else {
            self.horizontal(rem, 0, false)
        }
    }
}

fn vector(im: &Image, pc: u64, a: &[u32]) -> Option<Plan> {
    let [0xb40000c1, width, 0x540000e2, 0xaa1f03e9, 0x2a1f03e8, j, 0x2a1f03e8, 0x2a0803e0, RET, body @ .., 0x2a0803e0, RET] =
        a
    else {
        return None;
    };
    let bytes = match *width {
        0xf100103f => true,
        0xf100203f => false,
        _ => return None,
    };
    let (main, tail) = body.split_at_checked(j.checked_sub(0x14000004)? as usize)?;
    let tail = tail.strip_prefix(if bytes {
        &[0xcb09002a, 0x8b090009]
    } else {
        &[0x8b09080a, 0xcb090029]
    })?;
    let (c, r, rest) = match tail {
        [k, t @ ..] if k & !0x1fffe0 == 0x5280000b => (Some((11, imm16(*k))), 12, t),
        t => (None, 11, t),
    };
    let p = loop_body(
        rest,
        if bytes { 9 } else { 10 },
        if bytes { 10 } else { 9 },
        8,
        r,
        c,
    )?;
    guard(p.bytes == bytes)?;
    let eq = |offset: usize| 0x54000000 | (((body.len() - offset) as u32) << 5);
    if !bytes {
        let (&end, loop_code) = main.split_last()?;
        guard(end == eq(loop_code.len()))?;
        p.large(im, pc.checked_add(36)?, loop_code)?;
    } else {
        let [0xf100803f, 0x54000082, 0xaa1f03e9, 0x2a1f03e8, jump, rest @ ..] = main else {
            return None;
        };
        let start = jump.checked_sub(0x14000001)? as usize;
        let (big, little) = rest.split_at_checked(start)?;
        let [large @ .., finished, skip] = big else {
            return None;
        };
        guard(
            *finished == eq(large.len() + 5)
                && *skip == 0xb400000a | (((little.len() + 1) as u32) << 5),
        )?;
        p.large(im, pc.checked_add(56)?, large)?;
        let (&end, little) = little.split_last()?;
        guard(end == eq(main.len() - 1))?;
        p.small(little)?;
    }
    Some(p)
}

pub(super) fn arm(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    simple(a).or_else(|| vector(im, pc, a)).map(Plan::emit)
}

// The 4-byte cleanup loop starts with the large-loop accumulator or zero.
// Some compilers broadcast it for max, where repetitions do not change it.
impl Plan {
    fn small(self, code: &[u32]) -> Option<()> {
        let at = code.iter().position(|i| i & !31 == 0xbc404540)?;
        let (init, chunk) = code.split_at(at);
        let mut scalar = Vec::new();
        let mut seed = None;
        let mut zero = false;
        let mut mask = None;
        let mut half = None;
        for &i in init {
            match i {
                0xaa0903ea | 0x927ef029 | 0xcb090148 | 0x8b0a000a => scalar.push(i),
                0x6f00e400 if !zero && seed.is_none() => zero = true,
                0x4e041d00 if zero && seed.is_none() => seed = Some(0),
                0x4e040d00 | 0x4e040d01 if self.reduce == Fold::Max && seed.is_none() && !zero => {
                    seed = Some(i & 31)
                }
                0x6f00e621 | 0x6f00e622 if mask.is_none() => mask = Some(i & 31),
                _ if i & !0x703ff == 0x0f008400 && half.is_none() => half = Some((i & 31, lane(i))),
                _ => return None,
            }
        }
        guard(scalar == [0xaa0903ea, 0x927ef029, 0xcb090148, 0x8b0a000a])?;
        let seed = seed?;
        let edge = chunk.iter().position(|i| i & 0xff00001f == 0x54000001)?;
        guard(back(chunk[edge], edge))?;
        self.horizontal(&chunk[edge + 1..], seed, true)?;
        let [load, 0xb1001108, ops @ .., last] = &chunk[..edge] else {
            return None;
        };
        let r = load & 31;
        let rr = (r << 5) | r;
        let lr = (r << 16) | (seed << 5) | seed;
        let rl = (seed << 16) | (r << 5) | seed;
        guard(
            (half.is_none() || mask != half.map(|v| v.0))
                && r != seed
                && r <= 3
                && ![mask, half.map(|v| v.0)].contains(&Some(r))
                && ![mask, half.map(|v| v.0)].contains(&Some(seed)),
        )?;
        let widen = self.reduce == Fold::Sum && *last == 0x2e601000 | lr;
        if !widen {
            let op = self.opcode()?;
            guard(*last == op | lr || *last == op | rl)?;
        }
        let mut ops = ops;
        if let Some(m) = mask {
            ops = ops.strip_suffix(&[0x4e201c00 | (m << 16) | rr])?;
        }
        if let Map::Rol(n) = self.map {
            guard(!widen && mask == Some(1) && half.is_none() && r == 2 && seed == 0)?;
            return guard(
                ops == [
                    0x2f08a442,
                    0x0f105443 | (n << 16),
                    0x2f181443 | (n << 16),
                    0x2f10a462,
                ],
            );
        }
        if !widen {
            ops = ops.strip_suffix(&[0x2f10a400 | rr])?
        }
        let ext = 0x2f08a400 | rr;
        // Match every transform and its narrowing operation. The narrow
        // mask is mandatory for byte addition and rotations in u16 lanes.
        let ok = match (self.map, half, ops) {
            (Map::Id, None, [a]) => *a == ext,
            (Map::Shr(n), None, [a, b]) => *a == ext && *b == 0x2f000400 | ((32 - n) << 16) | rr,
            (Map::Mask(k), None, [a, b]) => {
                *a == ext && b & !0x703e0 == 0x2f009400 | r && 255 - lane(*b) == k
            }
            (Map::Or(k), None, [a, b]) => {
                *a == ext && b & !0x703e0 == 0x0f009400 | r && lane(*b) == k
            }
            (Map::Xor(k), Some((c, h)), [a, b]) => {
                k == h
                    && *b == 0x2e201c00 | (c << 16) | rr
                    && (*a == ext || mask.is_some() && *a == 0x0e003800 | (r << 16) | rr)
            }
            (Map::Plus(k), Some((c, h)), [a]) => {
                k == h && mask.is_some() && *a == 0x2e201000 | (r << 16) | (c << 5) | r
            }
            (Map::Reverse, None, [a, b, c, d]) => {
                *a == 0x0e003800 | (r << 16) | rr
                    && *b == 0x0e201800 | rr
                    && *c == 0x2e605800 | rr
                    && *d == 0x2f180400 | rr
            }
            _ => false,
        };
        guard(ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lift(a: &[u32]) -> Option<String> {
        let bytes: Vec<_> = a.iter().flat_map(|x| x.to_le_bytes()).collect();
        let bin = crate::machine::input(
            std::path::Path::new("x.raw"),
            Some("aarch64"),
            0,
            Some(&bytes),
        )
        .ok()?;
        arm(&Image::new(&bin, 0), 0, a)
    }
    #[test]
    fn both_halves_and_scalar_cleanup_must_agree() {
        let a = [
            0xb40000c1, 0xf100203f, 0x540000e2, 0xaa1f03e9, 0x2a1f03e8, 0x14000017, 0x2a1f03e8,
            0x2a0803e0, RET, 0x6f00e400, 0x4f0004a1, 0x927de429, 0x6f00e402, 0x91004008,
            0x927de42a, 0xad7f9103, 0xf100214a, 0x91008108, 0x4ea19c63, 0x4ea19c84, 0x6ea06460,
            0x6ea26482, 0x54ffff21, 0x6ea26400, 0xeb09003f, 0x6eb0a800, 0x1e260008, 0x54000120,
            0x8b09080a, 0xcb090029, 0xb840454b, 0x0b0b096b, 0x6b08017f, 0x1a888168, 0xf1000529,
            0x54ffff61, 0x2a0803e0, RET,
        ];
        let s = lift(&a).unwrap();
        assert!(s.contains("v.wrapping_mul(5)") && s.contains(".max().unwrap_or(0)"));
        for (index, delta) in [
            (1, 1024),
            (5, 1),
            (10, 32),
            (18, 1),
            (21, 32),
            (22, 32),
            (27, 32),
            (31, 1024),
            (35, 32),
        ] {
            let mut mutated = a;
            mutated[index] ^= delta;
            assert!(lift(&mutated).is_none(), "changed word {index}");
        }
        for i in 0..a.len() {
            assert!(lift(&a[..i]).is_none())
        }
    }
}
