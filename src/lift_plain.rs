//! Source-level recovery for exact-width scalar graphs. Expressions are kept
//! separate from the checked machine translation so a failed match loses no code.
use super::*;
#[path = "lift_owned.rs"]
mod owned;
#[path = "lift_detail.rs"]
mod detail;
#[path = "lift_paths.rs"]
mod paths;
#[path = "lift_shapes.rs"]
mod shapes;
#[path = "lift_forward.rs"]
mod forward;
pub(super) fn models(
    b: &BinaryInfo,
    im: &Image,
    units: &BTreeMap<u64, Unit>,
    graphs: &BTreeMap<u64, Graph>,
) -> BTreeMap<u64, Model> {
    let mut out = BTreeMap::new();
    let mut known = BTreeMap::new();
    for f in &b.funcs {
        if let Some(n) = units.get(&f.address).and_then(arity) {
            known.insert(f.address, (ident(f), n));
        }
    }
    let index = b.funcs.iter().map(|f| (f.address,f)).collect::<BTreeMap<_,_>>();
    let mut pending = Vec::new();
    for (&addr, g) in graphs {
        if let Some(model)=index.get(&addr).and_then(|f|detail::infer(im,f,g)){
            out.insert(addr,model);
            known.remove(&addr);
            continue;
        }
        if g.map.len() > 128 {
            continue;
        }
        let unit = units.get(&addr);
        if let Some(m) = owned::recognize(im, g, graphs) {
            out.insert(addr, m);
            known.remove(&addr);
            continue;
        }
        let Some(u) = unit.filter(|u| u.guard.is_none()) else {
            continue;
        };
        if u.calls.is_empty() {
            if let Some(m) = paths::infer(im.abi, g, &BTreeMap::new(), u.pretty.is_none()) {
                if !m.signature.contains(" -> u32 {") {
                    known.remove(&addr);
                }
                out.insert(addr, m);
            }
        } else if !u.linked
            && u.pretty.is_none()
            && g.map.values().any(|i| matches!(i.flow, Flow::Branch(..)))
        {
            pending.push(addr)
        }
    }
    for _ in 0..6 {
        let old = pending.len();
        pending.retain(|a| {
            if !units[a].calls.iter().all(|t| known.contains_key(t)) {
                return true;
            }
            if let Some(m) = paths::infer(im.abi, &graphs[a], &known, true) {
                if let Some(f) = b.funcs.iter().find(|f| f.address == *a) {
                    if let Some((head, _)) = m
                        .signature
                        .split_once(") -> u32 {")
                        .filter(|(args, _)| !args.contains('&'))
                    {
                        known.insert(*a, (ident(f), head.matches(": u32").count() as u8));
                    }
                }
                out.insert(*a, m);
            }
            false
        });
        if old == pending.len() {
            break;
        }
    }
    forward::infer(b, im.abi, units, graphs, &mut out);
    out
}
#[path = "lift_typed.rs"]
mod typed;
pub(super) fn tables(im: &Image, g: &mut Graph, end: u64) {
    shapes::tables(im, g, end)
}
pub(super) fn advanced(
    b: &BinaryInfo,
    im: &Image,
    units: &mut BTreeMap<u64, Unit>,
    graphs: &BTreeMap<u64, Graph>,
) {
    shapes::link(b, im, units, graphs)
}

pub(super) fn enhanced(im: &Image, g: &Graph) -> Option<String> {
    shapes::data(im, g).or_else(|| typed::recover(im, g))
}
type B = Box<E>;
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum E {
    Arg(u8),
    RegIn(u8),
    Local(u64, u8),
    Index,
    K(u64),
    Stack(u64),
    Div(B, B, bool),
    Bin(Math, B, B),
    Shift(u8, B, B),
    Unary(&'static str, B),
    Pick(Box<Test>, B, B),
}
use E::*;
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Test {
    a: E,
    b: E,
    op: &'static str,
    signed: bool,
}
#[derive(Default, Debug)]
pub(super) enum Action {
    #[default]
    Nop,
    Unknown,
    Push(u8),
    Pop(u8),
    Save {
        load: bool,
        offset: i64,
        adjust: i64,
        regs: Vec<u8>,
    },
    Slot(u64, u8),
    Access {
        load: bool,
        r: u8,
        bits: u8,
        base: u8,
        index: Option<u8>,
    },
    Zero(u8, u8, bool),
    Divide(u8, u8),
    Quotient(u8, u8, u8, u8),
    Assign(Option<u8>, u8, E, bool),
    Choose(u8, u8, u8, E, E),
}
fn mask(w: u8) -> u64 {
    u64::MAX >> (64 - w)
}
fn boxed(e: E) -> B {
    Box::new(e)
}
fn binary(op: Math, a: E, b: E) -> E {
    Bin(op, boxed(a), boxed(b))
}
fn shift(h: u8, x: E, k: E) -> E {
    Shift(h, boxed(x), boxed(k))
}
pub(super) fn address32(r: u8, base: u8, index: Option<(u8, u64)>, disp: i64) -> Action {
    let mut x = RegIn(base);
    if let Some((ix, scale)) = index {
        x = binary(Add, x, binary(Mul, RegIn(ix), K(scale)))
    }
    if disp != 0 {
        x = binary(Add, x, K(disp as u32 as u64))
    }
    Action::Assign(Some(r), 32, x, false)
}
fn n(s: &str) -> Option<u64> {
    s.strip_suffix("u64").unwrap_or(s).parse().ok()
}
fn strip<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    s.strip_prefix(a)?.strip_suffix(b)
}
// These tokens are produced only by Place::read / the address builder. Match
// a closed set of operands. Never evaluate source strings from the input.
fn operand(s: &str, w: u8) -> Option<E> {
    if !matches!(w, 32 | 64) {
        return None;
    }
    let s = if w == 32 {
        strip(s, "((", ") as u32 as u64)").unwrap_or(s)
    } else {
        s
    };
    if let Some(x) = strip(s, "!(", ")") {
        return Some(binary(Xor, operand(x, w)?, K(mask(w))));
    }
    if let Some(x) = strip(s, "(", ").wrapping_neg()") {
        return Some(binary(Sub, K(0), operand(x, w)?));
    }
    if let Some(k) = n(s) {
        return Some(K(k & mask(w)));
    }
    if let Some(r) = strip(s, "s.r[", "]") {
        return Some(RegIn(r.parse().ok()?));
    }
    for bits in [8, 16, 32] {
        if let Some(addr) = strip(s, "s.load(", &format!(",{bits})?")) {
            let addr = strip(addr, "((", ") as u32 as u64)")?;
            let slot = Stack(n(strip(addr, "(s.r[4]).wrapping_add(", ")")?)?);
            return Some(if bits == 32 {
                slot
            } else {
                binary(And, slot, K(mask(bits)))
            });
        }
    }
    if let Some(v) = strip(s, "shift(", ")") {
        let mut p = v.rsplitn(4, ',');
        let h = p.next()?.parse().ok()?;
        if p.next()?.parse::<u8>().ok()? != w {
            return None;
        }
        let k = operand(p.next()?, w)?;
        return Some(shift(h, operand(p.next()?, w)?, k));
    }
    // Addition and scaling in LEA, or the product operand in MADD.
    for (name, op) in [
        ("wrapping_add", Add),
        ("wrapping_mul", Mul),
        ("wrapping_sub", Sub),
    ] {
        if let Some((l, r)) = s.strip_suffix(')')?.split_once(&format!(".{name}(")) {
            let l = strip(l, "(", ")").unwrap_or(l);
            return Some(binary(op, operand(l, w)?, operand(r, w)?));
        }
    }
    None
}
pub(super) fn condition(s: &str) -> Option<u8> {
    strip(s, "s.cond(", ")?")?.parse().ok()
}
impl Action {
    pub(super) fn field(dst: u8, w: u8, shift: u32, v: u64) -> Self {
        Self::Assign(
            Some(dst),
            w,
            binary(
                Or,
                binary(And, RegIn(dst), K(!(65535u64 << shift) & mask(w))),
                K(v),
            ),
            false,
        )
    }
    pub(super) fn write(dst: &Place, w: u8, v: &str) -> Self {
        if let (Reg(r), Some(x)) = (dst, operand(v, w)) {
            Self::Assign(Some(*r), w, x, false)
        } else {
            Self::Unknown
        }
    }
    pub(super) fn math(op: Math, dst: &Place, w: u8, x: &str, y: &str, flags: bool) -> Self {
        let d = match dst {
            Reg(r) => Some(*r),
            Discard => None,
            _ => return Self::Unknown,
        };
        if let (Some(a), Some(b)) = (operand(x, w), operand(y, w)) {
            Self::Assign(d, w, binary(op, a, b), flags)
        } else {
            Self::Unknown
        }
    }
    pub(super) fn choose(dst: u8, w: u8, c: &str, x: &str, y: &str) -> Self {
        if let (Some(k), Some(a), Some(b)) = (condition(c), operand(x, w), operand(y, w)) {
            Self::Choose(dst, w, k, a, b)
        } else {
            Self::Unknown
        }
    }
    pub(super) fn shift(dst: u8, w: u8, h: u8, amount: &str, flags: bool) -> Self {
        if let Some(k) = operand(amount, w) {
            Self::Assign(Some(dst), w, shift(h, RegIn(dst), k), flags)
        } else {
            Self::Unknown
        }
    }
    pub(super) fn unary(dst: u8, w: u8, src: u8, op: &'static str) -> Self {
        Self::Assign(Some(dst), w, Unary(op, boxed(RegIn(src))), false)
    }
    pub(super) fn bitshift(dst: u8, w: u8, src: u8, h: u8, k: u32) -> Self {
        Self::Assign(Some(dst), w, shift(h, RegIn(src), K(k as u64)), false)
    }
}
impl E {
    fn size(&self) -> usize {
        match self {
            Div(a, b, _) | Bin(_, a, b) | Shift(_, a, b) => 1 + a.size() + b.size(),
            Unary(_, a) => 1 + a.size(),
            Pick(t, a, b) => 1 + t.a.size() + t.b.size() + a.size() + b.size(),
            _ => 1,
        }
    }
    fn map(&self, f: &impl Fn(&E) -> Option<E>, w: u8) -> Option<E> {
        let v = match self {
            Div(a, b, r) => Div(boxed(a.map(f, w)?), boxed(b.map(f, w)?), *r),
            Bin(op, a, b) if matches!(op, Xor | Sub) && a == b => K(0),
            Bin(op, a, b) => simplify(*op, a.map(f, w)?, b.map(f, w)?, w),
            Shift(h, a, k) => {
                let x = a.map(f, w)?;
                let k = k.map(f, w)?;
                if let Bin(And, y, m) = &k {
                    if let K(bits) = **m {
                        if bits & (w as u64 - 1) == w as u64 - 1 {
                            return Some(shift(*h, x, (**y).clone()));
                        }
                    }
                }
                if let K(n) = k {
                    let n = n % w as u64;
                    if n == 0 {
                        x
                    } else if matches!(h, 3 | 4) && n > w as u64 / 2 {
                        shift(7 - *h, x, K(w as u64 - n))
                    } else {
                        shift(*h, x, K(n))
                    }
                } else {
                    shift(*h, x, k)
                }
            }
            Unary(op, a) => Unary(op, boxed(a.map(f, w)?)),
            Pick(t, a, b) => pick(
                Test {
                    a: t.a.map(f, w)?,
                    b: t.b.map(f, w)?,
                    ..**t
                },
                a.map(f, w)?,
                b.map(f, w)?,
            ),
            _ => f(self)?,
        };
        (v.size() <= 128).then_some(v)
    }
    fn leaves(&self, visit: &mut impl FnMut(&E)) {
        match self {
            Div(a, b, _) | Bin(_, a, b) | Shift(_, a, b) => {
                a.leaves(visit);
                b.leaves(visit)
            }
            Unary(_, a) => a.leaves(visit),
            Pick(t, a, b) => {
                t.a.leaves(visit);
                t.b.leaves(visit);
                a.leaves(visit);
                b.leaves(visit)
            }
            _ => visit(self),
        }
    }
}
fn simplify(op: Math, mut a: E, mut b: E, w: u8) -> E {
    let m = mask(w);
    let op = match op {
        Inc => Add,
        Dec => Sub,
        x => x,
    };
    if let (K(x), K(y)) = (&a, &b) {
        return K(match op {
            Add => x.wrapping_add(*y),
            Sub => x.wrapping_sub(*y),
            Mul => x.wrapping_mul(*y),
            Or => x | y,
            And => x & y,
            Xor => x ^ y,
            _ => unreachable!(),
        } & m);
    }
    if matches!(op, Add | Or | And | Xor | Mul)
        && (matches!(a, K(_)) && !matches!(b, K(_)) || !matches!(b, K(_)) && b < a)
    {
        std::mem::swap(&mut a, &mut b)
    }
    if a == b {
        match op {
            Xor | Sub => return K(0),
            And | Or => return a,
            _ => {}
        }
    }
    if let K(k) = b {
        match op {
            Add | Or | Xor | Sub if k == 0 => return a,
            Mul if k == 1 => return a,
            And if k == m => return a,
            And | Mul if k == 0 => return K(0),
            Add if k > m / 2 => return binary(Sub, a, K(0u64.wrapping_sub(k) & m)),
            _ => {}
        }
    }
    if let (Bin(op1, x, k1), Bin(op2, y, k2)) = (&a, &b) {
        if let (K(p), K(q)) = (&**k1, &**k2) {
            if x == y && *op1 == And && *op2 == And && matches!(op, Or | Xor | And) {
                let bits = match op {
                    Or => p | q,
                    Xor => p ^ q,
                    _ => p & q,
                };
                return simplify(And, (**x).clone(), K(bits & m), w);
            }
        }
    }
    if let (Bin(prior, x, k), K(t)) = (&a, &b) {
        if let K(u) = **k {
            let value = match (*prior, op) {
                (Mul, Mul) => Some((Mul, u.wrapping_mul(*t))),
                (Xor, Xor) => Some((Xor, u ^ t)),
                (Or, Or) => Some((Or, u | t)),
                (Add, Add) | (Sub, Sub) => Some((op, u.wrapping_add(*t))),
                (Add, Sub) | (Sub, Add) => Some((*prior, u.wrapping_sub(*t))),
                _ => None,
            };
            if let Some((next, n)) = value {
                return simplify(next, (**x).clone(), K(n & m), w);
            }
        }
    }
    if let (And, Bin(And, base, prior), K(bits)) = (op, &a, &b) {
        if let K(old) = **prior {
            return simplify(And, (**base).clone(), K(old & bits), w);
        }
    }
    if op == Add {
        for (u, v) in [(&a, &b), (&b, &a)] {
            if let Shift(0, x, k) = v {
                if let K(s) = **k {
                    if **x == *u && s < 64 {
                        return binary(Mul, u.clone(), K(((1u64 << s) + 1) & m));
                    }
                }
            }
            if let Bin(Mul, x, k) = v {
                if let K(s) = **k {
                    if **x == *u {
                        return binary(Mul, u.clone(), K(s.wrapping_add(1) & m));
                    }
                }
            }
        }
    }
    if let (Sub, Bin(Mul, l, r)) = (op, &b) {
        for (u, v) in [(l, r), (r, l)] {
            if let Div(x, y, false) = u.as_ref() {
                if **x == a && v == y {
                    return Div(x.clone(), y.clone(), true);
                }
            }
        }
    }
    if let Shift(0, x, k) = &a {
        if let K(s) = **k {
            if op == Sub && **x == b && s < 64 {
                return binary(Mul, b, K((1u64 << s) - 1));
            }
        }
    }
    binary(op, a, b)
}
fn pick(t: Test, a: E, b: E) -> E {
    if a == b {
        return a;
    }
    if t.signed && t.b == K(0) {
        let neg = |v: &E| binary(Sub, K(0), v.clone());
        if (t.op == ">=" && t.a == a && b == neg(&a))
            || (t.op == "<" && a == neg(&b) && t.a == b)
            || (t.op == "<" && t.a == b && b == neg(&a))
        {
            let x = if t.op == "<" && a == neg(&b) { b } else { a };
            return Unary("unsigned_abs", boxed(x));
        }
    }
    Pick(Box::new(t), boxed(a), boxed(b))
}

#[derive(Clone)]
struct State {
    regs: [Option<E>; 32],
    stack: Vec<(u8, Option<E>)>,
    flags: Option<(E, E)>,
    abi: u8,
    w: u8,
}
impl State {
    fn new(abi: u8, w: u8) -> Self {
        let mut s = Self {
            regs: std::array::from_fn(|_| None),
            stack: Vec::new(),
            flags: None,
            abi,
            w,
        };
        let regs: &[usize] = match abi {
            0 => &[0, 1, 2, 3, 4, 5, 6, 7],
            1 => &[7, 6, 2, 1, 8, 9],
            _ => &[],
        };
        for (i, &r) in regs.iter().enumerate() {
            s.regs[r] = Some(Arg(i as u8))
        }
        s
    }
    fn get(&self, r: u8) -> Option<E> {
        self.regs.get(r as usize)?.clone()
    }
    fn eval(&self, e: &E) -> Option<E> {
        e.map(
            &|x| match *x {
                RegIn(r) => self.get(r),
                Stack(bytes) if self.abi == 2 && bytes % 4 == 0 => {
                    let i = bytes
                        .checked_div(4)?
                        .checked_sub(1 + self.stack.len() as u64)?;
                    (i < 8).then_some(Arg(i as u8))
                }
                Stack(_) => None,
                _ => Some(x.clone()),
            },
            self.w,
        )
    }
    fn test(&self, k: u8) -> Option<Test> {
        let (raw, value) = self.flags.as_ref()?;
        let (a, b, op, signed) = match (k, raw) {
            (4 | 5, Bin(Sub, a, b)) => (
                (**a).clone(),
                (**b).clone(),
                if k == 4 { "==" } else { "!=" },
                false,
            ),
            (4 | 5, _) => (value.clone(), K(0), if k == 4 { "==" } else { "!=" }, false),
            (2 | 3 | 6 | 7 | 12..=15, Bin(Sub, a, b)) => {
                let op = match k {
                    2 | 12 => "<",
                    3 | 13 => ">=",
                    6 | 14 => "<=",
                    _ => ">",
                };
                ((**a).clone(), (**b).clone(), op, k >= 12)
            }
            (8 | 9, _) => (value.clone(), K(0), if k == 8 { "<" } else { ">=" }, true),
            _ => return None,
        };
        Some(Test { a, b, op, signed })
    }
    fn branch(&self, ins: &Inst, c: &str) -> Option<Test> {
        if let Action::Zero(r, w, eq) = ins.action {
            if self.w != w {
                return None;
            }
            return Some(Test {
                a: self.get(r)?,
                b: K(0),
                op: if eq { "==" } else { "!=" },
                signed: false,
            });
        }
        self.test(condition(c)?)
    }
    fn run(&mut self, ins: &Inst) -> Option<()> {
        match &ins.action {
            Action::Nop | Action::Zero(..) => {}
            Action::Unknown => return None,
            Action::Push(r) if self.abi == 2 && matches!(r, 3 | 5 | 6 | 7) => {
                self.stack.push((*r, self.get(*r)));
            }
            Action::Pop(r) if self.abi == 2 => {
                let (saved, v) = self.stack.pop()?;
                if saved != *r {
                    return None;
                }
                self.regs[*r as usize] = v;
            }
            Action::Divide(r, w) if *w == self.w => {
                if self.get(2)? != K(0) {
                    return None;
                }
                let x = boxed(self.get(0)?);
                let y = boxed(self.get(*r)?);
                self.regs[0] = Some(Div(x.clone(), y.clone(), false));
                self.regs[2] = Some(Div(x, y, true));
                self.flags = None;
            }
            Action::Quotient(d, w, x, y) if *w == self.w => {
                self.regs[*d as usize] =
                    Some(Div(boxed(self.get(*x)?), boxed(self.get(*y)?), false))
            }
            Action::Choose(r, w, k, a, b) if *w == self.w => {
                if let Some((Bin(Add, x, y), sum)) = &self.flags {
                    let ok = if self.abi == 0 { 2 } else { 3 };
                    if *k == ok && self.eval(a)? == *sum && self.eval(b)? == K(mask(self.w)) {
                        self.regs[*r as usize] =
                            Some(Unary("saturate", boxed(Bin(Add, x.clone(), y.clone()))));
                        return Some(());
                    }
                }
                let e = pick(self.test(*k)?, self.eval(a)?, self.eval(b)?);
                if e.size() > 128 {
                    return None;
                }
                self.regs[*r as usize] = Some(e)
            }
            Action::Assign(Some(r), 32, e, flags) if self.w == 64 => {
                if (*r == 4 && self.abi != 0) || (*r == 31 && self.abi == 0) {
                    return None;
                }
                match e {
                    RegIn(_) | K(_) | Bin(And, _, _) => {}
                    Bin(Xor, a, b) if a == b => {}
                    _ => return None,
                }
                self.regs[*r as usize] = Some(simplify(And, self.eval(e)?, K(mask(32)), 64));
                if *flags {
                    self.flags = None
                }
            }
            Action::Assign(d, w, e, flags) if *w == self.w => {
                let value = self.eval(e)?;
                if *flags {
                    self.flags = match e {
                        Shift(0..=2, _, k) if matches!(**k,K(n) if n%u64::from(self.w)!=0) => {
                            Some((K(0), value.clone()))
                        }
                        Bin(Mul, _, _) | Shift(..) => None,
                        Bin(Add, a, b) => {
                            Some((binary(Add, self.eval(a)?, self.eval(b)?), value.clone()))
                        }
                        Bin(Sub, a, b) if a != b => {
                            Some((binary(Sub, self.eval(a)?, self.eval(b)?), value.clone()))
                        }
                        _ => Some((K(0), value.clone())),
                    };
                }
                if let Some(r) = d {
                    if (*r == 4 && self.abi != 0) || (*r == 31 && self.abi == 0) {
                        return None;
                    }
                    self.regs[*r as usize] = Some(value)
                }
            }
            _ => return None,
        }
        Some(())
    }
}

// The variables at a loop header are values before one iteration. Expanding
// once captures copies and parallel assignments without a source-name guess.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Loop {
    id: u64,
    count: E,
    stride: u64,
    vars: Vec<u8>,
    init: Vec<E>,
    step: Vec<E>,
    down: bool,
    guard: Option<u8>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum Tree {
    Exit(E),
    If(Test, Box<Tree>, Box<Tree>),
    Repeat(Loop, Box<Tree>),
}
use Tree::*;
fn set_of(v: &E) -> BTreeSet<u8> {
    let mut out = BTreeSet::new();
    v.leaves(&mut |x| {
        if let RegIn(r) = x {
            out.insert(*r);
        }
    });
    out
}
fn loop_body(g: &Graph, pc: u64, last: u64, s: &mut State) -> Option<Loop> {
    let mut t = State::new(s.abi, s.w);
    t.regs = std::array::from_fn(|i| Some(RegIn(i as u8)));
    let mut at = pc;
    let mut written = BTreeSet::new();
    let mut counter = None;
    let mut compared_result = None;
    let mut required = Vec::new();
    while at <= last {
        let i = g.map.get(&at)?;
        if matches!(i.action, Action::Push(_) | Action::Pop(_)) {
            return None;
        }
        if let Action::Divide(r, _) | Action::Quotient(_, _, _, r) = i.action {
            required.push(t.get(r)?)
        }
        t.run(i)?;
        for r in &i.written {
            written.insert(*r);
        }
        if at == last {
            let Flow::Branch(ref c, target) = i.flow else {
                return None;
            };
            if target != pc {
                return None;
            }
            let compared = if let Action::Zero(r, _, false) = i.action {
                t.get(r)?
            } else if condition(c) == Some(5) {
                t.flags.as_ref()?.1.clone()
            } else {
                return None;
            };
            compared_result = Some(compared.clone());
            for &r in &written {
                let Some(Bin(op, x, k)) = t.get(r) else {
                    continue;
                };
                if *x != RegIn(r) {
                    continue;
                }
                let K(stride) = *k else { continue };
                if stride == 0 || stride > 16 {
                    continue;
                }
                if op == Sub && compared == t.get(r)? {
                    counter = Some((r, s.get(r)?, stride, true));
                    break;
                }
                if op == Add && stride == 1 && s.get(r)? == K(0) {
                    let Bin(Sub, a, b) = &compared else { continue };
                    let bound = if **a == t.get(r)? {
                        b
                    } else if **b == t.get(r)? {
                        a
                    } else {
                        continue;
                    };
                    if !set_of(bound).is_disjoint(&written) {
                        continue;
                    }
                    counter = Some((r, s.eval(bound)?, 1, false));
                    break;
                }
            }
        } else if !matches!(i.flow, Flow::Next) {
            return None;
        }
        at = i.next;
    }
    let mut guard = None;
    if counter.is_none() {
        let compared = compared_result?;
        let &r = written.iter().find(|r| {
            t.regs[**r as usize].as_ref() == Some(&compared)
                && s.get(**r).is_some()
                && set_of(&compared).contains(*r)
        })?;
        guard = Some(r);
        counter = Some((255, s.get(r)?, 1, false));
    }
    let (ctr, count, stride, down) = counter?;
    for rhs in required {
        if rhs != RegIn(guard?) {
            return None;
        }
    }
    let mut carry = BTreeSet::new();
    for &r in &written {
        if r == ctr {
            continue;
        }
        for v in set_of(&t.get(r)?) {
            if written.contains(&v) && v != ctr {
                carry.insert(v);
            }
        }
    }
    if carry.is_empty() || carry.len() > 6 {
        return None;
    }
    let mut vars = Vec::new();
    let mut init = Vec::new();
    let mut step = Vec::new();
    for &r in &carry {
        vars.push(r);
        init.push(s.get(r)?);
        let expr = t.get(r)?.map(
            &|v| match v {
                RegIn(k) if *k == ctr => Some(Index),
                RegIn(k) if carry.contains(k) => Some(Local(pc, *k)),
                RegIn(k) => s.get(*k),
                Stack(_) => None,
                _ => Some(v.clone()),
            },
            s.w,
        )?;
        step.push(expr)
    }
    // A final copy of a carried expression aliases that updated value.
    // Unknown live-out temporaries stay undefined. A use forces fallback.
    for &r in &written {
        s.regs[r as usize] = if r == ctr {
            Some(if down { K(0) } else { count.clone() })
        } else if carry.contains(&r) {
            Some(Local(pc, r))
        } else {
            vars.iter()
                .find(|&&k| t.regs[k as usize] == t.regs[r as usize])
                .map(|&k| Local(pc, k))
        };
    }
    s.flags = None;
    Some(Loop {
        id: pc,
        count,
        stride,
        vars,
        init,
        step,
        down,
        guard,
    })
}
struct Walk<'a> {
    g: &'a Graph,
    loops: BTreeMap<u64, u64>,
    fuel: usize,
}
impl Walk<'_> {
    fn trace(&mut self, mut pc: u64, mut s: State, depth: usize) -> Option<Tree> {
        if depth > 9 {
            return None;
        }
        loop {
            self.fuel = self.fuel.checked_sub(1)?;
            if let Some(&last) = self.loops.get(&pc) {
                let l = loop_body(self.g, pc, last, &mut s)?;
                let rest = self.trace(self.g.map.get(&last)?.next, s, depth + 1)?;
                return Some(Repeat(l, Box::new(rest)));
            }
            let ins = self.g.map.get(&pc)?;
            if matches!(ins.action, Action::Divide(..) | Action::Quotient(..)) {
                return None;
            }
            s.run(ins)?;
            match &ins.flow {
                Flow::Next => pc = ins.next,
                Flow::Jump(t) if *t > pc => pc = *t,
                Flow::Return if s.stack.is_empty() => return Some(Exit(s.get(0)?)),
                Flow::Branch(c, t) if *t > pc => {
                    let test = s.branch(ins, c)?;
                    let y = self.trace(*t, s.clone(), depth + 1)?;
                    let n = self.trace(ins.next, s, depth + 1)?;
                    if let (Exit(a), Exit(b)) = (&y, &n) {
                        let e = pick(test, a.clone(), b.clone());
                        return (e.size() <= 128).then_some(Exit(e));
                    }
                    return Some(If(test, Box::new(y), Box::new(n)));
                }
                _ => return None,
            }
        }
    }
}
fn zero_guard<'a>(test: &Test, y: &'a Tree, n: &'a Tree) -> Option<(&'a Tree, &'a Tree)> {
    if test.b != K(0) {
        return None;
    }
    match test.op {
        "==" => Some((y, n)),
        "!=" => Some((n, y)),
        _ => None,
    }
}
fn result_index(l: &Loop, out: &Tree) -> Option<usize> {
    let Exit(Local(id, k)) = out else { return None };
    if *id != l.id {
        return None;
    }
    l.vars.iter().position(|v| v == k)
}
impl Loop {
    fn apply(&self, expr: &E, args: &[E], w: u8) -> Option<E> {
        expr.map(
            &|x| match x {
                Local(id, v) if *id == self.id => {
                    args.get(self.vars.iter().position(|k| k == v)?).cloned()
                }
                Index | Local(..) => None,
                _ => Some(x.clone()),
            },
            w,
        )
    }
}
// Merge a bulk loop and a scalar tail only when their boundaries partition
// exactly the same count and composition proves the same state transition.
fn reunroll(test: &Test, y: &Tree, n: &Tree, w: u8) -> Option<Tree> {
    let K(k) = test.b else { return None };
    if test.signed || !matches!(k, 2 | 4 | 8 | 16) {
        return None;
    }
    let (bulk, small) = match test.op {
        ">=" => (y, n),
        "<" => (n, y),
        _ => return None,
    };
    let Repeat(big, tail) = bulk else { return None };
    // The short path can rejoin the general remainder check. The outer
    // guard proves 0 < n < k here, so n & (k-1) cannot be zero.
    let small = match small {
        If(z, a, b) if z.a == simplify(And, test.a.clone(), K(k - 1), w) =>
            zero_guard(z, a, b)?.1,
        other => other,
    };
    let Repeat(one, end) = small else { return None };
    if big.stride != k
        || one.stride != 1
        || !big.down
        || !one.down
        || big.vars.len() != one.vars.len()
    {
        return None;
    }
    let split = |m| simplify(And, test.a.clone(), K(m), w);
    if big.count != split(mask(w) & !(k - 1)) || one.count != split(k - 1) {
        return None;
    }
    let If(z, a, b) = tail.as_ref() else {
        return None;
    };
    if z.a != one.count {
        return None;
    }
    let (done, remain) = zero_guard(z, a, b)?;
    let Repeat(rem, ret) = remain else {
        return None;
    };
    if ret != end
        || rem.step != one.step
        || rem.vars != one.vars
        || rem.id != one.id
        || rem.count != one.count
    {
        return None;
    }
    let mut indices = Vec::new();
    for (i, v) in rem.init.iter().enumerate() {
        let j = result_index(big, &Exit(v.clone()))?;
        if indices.contains(&j) || big.init[j] != one.init[i] {
            return None;
        }
        indices.push(j);
    }
    if result_index(big, done)? != indices[result_index(one, end)?] {
        return None;
    }
    let mut values = rem.init.clone();
    for _ in 0..k {
        values = one
            .step
            .iter()
            .map(|e| one.apply(e, &values, w))
            .collect::<Option<_>>()?;
    }
    for (i, v) in values.iter().enumerate() {
        if v != &big.step[indices[i]] {
            return None;
        }
    }
    let mut merged = one.clone();
    merged.count = test.a.clone();
    Some(Repeat(merged, end.clone()))
}
fn normalize(tree: Tree, w: u8) -> Option<Tree> {
    if matches!(tree, Exit(_)) {
        return Some(tree);
    }
    let If(z, t, f) = tree else { return None };
    let (zero, hot) = zero_guard(&z, &t, &f)?;
    let Exit(base) = zero else { return None };
    let single = if let If(c, y, n) = hot {
        if c.a != z.a || !matches!(z.a, Arg(_)) { return None; }
        reunroll(c, y, n, w)?
    } else {
        hot.clone()
    };
    let Repeat(l, after) = &single else {
        return None;
    };
    if l.stride != 1 || l.count != z.a || !matches!(z.a, Arg(_)) {
        return None;
    }
    let Exit(e) = after.as_ref() else { return None };
    let at_zero = l.apply(e, &l.init, w)?;
    let subst = |v: &E| {
        if v == &z.a {
            Some(K(0))
        } else {
            Some(v.clone())
        }
    };
    if at_zero.map(&subst, w)? != base.map(&subst, w)? {
        return None;
    }
    Some(single)
}

struct Printer {
    w: u8,
    labels: BTreeMap<E, String>,
    used: BTreeSet<u8>,
}
impl Printer {
    fn arg(&self, n: u8) -> String {
        self.labels
            .get(&Arg(n))
            .cloned()
            .unwrap_or_else(|| ["x", "y", "z", "p", "q", "r", "s", "t"][n as usize].into())
    }
    fn value(&mut self, v: &E, atom: bool) -> Option<String> {
        if let Some(label) = self.labels.get(v) {
            if let Arg(k) = v {
                self.used.insert(*k);
            }
            return Some(label.clone());
        }
        let mut group = false;
        let s = match v {
            Arg(k) => {
                self.used.insert(*k);
                self.arg(*k)
            }
            Local(..) | Index => self.labels.get(v)?.clone(),
            K(k) => format!("{k}u{}", self.w),
            Div(a, b, rem) => {
                group = true;
                format!(
                    "{} {} {}",
                    self.value(a, true)?,
                    if *rem { "%" } else { "/" },
                    self.value(b, true)?
                )
            }
            Bin(op, a, b) => {
                let mut lhs = self.value(a, true)?;
                let mut rhs = if let K(n) = **b {
                    if matches!(op, Add | Sub | Mul) {
                        n.to_string()
                    } else {
                        self.value(b, true)?
                    }
                } else {
                    self.value(b, matches!(op, And | Or | Xor))?
                };
                if matches!(op, Add | Or | And | Xor | Mul)
                    && matches!(**a, Local(..))
                    && matches!(**b, Local(..))
                    && rhs < lhs
                {
                    std::mem::swap(&mut lhs, &mut rhs)
                }
                match op {
                    Add => format!("{lhs}.wrapping_add({rhs})"),
                    Sub if **a == K(0) => format!("{}.wrapping_neg()", self.value(b, true)?),
                    Sub => format!("{lhs}.wrapping_sub({rhs})"),
                    Mul => format!("{lhs}.wrapping_mul({rhs})"),
                    And | Or | Xor => {
                        group = true;
                        let sym = match op {
                            And => "&",
                            Or => "|",
                            _ => "^",
                        };
                        format!("{lhs} {sym} {rhs}")
                    }
                    _ => return None,
                }
            }
            Shift(h, x, k) => {
                let m = [
                    "wrapping_shl",
                    "wrapping_shr",
                    "",
                    "rotate_right",
                    "rotate_left",
                ]
                .get(*h as usize)?;
                if m.is_empty() {
                    return None;
                }
                let count = if let K(k) = **k {
                    k.to_string()
                } else if self.w == 32 {
                    self.value(k, false)?
                } else {
                    format!("{} as u32", self.value(k, true)?)
                };
                format!("{}.{m}({count})", self.value(x, true)?)
            }
            Unary("saturate", a) => {
                let Bin(Add, x, y) = a.as_ref() else {
                    return None;
                };
                format!(
                    "{}.saturating_add({})",
                    self.value(x, true)?,
                    self.value(y, false)?
                )
            }
            Unary("unsigned_abs", a) => {
                format!("({} as i{}).unsigned_abs()", self.value(a, true)?, self.w)
            }
            Unary(op, a) => {
                if *op == "leading_zeros" {
                    if let Unary("reverse_bits", v) = a.as_ref() {
                        if self.w == 32 {
                            return Some(format!("{}.trailing_zeros()", self.value(v, true)?));
                        }
                    }
                }
                let v = self.value(a, true)?;
                if *op == "leading_zeros" && self.w == 64 {
                    group = true;
                    format!("{v}.{op}() as u64")
                } else {
                    format!("{v}.{op}()")
                }
            }
            Pick(t, a, b) => {
                let left = self.value(&t.a, true)?;
                let right = self.value(&t.b, true)?;
                let direct = t.a == **a && t.b == **b;
                let reversed = t.b == **a && t.a == **b;
                if !t.signed && (direct || reversed) && !matches!(t.op, "==" | "!=") {
                    let min = matches!(t.op, "<" | "<=") == direct;
                    format!("{left}.{}({right})", if min { "min" } else { "max" })
                } else {
                    let cmp = if t.signed {
                        format!("({left} as i{}) {} ({right} as i{})", self.w, t.op, self.w)
                    } else {
                        format!("{left} {} {right}", t.op)
                    };
                    group = true;
                    format!(
                        "if {cmp} {{ {} }} else {{ {} }}",
                        self.value(a, false)?,
                        self.value(b, false)?
                    )
                }
            }
            _ => return None,
        };
        Some(if group && atom { format!("({s})") } else { s })
    }
    fn body(&mut self, tree: &Tree) -> Option<String> {
        match tree {
            Exit(e) => {
                if let Some(text) = typed::decision(self, e) {
                    return Some(text);
                }
                // Repeated nontrivial subexpressions become local bindings.
                let mut counts = BTreeMap::new();
                fn count(e: &E, m: &mut BTreeMap<E, usize>) {
                    if e.size() < 3 {
                        return;
                    }
                    let n = m.entry(e.clone()).or_default();
                    *n += 1;
                    if *n > 1 {
                        return;
                    }
                    match e {
                        Bin(_, a, b) | Shift(_, a, b) => {
                            count(a, m);
                            count(b, m)
                        }
                        Unary(_, a) => count(a, m),
                        Pick(t, a, b) => {
                            count(&t.a, m);
                            count(&t.b, m);
                            count(a, m);
                            count(b, m)
                        }
                        _ => {}
                    }
                }
                if self.w == 32 {
                    for i in 0..8 {
                        if *e == popcount32(Arg(i)) {
                            return Some(format!("{}.count_ones()", self.value(&Arg(i), true)?));
                        }
                    }
                }
                count(e, &mut counts);
                let mut repeats = counts
                    .into_iter()
                    .filter(|(_, count)| *count > 1)
                    .map(|(e, _)| e)
                    .collect::<Vec<_>>();
                repeats.sort_by_key(E::size);
                let mut code = String::new();
                for (i, key) in repeats.into_iter().enumerate() {
                    if self.labels.contains_key(&key) {
                        continue;
                    }
                    let expr = self.value(&key, false)?;
                    if expr.len() < 12 {
                        continue;
                    }
                    let name = if i == 0 {
                        "value".into()
                    } else {
                        format!("value{}", i + 1)
                    };
                    write!(code, "let {name} = {expr};\n    ").ok()?;
                    self.labels.insert(key, name);
                }
                code.push_str(&self.value(e, false)?);
                Some(code)
            }
            Repeat(l, after) => {
                let Exit(ret) = after.as_ref() else {
                    return None;
                };
                let Arg(cnt) = l.count else { return None };
                if l.guard.is_none() {
                    self.labels.insert(Arg(cnt), "n".into());
                }
                let count = self.value(&l.count, false)?;
                let mut first: Vec<usize> = (0..l.vars.len()).collect();
                if let Some(i) = result_index(l, after) {
                    first.swap(0, i)
                }
                let mut names = Vec::new();
                let mut has_index = false;
                for (i, &pos) in first.iter().enumerate() {
                    let nm = if first.len() == 1 {
                        "value"
                    } else {
                        ["a", "b", "c", "d", "e", "f"][i]
                    };
                    names.push(nm);
                    self.labels.insert(Local(l.id, l.vars[pos]), nm.to_owned());
                    l.step[pos].leaves(&mut |v| {
                        if *v == Index {
                            has_index = true
                        }
                    });
                }
                self.labels.insert(Index, "i".into());
                let initial = first
                    .iter()
                    .map(|&i| self.value(&l.init[i], false))
                    .collect::<Option<Vec<_>>>()?;
                let step = first
                    .iter()
                    .map(|&i| self.value(&l.step[i], false))
                    .collect::<Option<Vec<_>>>()?;
                let tuple = |v: Vec<String>| {
                    if v.len() == 1 {
                        v[0].clone()
                    } else {
                        format!("({})", v.join(", "))
                    }
                };
                let decl = tuple(names.iter().map(|s| format!("mut {s}")).collect());
                let lhs = tuple(names.iter().map(|s| s.to_string()).collect());
                let range = if has_index && l.down {
                    format!("i in (1..={count}).rev()")
                } else {
                    format!("{} in 0..{count}", if has_index { "i" } else { "_" })
                };
                let control = if let Some(r) = l.guard {
                    format!("while {} != 0", self.value(&Local(l.id, r), true)?)
                } else {
                    format!("for {range}")
                };
                Some(format!(
                    "let {decl} = {};\n    {control} {{\n        {lhs} = {};\n    }}\n    {}",
                    tuple(initial),
                    tuple(step),
                    self.value(ret, false)?
                ))
            }
            If(t,y,n) => {
                let left=self.value(&t.a,true)?;
                let right=self.value(&t.b,true)?;
                let test=if t.signed {format!("({left} as i{}) {} ({right} as i{})",self.w,t.op,self.w)}else{format!("{left} {} {right}",t.op)};
                let saved=self.labels.clone();
                let yes=self.body(y)?;
                self.labels=saved.clone();
                let no=self.body(n)?;
                self.labels=saved;
                let indent=|s:&str|s.replace('\n',"\n    ");
                if matches!(**y,Exit(_)) && !yes.contains('\n'){
                    Some(format!("if {test} {{ return {yes}; }}\n    {no}"))
                }else{
                    Some(format!("if {test} {{\n        {}\n    }} else {{\n        {}\n    }}",indent(&yes),indent(&no)))
                }
            },
        }
    }
}
pub(super) fn recover(g: &Graph, abi: u8) -> Option<String> {
    if g.map.len() > 256 {
        return None;
    }
    if g.map
        .values()
        .any(|i| matches!(i.action, Action::Access { .. }))
    {
        return slice_op(g, abi);
    }
    let mut loops = BTreeMap::new();
    let mut width = None;
    for (&addr, i) in &g.map {
        if let Flow::Branch(_, target) = i.flow {
            if target < addr && loops.insert(target, addr).is_some() {
                return None;
            }
        }
        let w = match &i.action {
            Action::Divide(_, w)
            | Action::Quotient(_, w, ..)
            | Action::Assign(_, w, ..)
            | Action::Choose(_, w, ..)
            | Action::Zero(_, w, _) => *w,
            Action::Unknown => return None,
            _ => continue,
        };
        if !matches!(w, 32 | 64) {
            return None;
        }
        width = Some(w.max(width.unwrap_or(0)));
    }
    let w = width?;
    let mut walk = Walk {
        g,
        loops,
        fuel: 512,
    };
    // A guard outside a zero-trip loop can have an independent early
    // return. Normalize each arm under its own guard. Never turn an
    // unguarded do-while into a zero-trip loop.
    fn guarded(tree: Tree, w: u8) -> Option<Tree> {
        if let Some(t) = normalize(tree.clone(), w) {return Some(t)}
        let If(test, yes, no) = tree else {return None};
        Some(If(test, Box::new(guarded(*yes,w)?), Box::new(guarded(*no,w)?)))
    }
    let tree = guarded(walk.trace(g.start, State::new(abi, w), 0)?, w)?;
    render(tree, w)
}
// A parallel update can become two assignments when the second update
// depends only on the shifting input. Preserve simultaneous assignments
// for other recurrences, including Fibonacci.
fn shift_fold(tree: &Tree, w: u8) -> Option<String> {
    let Repeat(l, after) = tree else { return None };
    if l.vars.len() != 2 || l.step.len() != 2 || l.init.len() != 2 {
        return None;
    }
    let acc = result_index(l, after)?;
    let rem = 1usize.checked_sub(acc)?;
    if l.guard != Some(l.vars[rem]) || l.init[rem] != Arg(0) {
        return None;
    }
    let K(seed) = l.init[acc] else { return None };
    let Shift(1, x, k) = &l.step[rem] else {
        return None;
    };
    let K(amount) = **k else { return None };
    if amount == 0 || amount >= u64::from(w) || **x != Local(l.id, l.vars[rem]) {
        return None;
    }
    let mut p = Printer {
        w,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    };
    p.labels.insert(Local(l.id, l.vars[acc]), "acc".into());
    p.labels
        .insert(Local(l.id, l.vars[rem]), "remaining".into());
    let step = p.value(&l.step[acc], false)?;
    if !p.used.is_empty() || step.len() > 160 {
        return None;
    }
    Some(format!("(mut remaining: u{w}) -> u{w} {{\n    let mut acc = {seed}u{w};\n    while remaining != 0 {{\n        acc = {step};\n        remaining >>= {amount};\n    }}\n    acc\n}}\n"))
}
// A decision tree over a single unsigned argument can encode a clamp even
// when the compiler splits it around an unrelated middle threshold.
// In this closed grammar, every leaf is constant or the identity. The two
// endpoints of every comparison interval prove equality on the whole interval.
fn bounded_value(e: &E, w: u8) -> Option<String> {
    fn evaluate(v: &E, x: u64, points: &mut BTreeSet<u64>, max: u64) -> Option<u64> {
        match v {
            Arg(0) => Some(x),
            K(n) if *n <= max => Some(*n),
            Pick(t, y, n) if !t.signed && t.a == Arg(0) => {
                let K(k) = t.b else { return None };
                if k > max {
                    return None;
                }
                points.insert(k);
                let a = evaluate(y, x, points, max)?;
                let b = evaluate(n, x, points, max)?;
                let choose = match t.op {
                    "<" => x < k,
                    "<=" => x <= k,
                    ">" => x > k,
                    ">=" => x >= k,
                    "==" => x == k,
                    "!=" => x != k,
                    _ => return None,
                };
                Some(if choose { a } else { b })
            }
            _ => None,
        }
    }
    if !matches!(e, Pick(..)) {
        return None;
    }
    let mut points = BTreeSet::new();
    let max = mask(w);
    let lo = evaluate(e, 0, &mut points, max)?;
    let hi = evaluate(e, max, &mut points, max)?;
    if lo > hi || points.len() > 24 {
        return None;
    }
    points.extend([lo, hi, 0, max]);
    for cut in points.clone() {
        for x in [cut.saturating_sub(1), cut, cut.saturating_add(1).min(max)] {
            if evaluate(e, x, &mut points, max)? != x.clamp(lo, hi) {
                return None;
            }
        }
    }
    let body = if lo == hi {
        lo.to_string()
    } else if lo == 0 && hi == max {
        "x".into()
    } else if lo == 0 {
        format!("x.min({hi})")
    } else if hi == max {
        format!("x.max({lo})")
    } else {
        format!("x.clamp({lo}, {hi})")
    };
    let label = if lo == hi { "_x" } else { "x" };
    Some(format!("({label}: u{w}) -> u{w} {{\n    {body}\n}}\n"))
}
fn render(tree: Tree, w: u8) -> Option<String> {
    if let Some(code) = shift_fold(&tree, w) {
        return Some(code);
    }
    if let Exit(e) = &tree {
        if let Some(sig) = typed::scalar(e, w).or_else(|| bounded_value(e, w)) {
            return Some(sig);
        }
    }
    let mut printer = Printer {
        w,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    };
    let body = printer.body(&tree)?;
    if body.len() > 850 {
        return None;
    }
    let args = (0..printer.used.last().map_or(0, |x| x + 1))
        .map(|k| {
            let unused = if printer.used.contains(&k) { "" } else { "_" };
            format!("{unused}{}: u{w}", printer.arg(k))
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("({args}) -> u{w} {{\n    {body}\n}}\n"))
}

// Prove the full unsigned parallel bit-count identity, including all masks.
fn popcount32(x: E) -> E {
    let b = |op, a, b| simplify(op, a, b, 32);
    let shr = |a, n| shift(1, a, K(n));
    let p = b(Sub, x.clone(), b(And, shr(x, 1), K(0x55555555)));
    let q = b(
        Add,
        b(And, p.clone(), K(0x33333333)),
        b(And, shr(p, 2), K(0x33333333)),
    );
    let r = b(And, b(Add, q.clone(), shr(q, 4)), K(0x0f0f0f0f));
    shr(b(Mul, r, K(0x01010101)), 24)
}

// A bounded slice is justified only for the same base and the same scaled
// index throughout a straight-line operation. No guessed aliasing.
fn slice_op(g: &Graph, abi: u8) -> Option<String> {
    let ptr = if abi == 2 { 32 } else { 64 };
    let mut s = State::new(abi, ptr);
    let mut loaded = None;
    let mut stored = false;
    let mut pc = g.start;
    for _ in 0..32 {
        let i = g.map.get(&pc)?;
        match i.action {
            Action::Access {
                load,
                r,
                bits,
                base,
                index,
            } => {
                if !matches!(bits, 32 | 64) || r == 4 && abi != 0 || s.get(base)? != Arg(0) {
                    return None;
                }
                if let Some(ix) = index {
                    if s.get(ix)? != Arg(1) {
                        return None;
                    }
                }
                let indexed = index.is_some();
                if load {
                    if loaded.is_some() || stored {
                        return None;
                    }
                    loaded = Some((bits, indexed));
                    s.regs[r as usize] = Some(Local(0, 0));
                } else {
                    if stored
                        || loaded != Some((bits, indexed))
                        || s.get(r)? != Arg(if indexed { 2 } else { 1 })
                    {
                        return None;
                    }
                    stored = true;
                }
            }
            Action::Assign(Some(_), w, _, false) if w == ptr => {
                s.run(i)?;
            }
            Action::Nop | Action::Push(_) | Action::Pop(_) => s.run(i)?,
            _ => return None,
        }
        match i.flow {
            Flow::Next => pc = i.next,
            Flow::Return if s.stack.is_empty() && s.get(0)? == Local(0, 0) => {
                let (bits, indexed) = loaded?;
                let ix = if indexed { "index" } else { "0" };
                let param = if indexed { ", index: usize" } else { "" };
                return Some(if stored {
                    format!("(data: &mut [u{bits}]{param}, value: u{bits}) -> Option<u{bits}> {{\n    Some(std::mem::replace(data.get_mut({ix})?, value))\n}}\n")
                } else {
                    format!("(data: &[u{bits}]{param}) -> Option<u{bits}> {{\n    data.get({ix}).copied()\n}}\n")
                });
            }
            _ => return None,
        }
    }
    None
}

pub(super) fn stack_offset(addr: &str) -> Option<u64> {
    let s = strip(addr, "((", ") as u32 as u64)")?;
    if s == "s.r[4]" {
        Some(0)
    } else {
        n(strip(s, "(s.r[4]).wrapping_add(", ")")?)
    }
}
// A summary is an expression in incoming integer words. Only straight-line
// pure callees with balanced private save slots can be substituted.
fn summary(
    g: &Graph,
    abi: u8,
    known: &BTreeMap<u64, E>,
    mut calls: Option<&mut Calls>,
    mut branch: Option<(bool, &mut u64)>,
) -> Option<E> {
    if g.map.len() > 96 {
        return None;
    }
    let mut s = State::new(abi, 32);
    let mut saved = BTreeMap::new();
    let mut sp = 0i64;
    let mut args = vec![];
    let mut pushes = Vec::new();
    let mut dirty = BTreeSet::new();
    let nonvolatile = |r: u8| match abi {
        0 => (19..=30).contains(&r),
        1 => matches!(r, 3 | 5 | 12..=15),
        _ => matches!(r, 3 | 5 | 6 | 7),
    };
    let mut pc = g.start;
    for _ in 0..96 {
        let i = g.map.get(&pc)?;
        if let Some((base, bound)) = branch.as_mut() {
            match &i.flow {
                Flow::Jump(t) => {
                    pc = *t;
                    continue;
                }
                Flow::Branch(c, t) => {
                    if !matches!(i.action, Action::Nop | Action::Zero(..)) {
                        return None;
                    }
                    let test = s.branch(i, c)?;
                    if test.a != Arg(0) || test.signed { return None; }
                    let K(k) = test.b else { return None };
                    let (lo, taken) = match test.op {
                        "==" | "!=" if k == 0 => (1, test.op == "=="),
                        "<" | ">=" if k != 0 => (k, test.op == "<"),
                        "<=" | ">" if k < mask(32) => (k + 1, test.op == "<="),
                        _ => return None,
                    };
                    if **bound != 0 && **bound != lo { return None; }
                    **bound = lo;
                    pc = if taken == *base {
                        *t
                    } else {
                        i.next
                    };
                    continue;
                }
                _ => (),
            }
        }
        if let Flow::Call(t) = i.flow {
            if i.indirect.is_some() || !matches!(i.action, Action::Nop) {
                return None;
            }
            let e = if let Some(trace) = calls.as_deref_mut() {
                let (name, n) = trace.signatures.get(&t)?;
                let values = (0..*n)
                    .map(|k| match abi {
                        0 => s.get(k),
                        1 => s.get(*[7, 6, 2, 1, 8, 9].get(k as usize)?),
                        _ => args.get(k as usize).cloned().flatten(),
                    })
                    .collect::<Option<Vec<_>>>()?;
                if trace.sites.len() >= 24 {
                    return None;
                }
                trace.sites.push((pc, name.clone(), values));
                Local(pc, 0)
            } else {
                known.get(&t)?.map(
                    &|v| {
                        if let Arg(k) = *v {
                            match abi {
                                0 => s.get(k),
                                1 => s.get(*[7, 6, 2, 1, 8, 9].get(k as usize)?),
                                _ => args.get(k as usize).cloned().flatten(),
                            }
                        } else {
                            Some(v.clone())
                        }
                    },
                    32,
                )?
            };
            for r in 0..32 {
                if !nonvolatile(r) {
                    s.regs[r as usize] = None
                }
            }
            if abi == 0 {
                s.regs[30] = None;
                dirty.insert(30);
            }
            s.regs[0] = Some(e);
            s.flags = None;
            pc = i.next;
            continue;
        }
        if matches!(i.flow, Flow::Return) {
            if sp != 0
                || !args.is_empty()
                || !pushes.is_empty()
                || !saved.is_empty()
                || !dirty.is_empty()
            {
                return None;
            }
            return s.get(0);
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        match &i.action {
            Action::Save {
                load,
                offset,
                adjust,
                regs,
            } if abi == 0 => {
                let new = sp.checked_add(*adjust)?;
                if !(-4096..=0).contains(&new) || new % 16 != 0 {
                    return None;
                }
                for (idx, &r) in regs.iter().enumerate() {
                    if !nonvolatile(r) {
                        return None;
                    }
                    let a = sp + *offset + 8 * idx as i64;
                    if a < new.min(sp) || a >= 0 || a % 8 != 0 {
                        return None;
                    }
                    if *load {
                        if saved.remove(&a) != Some(r) {
                            return None;
                        }
                        s.regs[r as usize] = None;
                        dirty.remove(&r);
                    } else if dirty.contains(&r) || saved.insert(a, r).is_some() {
                        return None;
                    }
                }
                if saved.keys().any(|&a| a < new) {
                    return None;
                }
                sp = new;
            }
            Action::Assign(Some(29), 64, Bin(Add, x, y), false)
                if abi == 0 && **x == RegIn(31) && **y == K(0) =>
            {
                dirty.insert(29);
                s.regs[29] = None;
            }
            Action::Push(r) if abi != 0 && !nonvolatile(*r) && *r != 4 => {
                if args.len() >= 32 {
                    return None;
                }
                args.insert(0, s.get(*r));
                s.stack.push((4, None));
            }
            Action::Push(r)
                if abi != 0 && nonvolatile(*r) && args.is_empty() && !dirty.contains(r) =>
            {
                pushes.push(*r);
                s.stack.push((*r, None));
            }
            Action::Pop(r) if abi != 0 && args.is_empty() => {
                if pushes.pop() != Some(*r) {
                    return None;
                }
                s.stack.pop()?;
                dirty.remove(r);
                s.regs[*r as usize] = None;
            }
            Action::Assign(Some(4), 64, Bin(op, x, y), true) if abi == 1 && **x == RegIn(4) => {
                let K(n) = **y else { return None };
                if n > 256 || n % 8 != 0 {
                    return None;
                }
                let words = n as usize / 8;
                if *op == Sub && args.is_empty() {
                    args.resize(words, None);
                    s.stack.resize(pushes.len() + words, (4, None))
                } else if *op == Add && words == args.len() {
                    args.clear();
                    s.stack.truncate(pushes.len())
                } else {
                    return None;
                }
                s.flags = None;
            }
            Action::Assign(Some(4), 32, Bin(op, x, y), true) if abi == 2 && **x == RegIn(4) => {
                let K(bytes) = **y else { return None };
                if bytes > 256 || bytes % 4 != 0 {
                    return None;
                }
                let words = (bytes / 4) as usize;
                if *op == Sub && args.is_empty() {
                    args.resize(words, None);
                    s.stack.resize(pushes.len() + words, (4, None))
                } else if *op == Add && words == args.len() {
                    args.clear();
                    s.stack.truncate(pushes.len())
                } else {
                    return None;
                }
                s.flags = None;
            }
            Action::Slot(off, r) if abi == 2 && off % 4 == 0 => {
                *args.get_mut((*off / 4) as usize)? = Some(s.get(*r)?);
            }
            Action::Nop | Action::Assign(..) | Action::Choose(..) => {
                s.run(i)?;
                for &r in &i.written {
                    if nonvolatile(r) {
                        dirty.insert(r);
                    }
                }
            }
            _ => return None,
        }
        pc = i.next;
    }
    None
}
pub(super) fn inline_pure(graphs: &BTreeMap<u64, Graph>, abi: u8) -> BTreeMap<u64, String> {
    let mut known = BTreeMap::new();
    let mut out = BTreeMap::new();
    for pass in 0..5 {
        let last = known.len();
        for (&addr, g) in graphs {
            if known.contains_key(&addr) {
                continue;
            }
            let calls = g.map.values().any(|i| matches!(i.flow, Flow::Call(_)));
            if calls != (pass != 0) {
                continue;
            }
            if let Some(e) = summary(g, abi, &known, None, None) {
                if calls {
                    if let Some(code) = render(Exit(e.clone()), 32) {
                        out.insert(addr, code);
                    }
                }
                known.insert(addr, e);
            }
        }
        if known.len() == last {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    // Optimized Rust fixtures. They are anonymous and rebased, so recovery
    // must use the operations and control flow, never a symbol or address.
    const ARM:&str="60010034e9031f2a280080522a01080b00040071e103082ae903082ae8030a2a61ffff54e003012ac0035fd6e1031f2ae003012ac0035fd6";
    const X86:&str="57568b4c240c85c97426ba0100000031f6662e0f1f8400000000000f1f44000089f789d089d601d74989fa75f35e5fc331c05e5fc3";
    const AMD:&str="85ff741389f983e10783ff08730cba0100000031c0eb3231c0c383e7f8ba0100000031c06666662e0f1f84000000000001d001c201d001c201d001c201d001c283c7f875eb85c9741389c60f1f44000089d089f201c289c6ffc975f4c3";
    fn raw(a: &str, h: &str) -> BinaryInfo {
        let d = crate::machine::parse(h, false).unwrap();
        crate::machine::input(std::path::Path::new("bytes.raw"), Some(a), 0x824, Some(&d)).unwrap()
    }
    #[test]
    fn typed_countdown_matches_on_three_targets() {
        for (a, h) in [("aarch64", ARM), ("x86", X86), ("x86_64", AMD)] {
            let b = raw(a, h);
            let plan = Plan::build(&b, None);
            let s = clean(&plan, &b.funcs[0]).unwrap();
            assert!(s.contains("raw_entry(n: u32) -> u32"));
            assert!(s.contains("(a, b) = (b, a.wrapping_add(b))"));
            assert_eq!(s.lines().count(), 7);
        }
    }
    #[test]
    fn changed_bulk_step_must_not_fold() {
        let b = raw("x86_64", &AMD.replacen("01d001c2", "29d001c2", 1));
        assert!(Plan::build(&b, None).units[&0x824].pretty.is_none());
    }
    #[test]
    fn different_zero_path_is_respected() {
        let b = raw("aarch64", &ARM.replace("e1031f2a", "61008052"));
        assert!(Plan::build(&b, None).units[&0x824].pretty.is_none());
    }
    #[test]
    fn fallback_can_still_be_requested() {
        let b = raw("aarch64", ARM);
        let source = select_mode(&b, "0x824", false, false).unwrap();
        assert_eq!(
            source.trim(),
            recover_mode(&b, false, true).unwrap().source.trim()
        );
        assert!(!source.contains("Cpu"));
        assert!(select_mode(&b, "raw_entry", true, false)
            .unwrap()
            .contains("struct Cpu"));
    }
    #[test]
    fn partial_path_is_never_silently_removed() {
        let b = raw("x86_64", "85ff74020f0bb82a000000c3");
        assert!(select_mode(&b, "raw_entry", false, true).is_err());
        let src = select_mode(&b, "raw_entry", false, false).unwrap();
        assert!(src.contains("PARTIAL"));
    }
    #[test]
    fn read_and_replace_must_use_identical_addresses() {
        let good = raw("x86_64", "8b04b78914b7c3");
        let bad = raw("x86_64", "8b04b7891497c3");
        assert!(Plan::build(&good, None).units[&0x824]
            .pretty
            .as_ref()
            .unwrap()
            .contains("get_mut"));
        assert!(Plan::build(&bad, None).units[&0x824].pretty.is_none());
    }
    #[test]
    fn one_pure_callee() {
        let mut b = raw("x86_64", "e801000000c389f801f0c3");
        b.funcs[0].size = 6;
        b.funcs.push(Function {
            name: "helper".into(),
            address: 0x82a,
            offset: 6,
            size: 5,
        });
        let src = select_mode(&b, "raw_entry", false, true).unwrap();
        assert!(src.contains("wrapping_add"));
        assert!(!src.contains("__epx"));
    }
}

// Acyclic, fixed-width direct calls can use real Rust signatures. Expand a
// single small callee, but keep larger expressions and repeated calls named.
struct Calls<'a> {
    signatures: &'a BTreeMap<u64, (String, u8)>,
    sites: Vec<(u64, String, Vec<E>)>,
}
fn named(g: &Graph, abi: u8, sig: &BTreeMap<u64, (String, u8)>) -> Option<String> {
    let mut calls = Calls {
        signatures: sig,
        sites: vec![],
    };
    let result = summary(g, abi, &BTreeMap::new(), Some(&mut calls), None)?;
    if calls.sites.is_empty() {
        return None;
    }
    let mut p = Printer {
        w: 32,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    };
    let mut counts = BTreeMap::new();
    let mut count = |v: &E| {
        if let Local(addr, _) = v {
            *counts.entry(*addr).or_insert(0usize) += 1
        }
    };
    result.leaves(&mut count);
    for (_, _, args) in &calls.sites {
        for arg in args {
            arg.leaves(&mut count)
        }
    }
    let mut body = String::new();
    for (j, (pc, name, values)) in calls.sites.iter().enumerate() {
        let args = values
            .iter()
            .map(|x| p.value(x, false))
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        let qualifier = if matches!(name.as_str(), "x" | "y" | "z" | "p" | "q" | "r" | "s" | "t")
            || name.starts_with("value")
        {
            "self::"
        } else {
            ""
        };
        let mut call = format!("{qualifier}{name}({args})");
        if call.len() > 1024 {
            return None;
        }
        if counts.get(pc) != Some(&1) || call.len() > 62 {
            let label = if j == 0 {
                "value".into()
            } else {
                format!("value{}", j + 1)
            };
            if !counts.contains_key(pc) {
                return None;
            }
            writeln!(body, "    let {label} = {call};").ok()?;
            call = label
        }
        p.labels.insert(Local(*pc, 0), call);
    }
    let tail = p.value(&result, false)?;
    let args = (0..p.used.last().map_or(0, |x| x + 1))
        .map(|k| {
            let unused = if p.used.contains(&k) { "" } else { "_" };
            format!("{unused}{}: u32", p.arg(k))
        })
        .collect::<Vec<_>>()
        .join(", ");
    if body.len() + tail.len() > 2048 {
        return None;
    }
    Some(format!("({args}) -> u32 {{\n{body}    {tail}\n}}\n"))
}
fn arity(u: &Unit) -> Option<u8> {
    if u.guard.is_some() {
        return None;
    }
    let head = u
        .pretty
        .as_ref()?
        .lines()
        .next()?
        .strip_prefix('(')?
        .strip_suffix(") -> u32 {")?;
    if head.is_empty() {
        return Some(0);
    }
    let mut n = 0;
    for arg in head.split(", ") {
        if !arg.ends_with(": u32") || n >= 8 {
            return None;
        }
        n += 1
    }
    Some(n)
}
pub(super) fn connect(
    b: &BinaryInfo,
    units: &mut BTreeMap<u64, Unit>,
    graphs: &BTreeMap<u64, Graph>,
    abi: u8,
) {
    let mut counts = BTreeMap::new();
    let mut names = BTreeMap::new();
    for f in &b.funcs {
        let name = ident(f);
        *counts.entry(name.clone()).or_insert(0usize) += 1;
        names.insert(f.address, name);
    }
    let mut known = BTreeMap::new();
    let mut todo = vec![];
    for (&addr, u) in units.iter() {
        let name = &names[&addr];
        if counts[name] != 1 || u.guard.is_some() || name == "main" {
            continue;
        }
        if let Some(n) = arity(u) {
            known.insert(addr, (name.clone(), n));
        }
        if !u.calls.is_empty()
            && graphs[&addr].map.len() <= 96
            && (u.pretty.is_none() || u.pretty.as_ref().is_some_and(|s| s.len() > 150))
        {
            todo.push(addr)
        }
    }
    for _ in 0..8 {
        let old = todo.len();
        todo.retain(|a| {
            if !units[a].calls.iter().all(|t| known.contains_key(t)) {
                return true;
            }
            if let Some(code) = named(&graphs[a], abi, &known) {
                let u = units.get_mut(a).unwrap();
                u.pretty = Some(code);
                u.linked = true;
                if let Some(n) = arity(u) {
                    known.insert(*a, (names[a].clone(), n));
                }
            }
            false
        });
        if old == todo.len() {
            break;
        }
    }
}
