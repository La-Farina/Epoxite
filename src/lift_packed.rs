//! Fold a packed, wrapping u32 sum. For each length residue, q is the
//! positive number of vector groups, k is a symbolic loop iteration.
//! Validate the induction step before eliminating the counted back edge.
//! Tokens identify input words; disjoint union is the only allowed addition.
use super::*;
use LaneOp::{
    Advance, CountBytes, FromWord, Horizontal, Indexed, Insert, Load, Low, Pair, Shuffle, SumBytes,
    Zero,
};
type Lanes = [Option<u64>; 4];
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
struct Linear {
    c: i64,
    q: i64,
    k: i64,
    ptr: i64,
}
fn lit(c: i64) -> Linear {
    Linear {
        c,
        ..Default::default()
    }
}
impl Linear {
    fn bounded(self) -> Option<Self> {
        (self.c.unsigned_abs() <= 65536
            && self.q.unsigned_abs() <= 256
            && self.k.unsigned_abs() <= 256
            && self.ptr.unsigned_abs() <= 1)
            .then_some(self)
    }
    fn add(self, x: Self, m: i64) -> Option<Self> {
        if m.unsigned_abs() > 65536 {
            return None;
        }
        Self {
            c: self.c + x.c * m,
            q: self.q + x.q * m,
            k: self.k + x.k * m,
            ptr: self.ptr + x.ptr * m,
        }
        .bounded()
    }
    fn offset(self, d: i64) -> Option<Self> {
        self.add(lit(d).bounded()?, 1)
    }
    fn sign(self) -> Option<i64> {
        if self.k != 0 || self.ptr != 0 {
            return None;
        }
        if self.q == 0 || (self.c + self.q).signum() == self.q.signum() {
            Some((self.c + self.q).signum())
        } else {
            None
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
enum Word {
    #[default]
    Unset,
    Num(Linear),
    Sum(u64),
}
use Word::*;
fn zero() -> Word {
    Num(lit(0))
}
fn combine(x: u64, y: u64) -> Option<u64> {
    (x & y == 0).then_some(x | y)
}
impl Word {
    fn number(self) -> Option<Linear> {
        if let Num(x) = self {
            Some(x)
        } else {
            None
        }
    }
    fn tokens(self) -> Option<u64> {
        if let Sum(x) = self {
            Some(x)
        } else if self == zero() {
            Some(0)
        } else {
            None
        }
    }
}
#[derive(Clone, Debug)]
struct Trace {
    abi: u8,
    length: Linear,
    cursor: Linear,
    used: u8,
    regs: [Word; 32],
    v: [Lanes; 32],
    flags: Option<(Linear, bool)>,
    stack: Vec<u8>,
}
impl Trace {
    fn new(abi: u8, length: Linear) -> Self {
        let mut s = Self {
            abi,
            length,
            cursor: lit(0),
            used: 0,
            regs: [Unset; 32],
            v: [[None; 4]; 32],
            flags: None,
            stack: vec![],
        };
        if abi != 2 {
            let (a, b) = if abi == 0 { (0, 1) } else { (7, 6) };
            s.regs[a] = Num(Linear { ptr: 1, ..lit(0) });
            s.regs[b] = Num(length);
        }
        s
    }
    fn reg(&self, r: u8) -> Option<Linear> {
        self.regs[r as usize].number()
    }
    fn eval(&self, v: &E, w: u8) -> Option<Word> {
        let result = match v {
            RegIn(r) => self.regs[*r as usize],
            Stack(d) if self.abi == 2 && d % 4 == 0 => {
                match (*d / 4).checked_sub(self.stack.len() as u64)? {
                    1 => Num(Linear { ptr: 1, ..lit(0) }),
                    2 => Num(self.length),
                    _ => return None,
                }
            }
            K(n) => Num(lit(if w == 32 { *n as i32 as i64 } else { *n as i64 }).bounded()?),
            Bin(Xor, l, r) if l == r => zero(),
            Bin(And, l, r) if l == r => self.eval(l, w)?,
            Bin(And, l, r) => {
                let a = self.eval(l, w)?.number()?;
                let b = self.eval(r, w)?.number()?;
                if b != lit(b.c) || a.ptr != 0 || a.k != 0 || a.c < 0 {
                    return None;
                }
                if b.c < 0 {
                    let step = -b.c;
                    if !(step as u64).is_power_of_two() || a.q % step != 0 {
                        return None;
                    }
                    Num(Linear { c: a.c & b.c, ..a })
                } else {
                    if a.q % ((b.c + 1) as u64).next_power_of_two() as i64 != 0 {
                        return None;
                    }
                    Num(lit(a.c & b.c))
                }
            }
            Bin(Or, l, r) if **l == K(0) => self.eval(r, w)?,
            Bin(Or, l, r) if **r == K(0) => self.eval(l, w)?,
            Bin(op, l, r) => {
                let (x, y) = (self.eval(l, w)?, self.eval(r, w)?);
                if matches!(op, Add) && w == 32 && (matches!(x, Sum(_)) || matches!(y, Sum(_))) {
                    Sum(combine(x.tokens()?, y.tokens()?)?)
                } else {
                    let (x, y) = (x.number()?, y.number()?);
                    Num(match op {
                        Add | Inc => x.add(y, 1)?,
                        Sub | Dec => x.add(y, -1)?,
                        Mul if y == lit(y.c) => lit(0).add(x, y.c)?,
                        _ => return None,
                    })
                }
            }
            Shift(0, a, n) if matches!(**n, K(0..=4)) => {
                let K(k) = **n else { return None };
                Num(lit(0).add(self.eval(a, w)?.number()?, 1 << k)?)
            }
            _ => return None,
        };
        if result == Unset {
            return None;
        }
        if w == 32 && self.abi != 2 && matches!(result,Num(l) if l.ptr!=0||l.q!=0||l.k!=0) {
            return None;
        }
        Some(result)
    }
    fn load(&mut self, at: Linear) -> Option<u64> {
        if self.used >= 60
            || at.ptr != 1
            || at
                != (Linear {
                    ptr: 1,
                    ..self.cursor
                })
        {
            return None;
        }
        let bit = 1u64 << self.used;
        self.used += 1;
        self.cursor = self.cursor.offset(4)?;
        Some(bit)
    }
    fn load_vec(&mut self, reg: u8, addr: Linear) -> Option<()> {
        for j in 0..4 {
            let x = self.load(addr.offset(j * 4)?)?;
            self.v[reg as usize][j as usize] = Some(x)
        }
        Some(())
    }
    fn instruction(&mut self, i: &Inst) -> Option<()> {
        if let Some(op) = i.vector {
            match op {
                Zero(d) => self.v[d as usize] = [Some(0); 4],
                Load(d, b, off) => self.load_vec(d, self.reg(b)?.offset(off)?)?,
                Advance(d, b, post) => {
                    let base = self.reg(b)?;
                    self.load_vec(d, base)?;
                    self.regs[b as usize] = Num(base.offset(post)?)
                }
                Pair(d, e, b, off, post) => {
                    let base = self.reg(b)?;
                    self.load_vec(d, base.offset(off)?)?;
                    self.load_vec(e, base.offset(off + 16)?)?;
                    self.regs[b as usize] = Num(base.offset(post)?)
                }
                Indexed(d, b, k, m, off) => {
                    self.load_vec(d, self.reg(b)?.add(self.reg(k)?, m as i64)?.offset(off)?)?
                }
                LaneOp::Add(d, l, r) => {
                    let (x, y) = (self.v[l as usize], self.v[r as usize]);
                    self.v[d as usize] = std::array::from_fn(|j| combine(x[j]?, y[j]?));
                }
                Horizontal(d, r) => {
                    let mut sum = 0;
                    for x in self.v[r as usize] {
                        sum = combine(sum, x?)?
                    }
                    self.v[d as usize] = [Some(sum), Some(0), Some(0), Some(0)]
                }
                Shuffle(d, r, imm) => {
                    let x = self.v[r as usize];
                    self.v[d as usize] =
                        std::array::from_fn(|j| x[usize::from((imm >> (2 * j)) & 3)]);
                }
                Low(d, r) => self.regs[d as usize] = Sum(self.v[r as usize][0]?),
                Insert(d, r) => self.v[d as usize][0] = Some(self.regs[r as usize].tokens()?),
                _ => return None,
            }
        } else if let Some(l) = i.load {
            if l.bits != 32 || l.pair.is_some() || l.post != 0 && l.dst == l.base {
                return None;
            }
            let mut addr = self.reg(l.base)?.offset(l.offset)?;
            if let Some((r, m)) = l.index {
                addr = addr.add(self.reg(r)?, m as i64)?
            }
            let token = self.load(addr)?;
            let slot = &mut self.regs[l.dst as usize];
            *slot = match l.op {
                None => Sum(token),
                Some(Math::Add) => {
                    self.flags = None;
                    Sum(combine(slot.tokens()?, token)?)
                }
                _ => return None,
            };
            if l.post != 0 {
                self.regs[l.base as usize] = Num(self.reg(l.base)?.offset(l.post)?)
            }
        } else {
            match &i.action {
                Action::Nop | Action::Zero(..) => (),
                Action::Push(r) if self.abi == 2 && matches!(r, 3 | 5 | 6 | 7) => {
                    self.stack.push(*r)
                }
                Action::Pop(r) if self.abi == 2 && self.stack.pop() == Some(*r) => {
                    self.regs[*r as usize] = Unset
                }
                Action::Assign(d, w @ (32 | 64), v, set) => {
                    let x = self.eval(v, *w)?;
                    if *set {
                        self.flags = x.number().map(|n| (n, matches!(v, Bin(Sub, ..))))
                    }
                    if let Some(r) = d {
                        if self.abi != 0 && *r == 4 || self.abi == 0 && *r == 31 {
                            return None;
                        }
                        self.regs[*r as usize] = x
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }
    fn branch(&self, i: &Inst, c: &str) -> Option<bool> {
        if let Action::Zero(r, 64, eq) = i.action {
            return Some((self.reg(r)?.sign()? == 0) == eq);
        }
        let (x, cmp) = self.flags?;
        let sign = if cmp
            && x.k == 0
            && x.ptr == 0
            && x.q > 0
            && x.q + x.c == 0
            && matches!(condition(c)?, 2 | 3)
        {
            0
        } else {
            x.sign()?
        };
        Some(match condition(c)? {
            4 => sign == 0,
            5 => sign != 0,
            2 if cmp => sign < 0,
            3 if cmp => sign >= 0,
            _ => return None,
        })
    }
    fn accelerate(&mut self, body: &[&Inst], group: i64) -> Option<()> {
        // Only a straight-line first loop made of loads, induction
        // arithmetic and lane-wise additions with zero-initialized sums.
        if self.used != 0 || self.cursor != lit(0) {
            return None;
        }
        let mut accum = BTreeSet::new();
        let mut scratch = BTreeSet::new();
        let mut test = self.clone();
        for &i in body {
            if !matches!(i.flow, Flow::Next) || i.load.is_some() {
                return None;
            }
            match i.vector {
                Some(Pair(d, e, ..)) => {
                    scratch.insert(d);
                    scratch.insert(e);
                }
                Some(Indexed(d, ..) | Load(d, ..) | Advance(d, ..)) => {
                    scratch.insert(d);
                }
                Some(LaneOp::Add(d, l, r)) => {
                    if !((d == l && scratch.contains(&r)) || (d == r && scratch.contains(&l)))
                        || self.v[d as usize] != [Some(0); 4]
                    {
                        return None;
                    }
                    accum.insert(d);
                }
                None if matches!(i.action, Action::Assign(..) | Action::Nop) => (),
                _ => return None,
            }
            test.instruction(i)?;
        }
        if !scratch.is_disjoint(&accum) || accum.is_empty() || i64::from(test.used) != group {
            return None;
        }
        let mut next = self.clone();
        for r in 0..32 {
            if self.regs[r] == test.regs[r] {
                continue;
            }
            let (a, b) = (self.reg(r as u8)?, test.reg(r as u8)?);
            if a.q != b.q || a.ptr != b.ptr {
                return None;
            }
            next.regs[r] = Num(Linear { k: b.c - a.c, ..a }.bounded()?);
        }
        next.cursor.k = 4 * group;
        next.flags = None;
        let before = next.regs;
        for &i in body {
            next.instruction(i)?
        }
        for (r, old) in before.into_iter().enumerate() {
            if let Num(a) = old {
                if next.regs[r] != Num(a.offset(a.k)?) {
                    return None;
                }
                self.regs[r] = Num(Linear {
                    k: 0,
                    q: a.q + a.k,
                    ..a
                }
                .bounded()?);
            } else if old != next.regs[r] {
                return None;
            }
        }
        // NE is taken iff k+1 != q. Require a small exact stride.
        let (delta, _) = next.flags?;
        if delta.ptr != 0 || delta.k != delta.c || delta.q != -delta.k || delta.k.abs() != group {
            return None;
        }
        self.flags = Some((lit(0), false));
        self.cursor.q = 4 * group;
        self.used = next.used;
        self.v = next.v;
        for r in scratch {
            self.v[r as usize] = [None; 4]
        }
        Some(())
    }
}
fn check(g: &Graph, abi: u8, head: u64, tail: u64, group: i64, length: Linear) -> Option<()> {
    let mut trace = Trace::new(abi, length);
    let mut pc = g.start;
    let mut fast = false;
    for _ in 0..256 {
        if pc == head {
            if fast || length.q == 0 {
                return None;
            }
            let body = g.map.range(head..tail).map(|(_, i)| i).collect::<Vec<_>>();
            trace.accelerate(&body, group)?;
            fast = true;
            pc = g.map[&tail].next;
            continue;
        }
        let i = g.map.get(&pc)?;
        trace.instruction(i)?;
        pc = match &i.flow {
            Flow::Next => i.next,
            Flow::Jump(t) => *t,
            Flow::Branch(c, t) => {
                if trace.branch(i, c)? {
                    *t
                } else {
                    i.next
                }
            }
            Flow::Return => {
                if trace.stack.is_empty()
                    && fast == (length.q != 0)
                    && trace.cursor == lit(0).add(length, 4)?
                    && trace.regs[0].tokens()? == (1u64 << trace.used) - 1
                {
                    return Some(());
                }
                return None;
            }
            _ => return None,
        }
    }
    None
}
pub(super) fn recover(g: &Graph, abi: u8) -> Option<String> {
    if abi == 0 && g.map.len() == 5 {
        let ops = g.map.values().filter_map(|i| i.vector).collect::<Vec<_>>();
        if let [FromWord(a, 0), CountBytes(b, c), SumBytes(d, e), Low(0, f)] = ops.as_slice() {
            if a == c
                && b == e
                && d == f
                && g.map.values().take(4).all(|i| matches!(i.flow, Flow::Next))
                && matches!(g.map.values().last()?.flow, Flow::Return)
            {
                return Some("(x: u32) -> u32 {\n    x.count_ones()\n}\n".into());
            }
        }
    }
    if g.map.len() > 96 || !g.map.values().any(|i| matches!(i.vector, Some(Zero(_)))) {
        return None;
    }
    let mut best = None;
    for (&at, i) in &g.map {
        let Flow::Branch(c, head) = &i.flow else {
            continue;
        };
        if *head >= at || condition(c) != Some(5) {
            continue;
        }
        let width = g
            .map
            .range(*head..at)
            .map(|(_, i)| match i.vector {
                Some(Pair(..)) => 8,
                Some(Load(..) | Indexed(..) | Advance(..)) => 4,
                _ => 0,
            })
            .sum::<i64>();
        if width > best.map_or(0, |(_, _, w)| w) {
            best = Some((*head, at, width))
        }
    }
    let (head, tail, group) = best?;
    if !matches!(group, 4 | 8 | 16 | 32) {
        return None;
    }
    for r in 0..group {
        for q in [0, group] {
            check(g, abi, head, tail, group, Linear { q, ..lit(r) })?;
        }
    }
    Some("(data: &[u32]) -> u32 {\n    data.iter().copied().fold(0, u32::wrapping_add)\n}\n".into())
}
