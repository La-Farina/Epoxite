//! Prove a seeded map/reduce over eight u32s. Work with symbolic elements,
//! not input samples. Require identical scalar and lane updates, a matching
//! horizontal reduction, and a matching seed for every non-empty path.
use super::*;
#[path = "lift_byte_fold.rs"]
mod bytes;
#[path = "lift_intel_fold.rs"]
mod intel;
pub(super) use intel::x86_fold;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Op {
    Sum,
    Product,
    XorBits,
    OrBits,
    AndBits,
}
use Op::*;
impl Op {
    fn apply(self, a: u32, b: u32) -> u32 {
        match self {
            Sum => a.wrapping_add(b),
            Product => a.wrapping_mul(b),
            XorBits => a ^ b,
            OrBits => a | b,
            AndBits => a & b,
        }
    }
    fn vector(w: u32) -> Option<Self> {
        Some(match w & 0xffe0fc00 {
            0x4ea08400 => Sum,
            0x4ea09c00 => Product,
            0x6e201c00 => XorBits,
            0x4ea01c00 => OrBits,
            0x4e201c00 => AndBits,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Expr {
    Acc(usize),
    Item(usize),
    Literal(u32),
    Neg(Box<Expr>),
    Group(Op, Vec<Expr>),
}
use Expr::*;

fn join(op: Op, x: Expr, y: Expr) -> Expr {
    let mut list = Vec::new();
    for term in [x, y] {
        match term {
            Group(k, v) if k == op => list.extend(v),
            t => list.push(t),
        }
    }
    list.sort();
    Group(op, list)
}
fn neg(x: Expr) -> Expr {
    match x {
        Literal(k) => Literal(k.wrapping_neg()),
        Neg(t) => *t,
        Group(Sum, terms) => {
            let mut list: Vec<_> = terms.into_iter().map(neg).collect();
            list.sort();
            Group(Sum, list)
        }
        t => Neg(Box::new(t)),
    }
}
impl Expr {
    fn describe(&self) -> String {
        match self {
            Acc(_) => "acc".into(),
            Item(_) => "item".into(),
            Literal(k) => format!("{k}u32"),
            Neg(v) => format!("{}.wrapping_neg()", v.describe()),
            Group(op, list) => list[1..].iter().fold(list[0].describe(), |a, b| {
                let v = b.describe();
                match op {
                    Sum => format!("{a}.wrapping_add({v})"),
                    Product => format!("{a}.wrapping_mul({v})"),
                    XorBits => format!("({a} ^ {v})"),
                    OrBits => format!("({a} | {v})"),
                    AndBits => format!("({a} & {v})"),
                }
            }),
        }
    }
    // Require one prior accumulator as a direct operand of this associative
    // operation and one new item. Reassociation is exact for wrapping u32.
    fn updates(&self, op: Op, id: usize) -> bool {
        fn count(x: &Expr, id: usize) -> Option<(usize, usize)> {
            match x {
                Acc(i) if *i == id => Some((1, 0)),
                Item(i) if *i == id => Some((0, 1)),
                Literal(_) => Some((0, 0)),
                Neg(x) => count(x, id),
                Group(_, v) => v.iter().try_fold((0, 0), |(a, b), t| {
                    let (c, d) = count(t, id)?;
                    Some((a + c, b + d))
                }),
                _ => None,
            }
        }
        matches!(self,Group(k,v) if *k==op && v.contains(&Acc(id)))
            && count(self, id) == Some((1, 1))
    }
}
fn reg(w: u32, shift: u8) -> usize {
    ((w >> shift) & 31) as usize
}
fn imm(w: u32) -> u32 {
    ((w >> 5) & 31) | ((w >> 11) & 224)
}
// MOVI and MVNI with LSL or MSL for four 32-bit lanes.
fn word_immediate(w: u32) -> Option<u32> {
    let v = match w & !0x200703ff {
        0x4f000400 => imm(w),
        0x4f002400 => imm(w) << 8,
        0x4f004400 => imm(w) << 16,
        0x4f006400 => imm(w) << 24,
        0x4f00c400 => (imm(w) << 8) | 255,
        0x4f00d400 => (imm(w) << 16) | 65535,
        _ => return None,
    };
    Some(if w & (1 << 29) == 0 { v } else { !v })
}
fn branch(i: usize, t: usize, cond: u32) -> u32 {
    0x54000000 | ((((t as i32 - i as i32) as u32) & 0x7ffff) << 5) | cond
}

fn horizontal(a: &[u32]) -> Option<(Op, [usize; 2])> {
    let &[first, 0xeb09003f, ref end @ ..] = a else {
        return None;
    };
    if reg(first, 0) != 0 {
        return None;
    }
    let op = Op::vector(first)?;
    match (op, end) {
        (Sum, [0x4eb1b800, 0x1e260008])
        | (Product, [0x6e004001, 0x0ea19c00, 0x0e0c3c08, 0x1e26000a, 0x1b087d48])
        | (XorBits, [0x6e004001, 0x2e211c00, 0x9e660008, 0xd360fd0a, 0x4a0a0108])
        | (OrBits, [0x6e004001, 0x0ea11c00, 0x9e660008, 0xd360fd0a, 0x2a0a0108])
        | (AndBits, [0x6e004001, 0x0e211c00, 0x9e660008, 0xd360fd0a, 0x0a0a0108]) => (),
        _ => return None,
    }
    Some((op, [reg(first, 5), reg(first, 16)]))
}

fn mov_word(w: u32) -> Option<u32> {
    match w & 0xffe00000 {
        0x52800000 => Some(imm16(w)),
        0x12800000 => Some(!imm16(w)),
        _ => None,
    }
}
type Lanes = [Option<[u32; 4]>; 8];
// Track the short setup sequence through MOVZ, DUP, MOVI and immutable
// constant pool loads. X9 must hold the rounded length at loop entry.
fn setup(im: &Image, pc: u64, code: &[u32]) -> Option<Lanes> {
    let mut vectors = [None; 8];
    let mut constants = [None; 32];
    let mut pages = [None; 32];
    let mut rounded = false;
    for (j, &w) in code.iter().enumerate() {
        let d = reg(w, 0);
        let x = reg(w, 5);
        if w == 0x927de429 {
            rounded = true;
            pages[9] = None;
            constants[9] = None;
        } else if matches!(d, 8 | 9) && w & 0x9f000000 == 0x90000000 {
            if rounded && d == 9 {
                return None;
            }
            constants[d] = None;
            pages[d] = Some(select::adr(pc.checked_add(4 * j as u64)?, w, d as u32)?);
        } else if matches!(d, 8 | 9) && mov_word(w).is_some() {
            if rounded && d == 9 {
                return None;
            }
            pages[d] = None;
            constants[d] = mov_word(w);
        } else {
            *vectors.get_mut(d)? = Some(match w {
                _ if w & 0xfffffc00 == 0x4e040c00 => [constants[x]?; 4],
                _ if w & 0xffc00000 == 0x3dc00000 => {
                    let p = pages[x]?.checked_add(u64::from(imm12(w)) * 16)?;
                    let mut data = [0; 4];
                    for (i, v) in data.iter_mut().enumerate() {
                        *v = im.constant(p.checked_add(4 * i as u64)?, 4)? as u32;
                    }
                    data
                }
                _ if w & !31 == 0x6f00e400 => [0; 4],
                _ if w & !31 == 0x6f07e7e0 => [u32::MAX; 4],
                _ => [word_immediate(w)?; 4],
            })
        }
    }
    rounded.then_some(vectors)
}

// Simplify strength-reduced scalar multiplies before comparing terms
// with vector MUL. These short forms use w11 for the loaded element.
fn scaled_step(ops: &[u32], id: usize, byte: bool) -> Option<Expr> {
    let lsl = |w: u32, regs: u32| -> Option<u32> {
        let n = 32 - ((w >> 16) & 31);
        if n >= 32 || w != (0x53000000 | regs | ((32 - n) << 16) | ((31 - n) << 10)) {
            return None;
        }
        Some(1 << n)
    };
    let scale = |w: u32| 1u32 << ((w >> 10) & 31);
    let factor = |k| join(Product, Item(id), Literal(k));
    let (op, term) = match *ops {
        [0x1b0b7d08, w, 0x4b080168] => (Product, factor(lsl(w, 0x10b)? - 1)),
        [0x1b0b7d08, w] if w & !0x7c00 == 0x0b080108 => (Product, factor(scale(w) + 1)),
        [0x4b0b0108, w] if w & !0x7c00 == 0x0b0b0108 => (Sum, factor(scale(w) - 1)),
        [w, 0x0b080168] if w & !0x7c00 == 0x4b0b016b => (Sum, neg(factor(scale(w) - 1))),
        [w, 0x0b080168] if w & !0x7c00 == 0x0b0b016b => (Sum, factor(scale(w) + 1)),
        // Disjoint bits make OR equivalent to addition for a zero-extended byte.
        [w, 0x4b0b0108] if byte && w & !0x7c00 == 0x2a0b016b && scale(w) >= 256 => {
            (Sum, neg(factor(scale(w) + 1)))
        }
        [w, 0x4b0b018b, combine] => {
            let op = match combine {
                0x4a080168 => XorBits,
                0x0a080168 => AndBits,
                0x2a080168 => OrBits,
                _ => return None,
            };
            (op, factor(lsl(w, 0x16c)? - 1))
        }
        _ => return None,
    };
    Some(join(op, Acc(id), term))
}

// Rebuild the scalar update with an arbitrary live-in and input word.
fn scalar_step(a: &[u32], id: usize, byte: bool) -> Option<Expr> {
    let mut regs: [Option<Expr>; 32] = Default::default();
    regs[8] = Some(Acc(id));
    let (a, base) = match a {
        [w, tail @ ..] if reg(*w, 0) == 11 && mov_word(*w).is_some() => {
            regs[11] = Some(Literal(mov_word(*w)?));
            (tail, 12)
        }
        _ => (a, 11),
    };
    let load = if byte { 0x38401520 } else { 0xb8404540 };
    let dec = if byte { 0xf100054a } else { 0xf1000529 };
    if a.first() != Some(&(load | base)) || !(3..=6).contains(&a.len()) {
        return None;
    }
    if base == 11 && a[1] == dec {
        if let Some(e) = scaled_step(&a[2..], id, byte) {
            return Some(e);
        }
    }
    regs[base as usize] = Some(Item(id));
    let mut decrement = false;
    for &w in &a[1..] {
        if w == dec && !decrement {
            decrement = true;
            continue;
        }
        let d = reg(w, 0);
        if d != 8 && d != base as usize {
            return None;
        }
        let x = regs[reg(w, 5)].clone()?;
        let y = || regs[reg(w, 16)].clone();
        let k = Literal(imm12(w));
        let v = match w & 0xffe0fc00 {
            0x0b000000 => join(Sum, x, y()?),
            0x4b000000 => join(Sum, x, neg(y()?)),
            0x4a000000 => join(XorBits, x, y()?),
            0x0a000000 => join(AndBits, x, y()?),
            0x2a000000 => join(OrBits, x, y()?),
            0x1b007c00 => join(Product, x, y()?),
            0x1b002000 => join(Sum, regs[8].clone()?, join(Product, x, y()?)),
            _ if w & 0xffc00000 == 0x11000000 => join(Sum, x, k),
            _ if w & 0xffc00000 == 0x51000000 => join(Sum, x, neg(k)),
            _ if matches!(w & 0xffc00000, 0x12000000 | 0x32000000 | 0x52000000) => {
                let mask = crate::decompile_aarch64_ir::decode_mask(
                    0,
                    (w >> 16) & 63,
                    (w >> 10) & 63,
                    32,
                )?;
                join(
                    match w >> 29 {
                        0 => AndBits,
                        1 => OrBits,
                        _ => XorBits,
                    },
                    x,
                    Literal(mask as u32),
                )
            }
            _ => return None,
        };
        regs[d] = Some(v)
    }
    if !decrement {
        return None;
    }
    regs[8].take()
}

fn step(
    body: &[u32],
    initial: &Lanes,
    acc: [usize; 2],
    load: [usize; 2],
    result: [usize; 2],
    tail: &[u32],
    op: Op,
) -> Option<(u32, Expr)> {
    let mut regs: [Option<Expr>; 8] = Default::default();
    let mut fixed = [false; 8];
    let mut seed = None;
    for (i, v) in initial.iter().enumerate() {
        if let Some(lanes) = v {
            if acc.contains(&i) {
                continue;
            }
            if *lanes != [lanes[0]; 4] {
                return None;
            }
            regs[i] = Some(Literal(lanes[0]));
            fixed[i] = true;
        }
    }
    if acc[0] == acc[1] {
        return None;
    }
    for i in 0..2 {
        let idx = acc[i];
        let value = initial
            .get(idx)?
            .as_ref()?
            .iter()
            .copied()
            .reduce(|a, b| op.apply(a, b))?;
        seed = Some(seed.map_or(value, |x| op.apply(x, value)));
        if initial.get(load[i])?.is_some() {
            return None;
        }
        regs[idx] = Some(Acc(i));
        regs[load[i]] = Some(Item(i));
    }
    for &w in body {
        let dst = reg(w, 0);
        if *fixed.get(dst)? {
            return None;
        }
        let get = |i: usize| regs.get(i)?.clone();
        let v = if w & !0x703ff == 0x4f001400 {
            join(OrBits, get(dst)?, Literal(imm(w)))
        } else {
            let x = get(reg(w, 5))?;
            let y = get(reg(w, 16))?;
            match w & 0xffe0fc00 {
                0x6ea08400 => join(Sum, x, neg(y)),
                0x4ea09400 => join(Sum, get(dst)?, join(Product, x, y)),
                _ => join(Op::vector(w)?, x, y),
            }
        };
        regs[dst] = Some(v)
    }
    let one = scalar_step(tail, 0, false)?;
    if !one.updates(op, 0)
        || regs[acc[0]].as_ref() != Some(&one)
        || regs[acc[1]].as_ref() != Some(&scalar_step(tail, 1, false)?)
    {
        return None;
    }
    // LLVM may reduce the two temporaries before the final two XORs.
    // The omitted constants must cancel across the pair for every input.
    if acc != result {
        if op != XorBits {
            return None;
        }
        let pair = |[i, j]: [usize; 2]| -> Option<_> {
            let Group(_, mut list) = join(XorBits, regs.get(i)?.clone()?, regs.get(j)?.clone()?)
            else {
                return None;
            };
            let mut k = 0;
            list.retain(|v| {
                if let Literal(n) = v {
                    k ^= *n;
                    false
                } else {
                    true
                }
            });
            Some((list, k))
        };
        if pair(acc)? != pair(result)? {
            return None;
        }
    }
    Some((seed?, one))
}

pub(super) fn infer(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    // LLVM can move an invariant into the seed of an idempotent
    // reduction. The original empty result then has its own return path.
    if let &[0xb4000101, 0xaa0003e8, start, load, 0xf1000421, op, 0x54ffffa1, 0xd65f03c0, zero, 0xd65f03c0] =
        a
    {
        if (start | zero) & 31 != 0 {
            return None;
        }
        let (param, item) = match load {
            0xb8404509 => ("data: &[u32]", "item"),
            0x38401509 => ("data: &[u8]", "u32::from(item)"),
            _ => return None,
        };
        let seed = mov_word(start)?;
        let empty = mov_word(zero)?;
        let op = match op {
            0x2a000120 | 0x2a090000 => "|",
            0x0a000120 | 0x0a090000 => "&",
            0x4a000120 | 0x4a090000 => "^",
            _ => return None,
        };
        let guard = if seed == empty {
            String::new()
        } else {
            format!("if data.is_empty() {{ return {empty}; }}\n    ")
        };
        return Some(scalar(
            param,
            "u32",
            format!("{guard}data.iter().fold({seed}u32, |acc, &item| acc {op} {item})"),
        ));
    }
    let n = a.len();
    if n >= 60 {
        return bytes::infer(im, pc, a);
    }
    if !(30..=54).contains(&n)
        || a[..4] != [0xb40000c1, 0xf100203f, 0x540000e2, 0xaa1f03e9]
        || a[4] & !0x1fffe0 != 0x52800008
        || a[6] & !0x1fffe0 != 0x52800008
        || a[7..9] != [0x2a0803e0, 0xd65f03c0]
        || a[n - 2..] != a[7..9]
    {
        return None;
    }
    let head = a
        .iter()
        .position(|&w| matches!(w, 0xad7f9103 | 0xad7f8d02))?;
    if !(13..=19).contains(&head)
        || a[head - 2..head] != [0x91004008, 0x927de42a]
        || a[head + 1..head + 3] != [0xf100214a, 0x91008108]
    {
        return None;
    }
    let load = if a[head] == 0xad7f9103 {
        [3, 4]
    } else {
        [2, 3]
    };
    let init = setup(im, pc.checked_add(36)?, &a[9..head - 2])?;
    let end = (head + 4..n).find(|&j| a[j] == branch(j, head, 1))?;
    if end > head + 9 {
        return None;
    }
    let tail = (a[5] & 0x3ffffff) as usize + 5;
    if a[5] >> 26 != 5
        || tail <= end + 1
        || tail + 5 >= n
        || a[tail - 1] != branch(tail - 1, n - 2, 0)
        || a[tail..tail + 2] != [0x8b09080a, 0xcb090029]
    {
        return None;
    }
    let (op, result) = horizontal(&a[end + 1..tail - 1])?;
    let suffix = &a[tail + 2..n - 3];
    let repeat = tail + 2 + usize::from(mov_word(*suffix.first()?).is_some());
    if a[n - 3] != branch(n - 3, repeat, 1) {
        return None;
    }
    let acc = if op == XorBits && result.iter().any(|r| load.contains(r)) {
        let writes = &a[head + 3..end];
        let mut carried =
            (0..8).filter(|&r| init[r].is_some() && writes.iter().any(|w| reg(*w, 0) == r));
        let pair = [carried.next()?, carried.next()?];
        if carried.next().is_some() {
            return None;
        }
        pair
    } else {
        result
    };
    let check = |pair| step(&a[head + 3..end], &init, acc, pair, result, suffix, op);
    let (seed, expr) = check(load).or_else(|| check([load[1], load[0]]))?;
    if seed != imm16(a[4]) {
        return None;
    }
    let guard = if seed == imm16(a[6]) {
        String::new()
    } else {
        format!("if data.is_empty() {{ return {}; }}\n    ", imm16(a[6]))
    };
    Some(scalar(
        "data: &[u32]",
        "u32",
        format!(
            "{guard}data.iter().fold({seed}u32, |acc, &item| {})",
            expr.describe()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(a: &[u32], seed: u32) -> Option<String> {
        let mut b = crate::machine::input(
            std::path::Path::new("loop.raw"),
            Some("aarch64"),
            0,
            Some(&[0; 4]),
        )
        .unwrap();
        b.raw = false;
        let mut im = Image::new(&b, 0);
        let mut bytes = [0u8; 16];
        bytes[..4].copy_from_slice(&seed.to_le_bytes());
        im.ranges.push((0x2000, &bytes, 4));
        infer(&im, 0, a)
    }
    const CODE: [u32; 38] = [
        0xb40000c1, 0xf100203f, 0x540000e2, 0xaa1f03e9, 0x52801968, 0x14000018, 0x52801968,
        0x2a0803e0, 0xd65f03c0, 0x6f00e400, 0x4f0604a1, 0xd0000008, 0x3dc00102, 0x927de429,
        0x91004008, 0x927de42a, 0xad7f9103, 0xf100214a, 0x91008108, 0x4ea38442, 0x4ea48400,
        0x4ea18442, 0x4ea18400, 0x54ffff21, 0x4ea28400, 0xeb09003f, 0x4eb1b800, 0x1e260008,
        0x54000100, 0x8b09080a, 0xcb090029, 0xb840454b, 0xf1000529, 0x0b0b0108, 0x11031508,
        0x54ffff81, 0x2a0803e0, 0xd65f03c0,
    ];
    #[test]
    fn seeded_sum_requires_matching_lanes_tail_and_edges() {
        let src = run(&CODE, 203).unwrap();
        assert!(
            src.contains("fold(203u32") && src.contains("wrapping_add(197u32)"),
            "{src}"
        );
        assert!(run(&CODE, 202).is_none());
        for (i, word) in [
            (19, 0x4ea48442),
            (22, 0x6ea18400),
            (23, 0x54ffff41),
            (34, 0x11031908),
            (35, 0x54ffffa1),
        ] {
            let mut a = CODE;
            a[i] = word;
            assert!(run(&a, 203).is_none(), "changed instruction {i}");
        }
        for n in 0..CODE.len() {
            assert!(run(&CODE[..n], 203).is_none());
        }
    }
    #[test]
    fn wrong_reduction_operator_is_rejected() {
        let op = join(Sum, Acc(0), join(XorBits, Item(0), Literal(17)));
        assert!(op.updates(Sum, 0));
        assert!(!op.updates(XorBits, 0));
        assert!(!join(Sum, op, Item(0)).updates(Sum, 0));
    }

    // LLVM 22 loops with the read-only pool relocated to 0x2000.
    const BYTE_SUM: [u32; 92] = [
        0xb40000c1, 0xf100103f, 0x540000e2, 0xaa1f03e9, 0x52802de8, 0x1400004e, 0x52802de8,
        0x2a0803e0, 0xd65f03c0, 0xf100803f, 0x54000082, 0xaa1f03e9, 0x52802de8, 0x14000034,
        0x6f00e400, 0x52802d68, 0x6f00e403, 0x6f00e404, 0x6f00e405, 0xd0000009, 0x6f00e406,
        0x6f00e401, 0x3dc00130, 0x6f00e407, 0x4e040d02, 0x927e082a, 0x927be429, 0x91004008,
        0x927be42b, 0xad7fc911, 0xf100816b, 0x91008108, 0x6f08a633, 0x2f08a631, 0x6f08a654,
        0x2f08a652, 0x2e731000, 0x6e731084, 0x2e711210, 0x6e711063, 0x6e7410e7, 0x2e7210a5,
        0x6e7210c6, 0x2e741021, 0x4ea28484, 0x4ea28400, 0x4ea28610, 0x4ea28463, 0x4ea284e7,
        0x4ea284a5, 0x4ea28421, 0x4ea284c6, 0x54fffd21, 0x4ea384c2, 0x4ea484e3, 0xeb09003f,
        0x4eb084a4, 0x4ea08420, 0x4ea38441, 0x4ea08480, 0x4ea18400, 0x4eb1b800, 0x1e260008,
        0x54000360, 0xb400026a, 0x6f00e400, 0xaa0903ea, 0x927ef029, 0x4e041d00, 0x52802d68,
        0x4e040d01, 0xcb090148, 0x8b0a000a, 0xbc404542, 0xb1001108, 0x2f08a442, 0x2e621000,
        0x4ea18400, 0x54ffff61, 0x4eb1b800, 0xeb09003f, 0x1e260008, 0x54000100, 0xcb09002a,
        0x8b090009, 0x3840152b, 0xf100054a, 0x0b0b0108, 0x1105ad08, 0x54ffff81, 0x2a0803e0,
        0xd65f03c0,
    ];
    const WORD_XOR: [u32; 43] = [
        0xb40000c1, 0xf100203f, 0x540000e2, 0xaa1f03e9, 0x52805a68, 0x1400001c, 0x52805a68,
        0x2a0803e0, 0xd65f03c0, 0x6f00e400, 0x528059a8, 0xd0000009, 0x4e040d01, 0x3dc00122,
        0x927de429, 0x91004008, 0x927de42a, 0xad7f9103, 0xf100214a, 0x91008108, 0x6e231c43,
        0x6e241c04, 0x6e211c62, 0x6e211c80, 0x54ffff21, 0x6e231c80, 0xeb09003f, 0x6e004001,
        0x2e211c00, 0x9e660008, 0xd360fd0a, 0x4a0a0108, 0x54000120, 0x8b09080a, 0xcb090029,
        0x528059ab, 0xb840454c, 0x4a0b0108, 0xf1000529, 0x4a0c0108, 0x54ffff81, 0x2a0803e0,
        0xd65f03c0,
    ];

    #[test]
    fn widen_bytes_and_combine_all_three_paths() {
        let rust = run(&BYTE_SUM, 367).unwrap();
        assert!(rust.contains("data: &[u8]"));
        assert!(
            rust.contains("367u32") && rust.contains("363u32") && rust.contains("u32::from(byte)")
        );
        assert!(run(&BYTE_SUM, 366).is_none());
        for len in 0..BYTE_SUM.len() {
            assert!(run(&BYTE_SUM[..len], 367).is_none())
        }
    }

    #[test]
    fn reject_byte_fold_when_any_path_changes() {
        for (i, w) in [
            (26, 0x927de429), // wrong large step mask
            (36, 0x2e711000), // duplicate a vector of inputs
            (52, 0x54fffd41), // jump past the pair load
            (60, 0x4ea08400), // one side of the tree twice
            (74, 0xb1002108), // subtract the wrong cleanup length
            (76, 0x2e623000), // subtract only in the short loop
            (88, 0x1105a908), // change scalar transform
            (89, 0x54ffffa1), // skip tail load
        ] {
            let mut bad = BYTE_SUM;
            bad[i] = w;
            assert!(run(&bad, 367).is_none(), "changed instruction {i}");
        }
    }

    #[test]
    fn xor_constants_must_cancel_on_the_last_pair() {
        let rust = run(&WORD_XOR, 723).unwrap();
        assert!(rust.contains("717u32") && rust.contains("723u32"));
        let mut bad = WORD_XOR;
        bad[25] = 0x6e221c80; // one updated and one pre-XOR lane
        assert!(run(&bad, 723).is_none());
        bad = WORD_XOR;
        bad[35] ^= 32; // different XOR constant in the scalar loop
        assert!(run(&bad, 723).is_none());
    }
    #[test]
    fn shifted_patterns_preserve_width() {
        assert_eq!(word_immediate(0x4f00c420), Some(511));
        assert_eq!(word_immediate(0x6f00d420), Some(!131071u32));
        assert_eq!(word_immediate(0x4f002460), Some(768));
        assert_eq!(word_immediate(0x4f008420), None);
        assert_eq!(
            scaled_step(&[0x1b0b7d08, 0x531b690b, 0x4b080168], 0, false),
            Some(join(Product, Acc(0), join(Product, Item(0), Literal(31))))
        );
        assert!(scaled_step(&[0x1b0b7d08, 0x531b650b, 0x4b080168], 0, false).is_none());
        assert!(scaled_step(&[0x2a0b256b, 0x4b0b0108], 0, false).is_none());
        assert!(scaled_step(&[0x2a0b256b, 0x4b0b0108], 0, true).is_some());
    }
}
