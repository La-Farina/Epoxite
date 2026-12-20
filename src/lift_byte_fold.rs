//! Seeded AArch64 slice folds. Prove the 32-byte loop, its 4- or 8-byte
//! cleanup, and the final scalar iteration independently. Each source byte
//! and each live-in gets a distinct variable. Reject unknown register effects.
use super::*;

type Vector = Vec<Expr>;
type Bank = [Option<Vector>; 32];

fn identity(op: Op) -> u32 {
    match op {
        Sum | XorBits | OrBits => 0,
        Product => 1,
        AndBits => u32::MAX,
    }
}

fn splat(k: u32, n: usize) -> Vector {
    vec![Literal(k); n]
}

fn seeds(im: &Image, pc: u64, code: &[u32], stride: usize, big: bool) -> Option<Bank> {
    let mut constants = [None; 32];
    let mut pages = [None; 32];
    let mut v: Bank = Default::default();
    let mut scalar = Vec::new();
    let mut protected = [false; 32];
    let mut inserted = false;
    for (i, &w) in code.iter().enumerate() {
        let d = reg(w, 0);
        let x = reg(w, 5);
        let address = pc.checked_add(i as u64 * 4)?;
        if matches!(
            w,
            0x927e082a
                | 0x927d042a
                | 0x927be429
                | 0x91004008
                | 0x927be42b
                | 0xaa0903ea
                | 0x927ef029
                | 0x927dec29
                | 0xcb090148
                | 0x8b0a000a
        ) {
            if w == 0xcb090148 && !inserted {
                return None;
            }
            protected[d] = true;
            constants[d] = None;
            pages[d] = None;
            scalar.push(w);
            continue;
        }
        if w == 0x4e041d00 && !big && !inserted && !protected[8] && constants[8].is_none() {
            if v[0].as_ref()?.len() != 4 {
                return None;
            }
            v[0].as_mut()?[0] = Acc(32);
            inserted = true;
            continue;
        }
        if big && w & 0x9f000000 == 0x90000000 {
            if !matches!(d, 8..=11) || protected[d] {
                return None;
            }
            pages[d] = Some(select::adr(address, w, d as u32)?);
            constants[d] = None;
            continue;
        }
        if let Some(k) = mov_word(w) {
            if protected[d]
                || !(if big {
                    matches!(d, 8..=11)
                } else {
                    d == 10 || d == 8 && inserted
                })
            {
                return None;
            }
            constants[d] = Some(k);
            pages[d] = None;
            continue;
        }
        if (8..=15).contains(&d) || (!big && inserted && d == 0) {
            return None;
        }
        let val = match w {
            _ if w & 0xffc00000 == 0x3dc00000 && big => {
                let at = pages[x]?.checked_add(u64::from(imm12(w)) * 16)?;
                let mut lanes = Vec::new();
                for j in 0..4 {
                    lanes.push(Literal(im.constant(at.checked_add(j * 4)?, 4)? as u32));
                }
                lanes
            }
            _ if w & 0xfffffc00 == 0x4e040c00 => splat(constants[x]?, 4),
            _ if w & 0xfffffc00 == 0x4e020c00 => splat(constants[x]? & 65535, 8),
            _ if w & 0xfffffc00 == 0x0e020c00 => low_half(constants[x]? & 65535),
            _ if word_immediate(w).is_some() => splat(word_immediate(w)?, 4),
            _ if w & !0x703ff == 0x4f00e400 => splat(imm(w), 16),
            _ if w & !0x703ff == 0x4f008400 => splat(imm(w), 8),
            _ if w & !0x703ff == 0x0f008400 => low_half(imm(w)),
            _ if w & !0x703ff == 0x2f008400 => low_half(!imm(w) & 65535),
            _ if w & !31 == 0x6f00e400 => splat(0, 4),
            _ if w & !31 == 0x6f07e7e0 => splat(u32::MAX, 4),
            _ if w & !31 == 0x6f00e620 => splat(255, 4),
            _ => return None,
        };
        v[d] = Some(val);
    }
    let expected = if big {
        [
            if stride == 4 { 0x927e082a } else { 0x927d042a },
            0x927be429,
            0x91004008,
            0x927be42b,
        ]
    } else {
        [
            0xaa0903ea,
            if stride == 4 { 0x927ef029 } else { 0x927dec29 },
            0xcb090148,
            0x8b0a000a,
        ]
    };
    (scalar == expected && (big || inserted)).then_some(v)
}

fn low_half(k: u32) -> Vector {
    let mut v = splat(k, 8);
    v[4..].fill(Literal(0));
    v
}

fn table(src: &[Expr], index: &[Expr]) -> Option<Vector> {
    if src.len() != 16 || index.len() != 4 {
        return None;
    }
    index
        .iter()
        .map(|m| {
            let Literal(mask) = m else { return None };
            let [b, p, q, r] = mask.to_le_bytes();
            // An out-of-range TBL entry is zero. Require three zero-extension
            // bytes, regardless of which out-of-range index LLVM chose.
            if p < 16 || q < 16 || r < 16 {
                return None;
            }
            src.get(b as usize).cloned()
        })
        .collect()
}
fn extend(v: &[Expr], start: usize, n: usize) -> Option<Vector> {
    if v.len() != n * 2 {
        return None;
    }
    Some(v.get(start..start + n)?.to_vec())
}
fn sign(v: &Expr) -> Option<Expr> {
    match v {
        Literal(k) => Some(Literal(*k as i16 as u32)),
        Item(_) => Some(v.clone()),
        _ => None,
    }
}
fn size(t: &Expr) -> usize {
    match t {
        Group(_, v) => 1 + v.iter().map(size).sum::<usize>(),
        Neg(x) => 1 + size(x),
        _ => 1,
    }
}

// Only zero extension, table projection and explicitly decoded arithmetic
// can change the width of a symbolic lane. No unresolved memory operations.
fn execute(bank: &mut Bank, w: u32) -> Option<()> {
    let d = reg(w, 0);
    if (8..=15).contains(&d) {
        return None;
    }
    let x = reg(w, 5);
    let y = reg(w, 16);
    let get = |idx: usize| bank[idx].as_deref();
    let code = w & 0xffe0fc00;
    let val = match code {
        0x4e000000 => table(get(x)?, get(y)?)?,
        _ if w & 0xfffffc00 == 0x2f08a400 => extend(get(x)?, 0, 8)?,
        _ if w & 0xfffffc00 == 0x6f08a400 => extend(get(x)?, 8, 8)?,
        _ if w & 0xfffffc00 == 0x2f10a400 => extend(get(x)?, 0, 4)?,
        _ if w & 0xfffffc00 == 0x0e612800 => {
            let src = get(x)?;
            if src.len() != 4 || !src.iter().all(|e| matches!(e, Item(_))) {
                return None;
            }
            let mut z = src.to_vec();
            z.extend(splat(0, 4));
            z
        }
        0x6e004000 if x == y => {
            let mut v = get(x)?.to_vec();
            let half = v.len() / 2;
            v.rotate_left(half);
            v
        }
        0x0e003800 if x == y => {
            let src = get(x)?;
            if src.len() != 16 {
                return None;
            }
            let mut z = src[..4]
                .iter()
                .map(|v| join(Product, v.clone(), Literal(257)))
                .collect::<Vector>();
            z.extend(splat(0, 4));
            z
        }
        _ if matches!(w & !0x703ff, 0x2f009400 | 0x0f009400) => {
            let src = get(d)?;
            if src.len() != 8 {
                return None;
            }
            let mut z = splat(0, 8);
            for j in 0..4 {
                z[j] = if w >> 29 == 1 {
                    join(AndBits, src[j].clone(), Literal(!imm(w) & 65535))
                } else {
                    join(OrBits, src[j].clone(), Literal(imm(w)))
                };
            }
            z
        }
        0x2e601000 | 0x6e601000 | 0x2e603000 | 0x6e603000 | 0x2e60c000 | 0x6e60c000
        | 0x2e608000 | 0x6e608000 | 0x0e608000 => {
            let left = get(x)?;
            let right = get(y)?;
            let offset = if w >> 30 == 1 { 4 } else { 0 };
            let widen = matches!(code & 0xffff, 0x1000 | 0x3000);
            if right.len() != 8 || left.len() != if widen { 4 } else { 8 } {
                return None;
            }
            let mut z = Vec::new();
            for j in 0..4 {
                let b = right[j + offset].clone();
                if widen {
                    let term = if code & 0xffff == 0x3000 { neg(b) } else { b };
                    z.push(join(Sum, left[j].clone(), term));
                } else {
                    let a = left[j + offset].clone();
                    let mul = if code == 0x0e608000 {
                        join(Product, sign(&a)?, sign(&b)?)
                    } else {
                        join(Product, a, b)
                    };
                    if code & 0xffff == 0xc000 {
                        z.push(mul)
                    } else {
                        let prev = get(d)?;
                        if prev.len() != 4 {
                            return None;
                        }
                        z.push(join(Sum, prev[j].clone(), mul));
                    }
                }
            }
            z
        }
        _ => {
            let left = get(x)?;
            let right = get(y)?;
            let op = match code {
                0x2e201c00 => XorBits,
                0x6ea08400 => Sum,
                _ => Op::vector(w)?,
            };
            if left.len() != right.len() || (matches!(op, Sum | Product) && left.len() != 4) {
                return None;
            }
            let mut z = Vec::new();
            for (j, (a, b)) in left.iter().zip(right).enumerate() {
                if code == 0x2e201c00 && j >= left.len() / 2 {
                    z.push(Literal(0));
                    continue;
                }
                let b = if code == 0x6ea08400 {
                    neg(b.clone())
                } else {
                    b.clone()
                };
                z.push(join(op, a.clone(), b));
            }
            z
        }
    };
    if val.iter().map(size).sum::<usize>() > 512 {
        return None;
    }
    bank[d] = Some(val);
    Some(())
}

// Require a single independent transform for each byte. Constants may
// reassociate across the SIMD tree, as can the inputs and accumulators.
struct Terms<'a> {
    carry: Vec<bool>,
    item: Vec<Option<&'a Expr>>,
    constant: u32,
}
fn source(x: &Expr) -> Option<Option<usize>> {
    match x {
        Literal(_) => Some(None),
        Item(id) => Some(Some(*id)),
        Neg(v) => source(v),
        Acc(_) => None,
        Group(_, args) => {
            let mut found = None;
            for x in args {
                if let Some(i) = source(x)? {
                    if found.is_some_and(|j| j != i) {
                        return None;
                    }
                    found = Some(i)
                }
            }
            Some(found)
        }
    }
}
fn value(x: &Expr, b: u32) -> Option<u32> {
    match x {
        Literal(k) => Some(*k),
        Item(_) => Some(b),
        Acc(_) => None,
        Neg(t) => Some(value(t, b)?.wrapping_neg()),
        Group(op, list) => list
            .iter()
            .try_fold(identity(*op), |v, t| Some(op.apply(v, value(t, b)?))),
    }
}
impl<'a> Terms<'a> {
    fn add(&mut self, op: Op, x: &'a Expr) -> Option<()> {
        match x {
            Group(k, list) if *k == op => {
                for term in list {
                    self.add(op, term)?
                }
            }
            Literal(k) => self.constant = op.apply(self.constant, *k),
            Acc(i) => {
                let present = self.carry.get_mut(*i)?;
                if *present {
                    return None;
                }
                *present = true
            }
            _ => {
                let id = source(x)??;
                if self.item.get_mut(id)?.replace(x).is_some() {
                    return None;
                }
            }
        }
        Some(())
    }
    fn collect(op: Op, n: usize, lanes: impl Iterator<Item = &'a Expr>) -> Option<Self> {
        let mut t = Self {
            constant: identity(op),
            item: vec![None; n],
            carry: vec![false; n],
        };
        for x in lanes {
            t.add(op, x)?
        }
        if t.carry.contains(&false) || t.item.contains(&None) {
            return None;
        }
        Some(t)
    }
    fn agrees(&self, op: Op, other: &Self) -> Option<()> {
        let idem = matches!(op, OrBits | AndBits);
        let mut delta = self.constant ^ other.constant;
        if (!idem && op != XorBits && delta != 0) || self.carry != other.carry {
            return None;
        }
        for (lhs, rhs) in self.item.iter().zip(&other.item) {
            let (a, b) = ((*lhs)?, (*rhs)?);
            if a == b && (!idem || self.constant == other.constant) {
                continue;
            }
            // An invariant XOR may move in or out of each byte transform.
            // Account for its exact parity across the complete group.
            let diff = if op == XorBits {
                value(a, 0)? ^ value(b, 0)?
            } else {
                0
            };
            delta ^= diff;
            // A transform involving narrowing or widening can differ
            // syntactically. Check its complete, one-byte input domain.
            for x in 0..=255 {
                let (u, v) = (value(a, x)?, value(b, x)?);
                if if idem {
                    op.apply(self.constant, u) != op.apply(other.constant, v)
                } else {
                    u ^ v != diff
                } {
                    return None;
                }
            }
        }
        (op != XorBits || delta == 0).then_some(())
    }
}

fn epilogue(code: &[u32], big: bool) -> Option<(Op, Vec<u32>)> {
    let mut ops = code.to_vec();
    let cmp = ops.iter().position(|&w| w == 0xeb09003f)?;
    ops.remove(cmp);
    let at = ops
        .iter()
        .position(|&w| matches!(w, 0x6e004001 | 0x4eb1b800))?;
    let op = match (&ops[at..], big) {
        ([0x4eb1b800, 0x1e260008], _) => Sum,
        ([0x6e004001, 0x0ea19c00, 0x0e0c3c08, 0x1e26000b, 0x1b087d68], true)
        | ([0x6e004001, 0x0ea19c00, 0x0e0c3c08, 0x1e26000a, 0x1b087d48], false) => Product,
        ([0x6e004001, 0x2e211c00, 0x9e660008, 0xd360fd0b, 0x4a0b0108], true)
        | ([0x6e004001, 0x2e211c00, 0x9e660008, 0xd360fd0a, 0x4a0a0108], false) => XorBits,
        ([0x6e004001, 0x0ea11c00, 0x9e660008, 0xd360fd0b, 0x2a0b0108], true)
        | ([0x6e004001, 0x0ea11c00, 0x9e660008, 0xd360fd0a, 0x2a0a0108], false) => OrBits,
        ([0x6e004001, 0x0e211c00, 0x9e660008, 0xd360fd0b, 0x0a0b0108], true)
        | ([0x6e004001, 0x0e211c00, 0x9e660008, 0xd360fd0a, 0x0a0a0108], false) => AndBits,
        _ => return None,
    };
    ops.truncate(at);
    if ops.iter().any(|&w| Op::vector(w) != Some(op)) {
        return None;
    }
    Some((op, ops))
}

struct Fold {
    steps: Vector,
    stride: usize,
    seed: u32,
}
impl Fold {
    fn prove(&self, im: &Image, pc: u64, code: &[u32], big: bool) -> Option<Op> {
        let n = if big { 32 } else { self.stride };
        let load = if big {
            0xad7f8100
        } else if n == 4 {
            0xbc404540
        } else {
            0xfc408540
        };
        let head = code
            .iter()
            .position(|&w| w & (if big { !0x7c1f } else { !31 }) == load)?;
        let back = (head + 1..code.len()).find(|&j| code[j] == branch(j, head, 1))?;
        let (op, merges) = epilogue(&code[back + 1..], big)?;
        if !self.steps[0].updates(op, 0) {
            return None;
        }
        let mut bank = seeds(im, pc, &code[..head], self.stride, big)?;
        let mut body = Vec::new();
        let mut gpr = Vec::new();
        for &w in &code[head + 1..back] {
            if matches!(w, 0xf100816b | 0x91008108 | 0xb1001108 | 0xb1002108) {
                gpr.push(w)
            } else {
                body.push(w)
            }
        }
        if big && gpr != [0xf100816b, 0x91008108]
            || !big && gpr != [if n == 4 { 0xb1001108 } else { 0xb1002108 }]
        {
            return None;
        }
        // Every initialized vector written by this loop is treated as
        // live across the back edge. All other inputs must be invariant.
        let mut live = Vec::new();
        let mut start = identity(op);
        let mut seeded = false;
        for (r, slot) in bank.iter_mut().enumerate() {
            if !body.iter().any(|&w| reg(w, 0) == r) {
                continue;
            }
            let Some(v) = slot else { continue };
            if v.len() != 4 {
                return None;
            }
            for (j, a) in v.iter_mut().enumerate() {
                match *a {
                    Literal(k) => start = op.apply(start, k),
                    Acc(32) if !big && !seeded => seeded = true,
                    _ => return None,
                }
                *a = Acc(live.len() * 4 + j)
            }
            live.push(r)
        }
        if live.len() * 4 != n
            || (big && start != self.seed)
            || (!big && (!seeded || start != identity(op)))
        {
            return None;
        }
        let mut place = |r: usize, first: usize, len: usize| -> Option<()> {
            if (8..=15).contains(&r) || bank[r].is_some() {
                return None;
            }
            let mut v = splat(0, 16);
            for (j, t) in v[..len].iter_mut().enumerate() {
                *t = Item(first + j)
            }
            bank[r] = Some(v);
            Some(())
        };
        place(reg(code[head], 0), 0, n.min(16))?;
        if big {
            place(reg(code[head], 10), 16, 16)?
        }
        for &w in &body {
            execute(&mut bank, w)?
        }
        let want = Terms::collect(op, n, self.steps[..n].iter())?;
        // Closing the loop and materializing the final result are separate
        // paths. LLVM sometimes eliminates cancelling XORs on the latter.
        if live
            .iter()
            .any(|&r| bank[r].as_ref().is_none_or(|v| v.len() != 4))
        {
            return None;
        }
        Terms::collect(op, n, live.iter().flat_map(|&r| bank[r].iter().flatten()))?
            .agrees(op, &want)?;
        for w in merges {
            execute(&mut bank, w)?
        }
        let result = bank[0].as_ref()?;
        if result.len() != 4 {
            return None;
        }
        Terms::collect(op, n, result.iter())?.agrees(op, &want)?;
        Some(op)
    }
}

pub(super) fn infer(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let n = a.len();
    if !(60..=180).contains(&n)
        || a[0] != 0xb40000c1
        || a[2..4] != [0x540000e2, 0xaa1f03e9]
        || a[4] != a[12]
        || a[4] & 31 != 8
        || a[6] & 31 != 8
        || a[7..12] != [0x2a0803e0, 0xd65f03c0, 0xf100803f, 0x54000082, 0xaa1f03e9]
        || a[n - 2..] != a[7..9]
    {
        return None;
    }
    let stride = match a[1] {
        0xf100103f => 4,
        0xf100203f => 8,
        _ => return None,
    };
    let seed = mov_word(a[4])?;
    let empty = mov_word(a[6])?;
    let jump = |i: usize| -> Option<usize> {
        if a[i] >> 26 != 5 {
            return None;
        }
        let dest = (a[i] & 0x3ffffff) as usize + i;
        (dest < n).then_some(dest)
    };
    let mid = jump(13)?;
    let tail = jump(5)?;
    if mid <= 16
        || tail <= mid + 1
        || tail + 5 >= n
        || a[mid - 2] != branch(mid - 2, n - 2, 0)
        || a[mid - 1] != 0xb400000a | (((tail - mid + 1) as u32) << 5)
        || a[tail - 1] != branch(tail - 1, n - 2, 0)
        || a[tail..tail + 2] != [0xcb09002a, 0x8b090009]
    {
        return None;
    }
    let suffix = &a[tail + 2..n - 3];
    let repeat = tail + 2 + usize::from(mov_word(*suffix.first()?).is_some());
    if a[n - 3] != branch(n - 3, repeat, 1) {
        return None;
    }
    let steps = (0..32)
        .map(|id| scalar_step(suffix, id, true))
        .collect::<Option<Vector>>()?;
    let fold = Fold {
        steps,
        stride,
        seed,
    };
    let small = fold.prove(
        im,
        pc.checked_add(mid as u64 * 4)?,
        &a[mid..tail - 1],
        false,
    )?;
    let large = fold.prove(im, pc.checked_add(56)?, &a[14..mid - 2], true)?;
    if small != large {
        return None;
    }
    let guard = if empty == seed {
        String::new()
    } else {
        format!("if data.is_empty() {{ return {empty}; }}\n    ")
    };
    let step = fold.steps[0].describe().replace("item", "u32::from(byte)");
    Some(scalar(
        "data: &[u8]",
        "u32",
        format!("{guard}data.iter().fold({seed}u32, |acc, &byte| {step})"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_indices_must_zero_extend() {
        let src = (0..16).map(Item).collect::<Vector>();
        let mut masks = (0..4).map(|k| Literal(0xffff_ff0c | k)).collect::<Vector>();
        assert_eq!(table(&src, &masks).unwrap(), src[12..]);
        masks[1] = Literal(0xffff_010d);
        assert!(table(&src, &masks).is_none());
        masks[1] = Literal(0xffff_ff10);
        assert!(table(&src, &masks).is_none());
    }
    #[test]
    fn xor_delta_must_be_constant_and_cancel() {
        let normal = [Acc(0), Acc(1), Item(0), Item(1)];
        let alt = |k| {
            [
                Acc(0),
                Acc(1),
                join(AndBits, join(XorBits, Item(0), Literal(39)), Literal(255)),
                join(AndBits, join(XorBits, Item(1), Literal(k)), Literal(255)),
            ]
        };
        let flat = Terms::collect(XorBits, 2, normal.iter()).unwrap();
        let same = |v: &[Expr]| {
            Terms::collect(XorBits, 2, v.iter())
                .unwrap()
                .agrees(XorBits, &flat)
                .is_some()
        };
        assert!(same(&alt(39)));
        assert!(!same(&alt(38)));
        let mut nonlinear = alt(39);
        nonlinear[3] = join(XorBits, join(AndBits, Item(1), Literal(127)), Literal(39));
        assert!(!same(&nonlinear));
        assert!(Terms::collect(XorBits, 2, [Acc(0), Acc(1), Item(0), Item(0)].iter()).is_none());
    }
}
