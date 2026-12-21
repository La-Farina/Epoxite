//! SysV x86-64 slice loops. Recover the scalar update, then independently
//! check the unrolled or SSE2 path with a variable per input and carry.
use super::*;
type Regs = [Option<Expr>; 16];

fn unit(op: Op) -> u32 {
    match op {
        Product => 1,
        AndBits => u32::MAX,
        _ => 0,
    }
}

// All operations are modulo 2^32. Combine constants only within a single
// associative operation. Treat negative coefficients as unsigned bit patterns.
fn combine(op: Op, a: Expr, b: Expr) -> Expr {
    let Group(_, mut v) = join(op, a, b) else {
        unreachable!()
    };
    let mut c = unit(op);
    v.retain(|e| {
        if let Literal(n) = e {
            c = op.apply(c, *n);
            false
        } else {
            true
        }
    });
    if op == Sum {
        // LEA, shifts and SUB may implement a multiply by 2^k +/- 1.
        let mut sums = std::collections::BTreeMap::<Expr, u32>::new();
        for term in v.drain(..) {
            let (mut n, b) = if let Neg(v) = term {
                (u32::MAX, *v)
            } else {
                (1, term)
            };
            let base = if let Group(Product, mut xs) = b {
                xs.retain(|t| {
                    if let Literal(k) = t {
                        n = n.wrapping_mul(*k);
                        false
                    } else {
                        true
                    }
                });
                if xs.len() == 1 {
                    xs.pop().unwrap()
                } else {
                    Group(Product, xs)
                }
            } else {
                b
            };
            let t = sums.entry(base).or_default();
            *t = t.wrapping_add(n);
        }
        for (x, k) in sums {
            if k != 0 {
                v.push(times(x, k))
            }
        }
    }
    if v.is_empty() || c != unit(op) {
        v.push(Literal(c))
    }
    if v.len() == 1 {
        v.pop().unwrap()
    } else {
        v.sort();
        Group(op, v)
    }
}
fn times(a: Expr, k: u32) -> Expr {
    if k == u32::MAX {
        neg(a)
    } else {
        combine(Product, a, Literal(k))
    }
}
fn cost(e: &Expr) -> usize {
    match e {
        Group(_, v) => 1 + v.iter().map(cost).sum::<usize>(),
        Neg(t) => 1 + cost(t),
        _ => 1,
    }
}
fn shift(c: &mut Code, short: bool) -> Option<u32> {
    if short {
        Some(c.u8()? as i8 as u32)
    } else {
        c.u32()
    }
}
fn alu(k: u8, a: Expr, b: Expr) -> Option<Expr> {
    Some(match k {
        0 => combine(Sum, a, b),
        1 => combine(OrBits, a, b),
        4 => combine(AndBits, a, b),
        5 => combine(Sum, a, neg(b)),
        6 => combine(XorBits, a, b),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Input {
    ptr: usize,
    index: usize,
    byte: bool,
    count: usize,
}
impl Input {
    fn scratch(self, d: usize) -> bool {
        matches!(d, 0 | 1 | 2 | 6..=11)
            && d != self.ptr
            && d != self.index
            && !(self.count > 1 && matches!(d, 1 | 6))
            && d != if self.index == 1 { 6 } else { 1 }
    }
    fn load(self, c: &mut Code, mode: u8, low: u8, byte: bool, seen: &mut u16) -> Option<Expr> {
        if self.byte != byte || low != 4 || mode > 1 {
            return None;
        }
        let stride = if byte { 1 } else { 4 };
        let sib = (if byte { 0 } else { 128 }) | (self.index << 3) | self.ptr;
        if c.u8()? as usize != sib {
            return None;
        }
        let offset = if mode == 0 { 0 } else { c.u8()? as usize };
        let i = offset / stride;
        if i >= self.count || offset % stride != 0 || *seen & (1 << i) != 0 {
            return None;
        }
        *seen |= 1 << i;
        Some(Item(i))
    }
}

// Decode just the integer expressions between the loop header and the
// fixed induction update. Reject stack accesses and changes to pointers.
fn integer(c: &mut Code, r: &mut Regs, input: Input) -> Option<u16> {
    let mut seen = 0;
    for _ in 0..72 {
        if *c.bytes.get(c.at)? == 0x48 {
            return (seen == (1 << input.count) - 1).then_some(seen);
        }
        let mut op = c.u8()?;
        let rex = if (0x40..=0x47).contains(&op) {
            let x = op;
            op = c.u8()?;
            x
        } else {
            0
        };
        let ext = |v: u8, bit: u8| usize::from(v & 7) + if rex & bit != 0 { 8 } else { 0 };
        let get = |j: usize| r[j].clone();
        let (dst, v) = if (0xb8..=0xbf).contains(&op) {
            (ext(op, 1), Literal(c.u32()?))
        } else if matches!(op, 5 | 13 | 37 | 45 | 53) {
            (0, alu(op >> 3, get(0)?, Literal(c.u32()?))?)
        } else {
            let opc = if op == 15 {
                0x100 + u16::from(c.u8()?)
            } else {
                u16::from(op)
            };
            let m = c.u8()?;
            let (mode, d, s) = (m >> 6, ext(m >> 3, 4), ext(m, 1));
            if opc == 0x8d {
                if mode != 0 || m & 7 != 4 {
                    return None;
                }
                let sib = c.u8()?;
                if sib & 7 == 5 || ext(sib >> 3, 2) == 4 {
                    return None;
                }
                let (x, y) = (get(ext(sib, 1))?, get(ext(sib >> 3, 2))?);
                let k = 1u32 << (sib >> 6);
                (
                    d,
                    if x == y {
                        times(x, k + 1)
                    } else {
                        combine(Sum, x, times(y, k))
                    },
                )
            } else if matches!(op, 0x81 | 0x83 | 0xc1 | 0xd1) {
                if mode != 3 {
                    return None;
                }
                let sub = (m >> 3) & 7;
                if matches!(op, 0xc1 | 0xd1) {
                    if sub != 4 {
                        return None;
                    }
                    let n = if op == 0xd1 { 1 } else { c.u8()? & 31 };
                    (s, times(get(s)?, 1u32 << n))
                } else {
                    (s, alu(sub, get(s)?, Literal(shift(c, op == 0x83)?))?)
                }
            } else if matches!(opc, 0x89 | 1 | 9 | 0x21 | 0x29 | 0x31) {
                if mode != 3 {
                    return None;
                }
                (
                    s,
                    if op == 0x89 {
                        get(d)?
                    } else {
                        alu(op >> 3, get(s)?, get(d)?)?
                    },
                )
            } else {
                let b = if mode == 3 {
                    if opc == 0x1b6 {
                        return None;
                    }
                    get(s)?
                } else {
                    if rex & 3 != 0 {
                        return None;
                    }
                    input.load(c, mode, m & 7, opc == 0x1b6, &mut seen)?
                };
                (
                    d,
                    match opc {
                        0x8b | 0x1b6 => b,
                        0x69 | 0x6b => times(b, shift(c, op == 0x6b)?),
                        0x1af => combine(Product, get(d)?, b),
                        3 | 11 | 35 | 43 | 51 => alu(op >> 3, get(d)?, b)?,
                        _ => return None,
                    },
                )
            }
        };
        if !input.scratch(dst) || cost(&v) > 128 {
            return None;
        }
        let mut v = v;
        if input.byte {
            if let Group(AndBits, ts) = &mut v {
                if ts.iter().any(|e| matches!(e, Item(_))) {
                    for e in ts.iter_mut() {
                        if let Literal(k) = e {
                            *k &= 255
                        }
                    }
                }
            }
        }
        r[dst] = Some(v)
    }
    None
}

fn start(c: &mut Code, r: &mut Regs, input: Input) -> Option<()> {
    for _ in 0..3 {
        let mut p = *c;
        let hi = if p.matches(&[0x41]) { 8 } else { 0 };
        let v = p.u8()?;
        let (d, e) = if (0xb8..=0xbf).contains(&v) {
            (hi + usize::from(v - 0xb8), Literal(p.u32()?))
        } else if v == 0x89 && hi == 0 && p.bytes.get(p.at)? & 0xf8 == 0xc0 {
            (usize::from(p.u8()? & 7), r[0].clone()?)
        } else {
            break;
        };
        if !input.scratch(d) || r[d].is_some() {
            return None;
        }
        r[d] = Some(e);
        *c = p;
    }
    c.pad();
    Some(())
}

fn tail(
    mut c: Code,
    input: Input,
    exit: Option<usize>,
    cmp: Option<usize>,
    initial: usize,
    extra: bool,
) -> Option<(Expr, Option<u32>)> {
    let mut r: Regs = Default::default();
    r[initial] = Some(Acc(0));
    start(&mut c, &mut r, input)?;
    let entry = r.clone();
    let head = c.at;
    integer(&mut c, &mut r, input)?;
    c.expect(&[0x48, 0xff, 0xc0 + input.index as u8])?;
    if c.matches(&[0x89]) {
        let m = c.u8()?;
        let d = usize::from(m & 7);
        if m & 0xf8 != 0xc0 || !input.scratch(d) {
            return None;
        }
        r[d] = r[0].clone();
    }
    if let Some(target) = cmp {
        c.check(target)?
    }
    c.expect(&[
        0x48,
        0x39,
        match input.index {
            1 => 0xce,
            2 => 0xd1,
            6 => 0xf1,
            _ => return None,
        },
    ])?;
    if c.jump(0x75)? != head {
        return None;
    }
    if !extra {
        if let Some(target) = exit {
            c.check(target)?
        }
    }
    c.expect(&[0xc3])?;
    let empty = if extra {
        c.check(exit?)?;
        let v = c.imm32(0)?;
        c.expect(&[0xc3])?;
        Some(v)
    } else {
        None
    };
    c.finish()?;
    // Check inputs reused by the next iteration. EAX is either an
    // accumulator or freshly overwritten before any reads on this path.
    let val = r[0].clone()?;
    for (j, e) in entry.iter().enumerate() {
        match e {
            Some(Acc(_)) if r[j].as_ref() != Some(&val) => return None,
            Some(Literal(_)) if e != &r[j] => return None,
            _ => (),
        }
    }
    Some((val, empty))
}

fn reduction(e: &Expr) -> Option<Op> {
    match e {
        Group(k, _) if e.updates(*k, 0) => Some(*k),
        _ => None,
    }
}

fn code(seed: u32, empty: u32, byte: bool, e: Expr) -> Option<String> {
    reduction(&e)?;
    let title = if byte { "data: &[u8]" } else { "data: &[u32]" };
    let guard = if seed == empty {
        String::new()
    } else {
        format!("if data.is_empty() {{ return {empty}; }}\n    ")
    };
    let mut value = match &e {
        Group(Sum, parts) => match parts.as_slice() {
            [Acc(0), Neg(term)] => format!("acc.wrapping_sub({})", term.describe()),
            _ => e.describe(),
        },
        _ => e.describe(),
    };
    let name = if byte {
        value = value.replace("item", "u32::from(byte)");
        "byte"
    } else {
        "item"
    };
    Some(scalar(
        title,
        "u32",
        format!("{guard}data.iter().fold({seed}u32, |acc, &{name}| {value})"),
    ))
}

fn mapped(e: &Expr, id: usize, acc: &Expr) -> Expr {
    match e {
        Item(_) => Item(id),
        Acc(_) => acc.clone(),
        Literal(k) => Literal(*k),
        Neg(x) => neg(mapped(x, id, acc)),
        Group(op, v) => v
            .iter()
            .map(|t| mapped(t, id, acc))
            .reduce(|a, b| combine(*op, a, b))
            .unwrap(),
    }
}
fn scalar_only(mut c: Code, byte: bool) -> Option<String> {
    let extra = c.bytes.first() == Some(&0x48);
    let initial = if extra && c.bytes.get(5) == Some(&0xba) {
        2
    } else {
        0
    };
    let head = |c: &mut Code| -> Option<usize> {
        c.expect(&[0x48, 0x85, 0xf6])?;
        c.jump(0x74)
    };
    let (end, seed) = if extra {
        (head(&mut c)?, c.imm32(initial)?)
    } else {
        let v = c.imm32(0)?;
        (head(&mut c)?, v)
    };
    c.expect(&[0x31, 0xc9])?;
    let (e, empty) = tail(
        c,
        Input {
            ptr: 7,
            index: 1,
            byte,
            count: 1,
        },
        Some(end),
        None,
        initial as usize,
        extra,
    )?;
    code(seed, empty.unwrap_or(seed), byte, e)
}

// A compiler may move a mask after merging the input words. For
// Bitwise-only expressions every bit is independent. For byte OR/AND
// reductions check all values of each distinct item and the forced bits.
fn eval(e: &Expr, acc: u32, get: &impl Fn(usize) -> u32) -> u32 {
    match e {
        Literal(k) => *k,
        Acc(_) => acc,
        Item(i) => get(*i),
        Neg(x) => eval(x, acc, get).wrapping_neg(),
        Group(k, ts) => ts
            .iter()
            .fold(unit(*k), |a, x| k.apply(a, eval(x, acc, get))),
    }
}
fn same_bits(a: &Expr, b: &Expr, input: Input) -> bool {
    fn bitwise(e: &Expr) -> bool {
        match e {
            Group(AndBits | OrBits | XorBits, v) => v.iter().all(bitwise),
            Literal(_) | Acc(_) | Item(_) => true,
            _ => false,
        }
    }
    if bitwise(a) && bitwise(b) {
        let hi = if input.byte { 255 } else { u32::MAX };
        return (0..1u32 << (input.count + 1)).all(|m| {
            let f = |i: usize| if m & (2 << i) == 0 { 0 } else { hi };
            let acc = if m & 1 == 0 { 0 } else { u32::MAX };
            eval(a, acc, &f) == eval(b, acc, &f)
        });
    }
    if !input.byte {
        return false;
    }
    let (Group(k, x), Group(j, y)) = (a, b) else {
        return false;
    };
    if j != k || !matches!(k, OrBits | AndBits) {
        return false;
    }
    fn independent(e: &Expr, i: usize) -> bool {
        match e {
            Acc(_) => false,
            Item(n) => i == *n,
            Literal(_) => true,
            Neg(t) => independent(t, i),
            Group(_, ts) => ts.iter().all(|t| independent(t, i)),
        }
    }
    let parts = |terms: &[Expr]| -> Option<_> {
        let mut forced = unit(*k);
        let mut lanes = vec![[unit(*k); 256]; input.count];
        if !terms.contains(&Acc(0)) {
            return None;
        }
        for e in terms {
            if let Acc(_) = e {
                continue;
            }
            let i = (0..input.count).find(|&i| independent(e, i))?;
            for (m, x) in lanes[i].iter_mut().enumerate() {
                *x = k.apply(*x, eval(e, 0, &|_| m as u32))
            }
        }
        for row in &lanes {
            let bits = row
                .iter()
                .copied()
                .reduce(|u, v| if *k == OrBits { u & v } else { u | v })?;
            forced = k.apply(forced, bits);
        }
        for x in lanes.iter_mut().flatten() {
            *x = k.apply(*x, forced);
        }
        Some(lanes)
    };
    matches!((parts(x),parts(y)),(Some(p),Some(q)) if p==q)
}

fn unrolled(mut c: Code, end: usize) -> Option<String> {
    c.expect(&[0x89, 0xf1, 0x83, 0xe1])?;
    let stride = c.u8()?.checked_add(1)?;
    if !matches!(stride, 4 | 8) {
        return None;
    }
    c.expect(&[0x48, 0x83, 0xfe, stride])?;
    let bulk = c.jump(0x73)?;
    let seed = c.imm32(0)?;
    c.expect(&[0x31, 0xd2])?;
    let rest = c.jump(0xeb)?;
    c.check(end)?;
    let empty = c.imm32(0)?;
    c.expect(&[0xc3])?;
    c.check(bulk)?;
    c.expect(&[0x48, 0xb8])?;
    let mask = u64::from_le_bytes(c.take(8)?.try_into().ok()?);
    let byte = mask == ((i64::MAX as u64) & !(u64::from(stride) - 1));
    if !byte && mask != ((i64::MAX as u64 >> 2) & !(u64::from(stride) - 1)) {
        return None;
    }
    c.expect(&[0x48, 0x21, 0xc6])?;
    if c.imm32(0)? != seed {
        return None;
    }
    c.expect(&[0x31, 0xd2])?;
    let mut r: Regs = Default::default();
    r[0] = Some(Acc(0));
    let input = Input {
        ptr: 7,
        index: 2,
        byte,
        count: stride as usize,
    };
    start(&mut c, &mut r, input)?;
    let entry = r.clone();
    let head = c.at;
    integer(&mut c, &mut r, input)?;
    for (j, e) in entry.iter().enumerate().skip(1) {
        if matches!(e, Some(Acc(_))) || e.is_some() && e != &r[j] {
            return None;
        }
    }
    c.expect(&[0x48, 0x83, 0xc2, stride, 0x48, 0x39, 0xd6])?;
    if c.jump(0x75)? != head {
        return None;
    }
    c.expect(&[0x48, 0x85, 0xc9])?;
    let end = c.jump(0x74)?;
    c.check(rest)?;
    let (ptr, index) = if byte {
        c.expect(&[0x48, 1, 0xd7, 0x31, 0xd2])?;
        (7, 2)
    } else {
        c.expect(&[0x48, 0x8d, 0x14, 0x97, 0x31, 0xf6])?;
        (2, 6)
    };
    let (step, _) = tail(
        c,
        Input {
            ptr,
            index,
            byte,
            count: 1,
        },
        Some(end),
        None,
        0,
        false,
    )?;
    reduction(&step)?;
    let expected = (0..input.count).fold(Acc(0), |a, i| mapped(&step, i, &a));
    if r[0].as_ref() != Some(&expected) && !same_bits(r[0].as_ref()?, &expected, input) {
        return None;
    }
    code(seed, empty, byte, step)
}

// A high lane of PMULUDQ is deliberately left unknown. All use sites
// must shuffle it away before it could contribute to the answer.
type Dwords = [Option<Expr>; 4];
#[derive(Clone)]
enum Vector {
    Bytes(Dwords),
    Halves(Dwords),
    Words(Dwords),
}
use Vector::*;
type Bank = [Option<Vector>; 8];
fn words(f: impl Fn(usize) -> Expr) -> Vector {
    Words(std::array::from_fn(|i| Some(f(i))))
}
fn lanes(b: &Bank, j: usize) -> Option<&Dwords> {
    if let Words(v) = b[j].as_ref()? {
        Some(v)
    } else {
        None
    }
}

fn init(c: &mut Code, im: &Image, base: u64, byte: bool) -> Option<Bank> {
    let mut b: Bank = Default::default();
    let mut zero = false;
    for _ in 0..18 {
        if !zero && c.matches(&[0x31, if byte { 0xc0 } else { 0xd2 }]) {
            zero = true;
            continue;
        }
        let mut p = *c;
        if !p.matches(&[0x66, 15]) {
            break;
        }
        let op = p.u8()?;
        let m = p.u8()?;
        let d = usize::from((m >> 3) & 7);
        let x = match op {
            0xef | 0x76 if m == 0xc0 + d as u8 * 9 => {
                words(|_| Literal(if op == 0xef { 0 } else { u32::MAX }))
            }
            0x6e | 0x6f if m & 0xc7 == 5 => {
                let a = sse::rip(&mut p, base)?;
                let n = if op == 0x6e { 1 } else { 4 };
                if n == 4 && a % 16 != 0 {
                    return None;
                }
                let mut v = [0; 4];
                for (i, t) in v.iter_mut().enumerate().take(n) {
                    *t = im.constant(a.checked_add(4 * i as u64)?, 4)? as u32
                }
                words(|i| Literal(v[i]))
            }
            _ => break,
        };
        b[d] = Some(x);
        *c = p;
    }
    c.pad();
    zero.then_some(b)
}

struct Simd {
    d: usize,
    s: usize,
    op: u8,
    k: u8,
}
impl Simd {
    fn read(c: &mut Code, byte: bool, load: bool) -> Option<Self> {
        let prefix = c.u8()?;
        if !matches!(prefix, 0x66 | 0xf3) {
            return None;
        }
        c.expect(&[15])?;
        let op = c.u8()?;
        let m = c.u8()?;
        let d = usize::from(m >> 3 & 7);
        let s = usize::from(m & 7);
        if m >> 6 == 3 && prefix == 0x66 {
            if op == 0 {
                return None;
            }
            if op == 0x72 {
                if d != 6 {
                    return None;
                }
                return Some(Self {
                    d: s,
                    s,
                    op,
                    k: c.u8()?,
                });
            }
            let k = if op == 0x70 { c.u8()? } else { 0 };
            return Some(Self { d, s, op, k });
        }
        let (want, opcode, sib, stride) = if byte {
            (0x66, 0x6e, 7, 4)
        } else {
            (0xf3, 0x6f, 0x17, 16)
        };
        if !load || want != prefix || opcode != op || s != 4 || m >> 6 > 1 || c.u8()? != sib {
            return None;
        }
        let k = if m >> 6 == 1 {
            c.expect(&[stride])?;
            4
        } else {
            0
        };
        Some(Self { d, s, op: 0, k })
    }
    fn exec(&self, b: &mut Bank, byte: bool) -> Option<()> {
        let Self { d, s, op, k } = *self;
        let a = || lanes(b, d);
        let z = || lanes(b, s);
        let next = match op {
            0 if byte => Bytes(std::array::from_fn(|i| Some(Item(usize::from(k) + i)))),
            0 => words(|i| Item(usize::from(k) + i)),
            0x6f => b[s].clone()?,
            0x60 | 0x61 => {
                if !z()?.iter().all(|e| *e == Some(Literal(0))) {
                    return None;
                }
                match (op, b[d].as_ref()?) {
                    (0x60, Bytes(i)) => Halves(i.clone()),
                    (0x61, Halves(i)) => Words(i.clone()),
                    _ => return None,
                }
            }
            0x72 => {
                if k >= 32 {
                    return None;
                }
                let src = a()?;
                Words(std::array::from_fn(|i| {
                    src[i].clone().map(|x| times(x, 1 << k))
                }))
            }
            0xeb | 0xdb | 0xef if matches!(b[d], Some(Bytes(_))) => {
                let Bytes(v) = b[d].as_ref()? else {
                    return None;
                };
                let Literal(mask) = z()?[0].as_ref()? else {
                    return None;
                };
                // Only the four low bytes survive the two unpacks.
                let bin = match op {
                    0xeb => OrBits,
                    0xdb => AndBits,
                    _ => XorBits,
                };
                let mut out = v.clone();
                for (o, k) in out.iter_mut().zip(mask.to_le_bytes()) {
                    *o = Some(combine(bin, o.take()?, Literal(k.into())));
                }
                Bytes(out)
            }
            0x70 => {
                let src = z()?;
                Words(std::array::from_fn(|i| {
                    src[usize::from((k >> (i * 2)) & 3)].clone()
                }))
            }
            0x62 => Words([
                a()?[0].clone(),
                z()?[0].clone(),
                a()?[1].clone(),
                z()?[1].clone(),
            ]),
            0xfe | 0xfa | 0xeb | 0xdb | 0xef | 0xf4 | 0xf5 => {
                let (left, right) = (a()?, z()?);
                let mut v: Dwords = Default::default();
                for j in 0..4 {
                    if op == 0xf4 && j % 2 == 1 {
                        continue;
                    }
                    let (x, y) = (left[j].clone()?, right[j].clone()?);
                    v[j] = Some(match op {
                        0xfe => combine(Sum, x, y),
                        0xfa => combine(Sum, x, neg(y)),
                        0xeb => combine(OrBits, x, y),
                        0xdb => combine(AndBits, x, y),
                        0xef => combine(XorBits, x, y),
                        0xf4 => combine(Product, x, y),
                        // A widened byte has a zero upper halfword, so
                        // signed PMADDWD only contributes its low product.
                        0xf5 if byte => match (x, y) {
                            (Item(i), Literal(m)) | (Literal(m), Item(i)) => {
                                times(Item(i), m as i16 as u32)
                            }
                            _ => return None,
                        },
                        _ => return None,
                    });
                }
                Words(v)
            }
            _ => return None,
        };
        let (Words(v) | Bytes(v) | Halves(v)) = &next;
        if v.iter().flatten().map(cost).sum::<usize>() > 512 {
            return None;
        }
        b[d] = Some(next);
        Some(())
    }
}

fn vector_loop(mut c: Code, im: &Image, base: u64, empty_path: usize) -> Option<String> {
    c.expect(&[0x48, 0x83, 0xfe, 8])?;
    let bulk = c.jump(0x73)?;
    let seed = c.imm32(0)?;
    c.expect(&[0x31, 0xc9])?;
    let rest = c.jump(0xeb)?;
    c.check(empty_path)?;
    let empty = c.imm32(0)?;
    c.expect(&[0xc3])?;
    c.check(bulk)?;
    c.expect(&[0x48, 0xb9])?;
    let byte = match u64::from_le_bytes(c.take(8)?.try_into().ok()?) {
        0x7ffffffffffffff8 => true,
        0x1ffffffffffffff8 => false,
        _ => return None,
    };
    c.expect(&[0x48, 0x21, 0xf1])?;
    if !byte {
        c.expect(&[0x48, 0x8d, 4, 0xb5, 0, 0, 0, 0, 0x48, 0x83, 0xe0, 0xe0])?
    }
    let mut bank = init(&mut c, im, base, byte)?;
    let head = c.at;
    let mut body = Vec::new();
    let mut loaded = 0;
    while *c.bytes.get(c.at)? != 0x48 {
        if body.len() >= 64 {
            return None;
        }
        let ins = Simd::read(&mut c, byte, true)?;
        if ins.op == 0 {
            let bit = 1 << ins.k;
            if loaded & bit != 0 {
                return None;
            }
            loaded |= bit;
        }
        body.push(ins)
    }
    if loaded != 17 {
        return None;
    }
    c.expect(if byte {
        &[0x48, 0x83, 0xc0, 8, 0x48, 0x39, 0xc1]
    } else {
        &[0x48, 0x83, 0xc2, 32, 0x48, 0x39, 0xd0]
    })?;
    if c.jump(0x75)? != head {
        return None;
    }
    // Initialized registers written by the body are loop-carried. Others
    // are immutable tables or fresh temporaries on each iteration.
    let mut live = Vec::new();
    let mut seeds = Vec::new();
    for i in 0..8 {
        if bank[i].is_none() || !body.iter().any(|w| w.d == i) {
            continue;
        }
        for e in lanes(&bank, i)? {
            let Some(Literal(k)) = e else { return None };
            seeds.push(*k)
        }
        bank[i] = Some(words(|j| Acc(live.len() * 4 + j)));
        live.push(i);
    }
    if live.len() != 2 {
        return None;
    }
    for op in body {
        op.exec(&mut bank, byte)?
    }
    let mut carries = Vec::new();
    for i in live {
        for e in lanes(&bank, i)? {
            carries.push(e.clone()?)
        }
    }
    for _ in 0..24 {
        if c.matches(&[0x66, 15, 0x7e]) {
            let m = c.u8()?;
            if m & 0xc7 != 0xc0 {
                return None;
            }
            let result = lanes(&bank, usize::from(m >> 3 & 7))?[0].clone()?;
            let (exit, cmp) = if c.matches(&[0x48, 0x39, 0xce]) {
                (Some(c.jump(0x74)?), None)
            } else {
                (None, Some(c.jump(0xeb)?))
            };
            if c.at != rest {
                c.pad()
            }
            c.check(rest)?;
            let (step, _) = tail(
                c,
                Input {
                    ptr: 7,
                    index: 1,
                    byte,
                    count: 1,
                },
                exit,
                cmp,
                0,
                false,
            )?;
            let k = reduction(&step)?;
            if seeds.into_iter().reduce(|a, b| k.apply(a, b))? != seed {
                return None;
            }
            let observed = carries.into_iter().reduce(|a, b| combine(k, a, b))?;
            let expected = (0..8)
                .map(|i| mapped(&step, i, &Acc(i)))
                .reduce(|a, b| combine(k, a, b))?;
            if observed != expected || result != expected {
                return None;
            }
            return code(seed, empty, byte, step);
        }
        Simd::read(&mut c, byte, false)?.exec(&mut bank, byte)?
    }
    None
}

pub(in super::super) fn x86_fold(
    im: &Image,
    base: u64,
    code: Code,
) -> Option<(String, &'static str)> {
    if !(16..=512).contains(&code.bytes.len()) {
        return None;
    }
    let mut c = code;
    if c.matches(&[0x48, 0x85, 0xf6]) {
        let end = c.jump(0x74)?;
        if let Some(s) = vector_loop(c, im, base, end) {
            return Some((
                s,
                "SSE2 reduction with matching lane, exit and scalar updates",
            ));
        }
        if let Some(s) = unrolled(c, end) {
            return Some((s, "unrolled reduction with matching scalar remainder"));
        }
    }
    let s = scalar_only(code, false).or_else(|| scalar_only(code, true))?;
    Some((
        s,
        "scalar slice fold with checked induction and return paths",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ELF: &[u8] = include_bytes!("../benchmarks/folds/level-2.elf");
    fn decode(bytes: &[u8], flags: u32) -> Option<String> {
        let mut b = crate::machine::input(
            std::path::Path::new("loop.raw"),
            Some("x86_64"),
            0,
            Some(&[0; 4]),
        )
        .unwrap();
        b.raw = false;
        let mut im = Image::new(&b, 1);
        im.ranges.push((0x402000, &ELF[0x2000..], flags));
        x86_fold(&im, 0x401180, Code { bytes, at: 0 }).map(|s| s.0)
    }
    #[test]
    fn rejects_truncated_reductions_and_mutable_tables() {
        let function = &ELF[0x1180..0x1232];
        assert!(decode(function, 4).unwrap().contains("u8"));
        assert!(decode(function, 6).is_none());
        for len in 0..function.len() {
            assert!(decode(&function[..len], 4).is_none(), "prefix {len}");
        }
    }
    #[test]
    fn verifies_bulk_and_scalar_paths_independently() {
        // Load, mask, subtract, stride, back edge, shuffle, tail mask, tail back edge.
        for at in [0x5a, 0x5d, 0x6d, 0x7e, 0x83, 0x8c, 0xa6, 0xb0] {
            let mut f = ELF[0x1180..0x1232].to_vec();
            f[at] ^= 1;
            assert!(decode(&f, 4).is_none(), "accepted change at +{at:#x}");
        }
    }
}
