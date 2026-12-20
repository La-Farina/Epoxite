//! Bounded forward dataflow for acyclic scalar, stack and slice functions.
//! Each successor receives its own value environment and proven length bound.
use super::*;

const LEN: E = Local(1, 0);
const PTR: E = Local(1, 1);
const AT: E = Local(1, 2);
const FRAME: E = Local(1, 3);
fn inv(op: &str) -> Option<&'static str> {
    Some(match op {
        "==" => "!=",
        "!=" => "==",
        "<" => ">=",
        ">=" => "<",
        ">" => "<=",
        "<=" => ">",
        _ => return None,
    })
}
fn flip(t: &Test) -> Option<Test> {
    Some(Test {
        op: inv(t.op)?,
        ..t.clone()
    })
}
fn cut(e: &E) -> Option<(u8, u64)> {
    if let Local(n @ 2..=5, off) = e {
        return Some((*off, n - 1));
    }
    None
}
fn check_width(v: &E) -> Option<u64> {
    match v {
        K(k) => Some(*k),
        Bin(Xor, l, r) | Bin(Or, l, r) => Some(check_width(l)? | check_width(r)?),
        _ => Some(mask((cut(v)?.1 * 8) as u8)),
    }
}
fn bytes_equal(v: &E, bytes: &mut BTreeMap<u8, u8>) -> Option<()> {
    if let Bin(Or, l, r) = v {
        bytes_equal(l, bytes)?;
        return bytes_equal(r, bytes);
    }
    let Bin(Xor, l, r) = v else { return None };
    let K(k) = **r else { return None };
    let (off, n) = cut(l)?;
    if k > mask(n as u8 * 8) {
        return None;
    }
    for j in 0..n as u8 {
        let b = (k >> (8 * j)) as u8;
        if bytes.insert(off.checked_add(j)?, b).is_some_and(|x| x != b) {
            return None;
        }
    }
    Some(())
}
pub(super) fn literal(v: &[u8]) -> String {
    let mut s = String::from("b\"");
    for &b in v {
        for ch in std::ascii::escape_default(b) {
            s.push(ch as char)
        }
    }
    s.push('"');
    s
}
#[derive(Clone)]
struct Env {
    s: State,
    sp: i64,
    slots: BTreeMap<i64, E>,
    saves: Vec<(i64, Option<E>)>,
    min: u64,
    has_index: bool,
    second: bool,
    tag: bool,
    width: u8,
    paired: Option<Test>,
}
impl Env {
    fn new(abi: u8) -> Self {
        Self {
            s: State::new(abi, 32),
            sp: 0,
            slots: BTreeMap::new(),
            saves: vec![],
            min: 0,
            has_index: false,
            second: false,
            tag: false,
            width: 32,
            paired: None,
        }
    }
    fn other(&self) -> u8 {
        if self.s.abi == 0 {
            1
        } else {
            2
        }
    }
    fn set(&mut self, r: u8, e: E) -> Option<()> {
        if e.size() > 128 || r == if self.s.abi == 0 { 31 } else { 4 } {
            return None;
        }
        if r == self.other() {
            self.second = true
        }
        if r == 0 {
            self.tag = false
        }
        self.s.regs[r as usize] = Some(e);
        Some(())
    }
    fn bound(&mut self, t: &Test) {
        if t.signed {
            return;
        }
        if t.a == Arg(2) && t.b == Arg(1) && t.op == "<" {
            self.has_index = true
        }
        if !matches!(t.a, Arg(1) | LEN) {
            return;
        }
        let K(n) = t.b else { return };
        match t.op {
            ">=" => self.min = self.min.max(n),
            ">" => self.min = self.min.max(n.saturating_add(1)),
            "==" => self.min = self.min.max(n),
            "!=" if self.min == n => self.min = n.saturating_add(1),
            _ => (),
        }
    }
    fn stack(&self, k: i64) -> Option<E> {
        if k < 0 {
            self.slots.get(&k).cloned()
        } else if self.s.abi == 2 && (4..=32).contains(&k) && k % 4 == 0 {
            Some(Arg((k / 4 - 1) as u8))
        } else {
            None
        }
    }
    fn cmp(&mut self, x: E, y: E, bits: u8) {
        self.width = bits;
        self.s.flags = Some((binary(Sub, x.clone(), y.clone()), simplify(Sub, x, y, bits)));
    }
    fn cmp_test(&self, k: u8) -> Option<Test> {
        // CMN/ADDS x, #c produces carry exactly when x >= 2^32 - c.
        // On AArch64 LO means no carry. Ignore signed and unrelated flags.
        if self.s.abi == 0 && self.width == 32 && matches!(k, 2 | 3) {
            if let Some((Bin(Add, x, c), _)) = &self.s.flags {
                let K(n @ 1..=0xffff_ffff) = **c else { return None };
                return Some(Test {
                    a: (**x).clone(),
                    b: K((1u64 << 32) - n),
                    op: if k == 2 { "<" } else { ">=" },
                    signed: false,
                });
            }
        }
        let t = self.s.test(k)?;
        if self.width != 32 && t.signed && cut(&t.a).is_none() {
            return None;
        }
        Some(t)
    }
}
#[derive(Debug, PartialEq)]
enum Ret {
    Num(E),
    Bool(Test, Option<Test>),
    Pair(Test, E),
    Choose(Test, Box<Ret>, Box<Ret>),
    Flag(bool, Option<E>),
}
struct Pass<'a> {
    g: &'a Graph,
    sig: &'a BTreeMap<u64, (String, u8)>,
    p: Printer,
    helpers: BTreeSet<u64>,
    fuel: usize,
    slice: bool,
    vector: bool,
    indexed: bool,
    element: u8,
    partial_byte: bool,
    stack: bool,
    calls: usize,
}
impl Pass<'_> {
    fn read_data(&mut self, s: &Env, base: E, off: i64, bits: u8) -> Option<E> {
        let word = if s.s.abi == 2 { 4 } else { 8 };
        if self.vector && base == Arg(0) && bits == word * 8 {
            return match off {
                n if n == i64::from(word) => Some(PTR),
                n if n == i64::from(word) * 2 => Some(LEN),
                _ => None,
            };
        }
        if base != if self.vector { PTR } else { Arg(0) }
            || !matches!(bits, 8 | 16 | 32)
            || !(0..=240).contains(&off)
            || off as u64 + u64::from(bits / 8) > s.min
        {
            return None;
        }
        self.slice = true;
        let key = Local(1 + u64::from(bits / 8), off as u8);
        let load = if bits == 8 {
            format!("u32::from(data[{off}])")
        } else {
            let vals = (off..off + i64::from(bits / 8))
                .map(|k| format!("data[{k}]"))
                .collect::<Vec<_>>()
                .join(", ");
            let v = format!("u{bits}::from_le_bytes([{vals}])");
            if bits == 16 {
                format!("u32::from({v})")
            } else {
                v
            }
        };
        self.p.labels.insert(key.clone(), load);
        Some(key)
    }
    fn step(&mut self, s: &mut Env, i: &Inst) -> Option<()> {
        let abi = s.s.abi;
        let sp = if abi == 0 { 31 } else { 4 };
        let word = if abi == 2 { 4 } else { 8 };
        if abi == 2 {
            let pushed = if let Some((true, x)) = i.stack_immediate {
                Some(K(x & mask(32)))
            } else if let Some(k) = i.stack_push {
                Some(s.stack(s.sp.checked_add(k)?)?)
            } else {
                None
            };
            if let Some(x) = pushed {
                s.sp -= 4;
                s.slots.insert(s.sp, x);
                return Some(());
            }
            if let Some((false, x)) = i.stack_immediate {
                if s.sp > -4 {
                    return None;
                }
                s.slots.insert(s.sp, K(x & mask(32)));
                return Some(());
            }
        }
        if s.paired.is_some() && i.predicate != Some((0, 4)) {
            return None;
        }
        if let Some((r, k)) = i.predicate {
            // AArch64 CSET writes a complete register. LLVM can schedule
            // the tag before CSEL consumes the original argument in W0.
            if r != 0 && abi != 0 {
                return None;
            }
            let t = s.cmp_test(k)?;
            s.set(r, Pick(Box::new(t), boxed(K(1)), boxed(K(0))))?;
            if r == 0 {
                s.tag = true;
            }
            return Some(());
        }
        if abi == 0 {
            // MOV Wd, Wm is ORR Wd, WZR, Wm. Propagate the expression
            // stored at CSET time, even if a later comparison changed NZCV.
            if let Action::Assign(Some(d), 32 | 64, Bin(Or, zero, src), false) = &i.action {
                if **zero == K(0) && *d != 31 {
                    if let RegIn(r) = **src {
                        let Some(value) = s.s.get(r) else {
                            // A guarded load can leave the payload undefined
                            // on the None path. Never invent a value for it.
                            if *d != 1 || r < 8 || s.min != 0 || s.has_index {
                                return None;
                            }
                            s.s.regs[1] = None;
                            s.second = true;
                            return Some(());
                        };
                        let flag = matches!(&value, Pick(_, one, zero)
                            if **one == K(1) && **zero == K(0));
                        if matches!(i.action, Action::Assign(_, 64, ..))
                            && !flag && !matches!(*d, 1) {
                            return None;
                        }
                        s.set(*d, value)?;
                        if *d == 0 {
                            s.tag = flag;
                        }
                        return Some(());
                    }
                }
            }
        }
        if let Some((r, v)) = i.byte_constant {
            if r != 0 || v > 1 {
                return None;
            }
            s.set(r, K(v.into()))?;
            s.tag = true;
            return Some(());
        }
        if let Some((l, r, w)) = i.compare_if_equal {
            if w != 32 || s.paired.is_some() {
                return None;
            }
            s.paired = Some(s.cmp_test(4)?);
            s.cmp(s.s.get(l)?, s.s.get(r)?, 32);
            return Some(());
        }
        if let Some((a, b)) = i.or16 {
            let v = simplify(Or, s.s.get(a)?, s.s.get(b)?, 32);
            if check_width(&v)? > 65535 {
                return None;
            }
            s.s.flags = Some((K(0), v.clone()));
            s.width = 16;
            return s.set(a, v);
        }
        if let Some((base, off, bits, k)) = i.cmp_mem {
            let a = self.read_data(s, s.s.get(base)?, off, bits)?;
            s.cmp(a, K(k), bits);
            return Some(());
        }
        if let Some((b, off, w, ref expr)) = i.store {
            if b != sp || w != 32 || off % 4 != 0 {
                return None;
            }
            let at = s.sp.checked_add(off)?;
            if at >= 0
                || at < s.sp - if abi == 1 { 128 } else { 0 }
                || s.saves.iter().any(|(k, _)| at >= *k && at < *k + word)
            {
                return None;
            }
            let val = s.s.eval(expr)?;
            s.slots.insert(at, val);
            self.stack = true;
            return Some(());
        }
        if let Some(l) = i.stack_read.or(i.load) {
            if l.pair.is_some() || l.post != 0 || l.dst == sp {
                return None;
            }
            if abi != 0 && i.text.contains("& !mask(") {
                if l.bits != 8 || l.op.is_some() { return None; }
                self.partial_byte = true;
            }
            let mut v = if l.base == sp {
                if l.bits != 32 || l.index.is_some() {
                    return None;
                }
                s.stack(s.sp.checked_add(l.offset)?)?
            } else if let Some((ix, scale)) = l.index {
                if l.offset != 0
                    || !matches!(l.bits, 8 | 16 | 32)
                    || scale != u64::from(l.bits / 8)
                    || (self.indexed && self.element != l.bits)
                    || s.s.get(l.base)? != Arg(0)
                    || s.s.get(ix)? != Arg(2)
                    || !s.has_index
                    || self.vector
                {
                    return None;
                }
                self.indexed = true;
                self.element = l.bits;
                AT
            } else {
                self.read_data(s, s.s.get(l.base)?, l.offset, l.bits)?
            };
            if let Some(op) = l.op {
                let x = s.s.get(l.dst)?;
                v = simplify(op, x, v, 32);
                s.s.flags = None;
            }
            return s.set(l.dst, v);
        }
        match &i.action {
            Action::Nop if i.text.is_empty() => Some(()),
            Action::Push(r) if abi != 0 => {
                s.sp -= word;
                if abi == 2 && *r <= 2 {
                    s.slots.insert(s.sp, s.s.get(*r)?);
                } else {
                    s.saves.push((s.sp, s.s.get(*r)))
                }
                Some(())
            }
            Action::Pop(r) if abi != 0 && *r != 4 => {
                let (at, v) = s.saves.pop()?;
                if at != s.sp {
                    return None;
                }
                s.sp += word;
                s.s.regs[*r as usize] = v;
                Some(())
            }
            Action::Save {
                load,
                offset,
                adjust,
                regs,
            } if abi == 0 && regs == &[29, 30] => {
                if (*load, *offset, *adjust) == (false, -16, -16) && s.sp == 0 {
                    s.sp = -16;
                    s.saves.push((-16, s.s.get(29)))
                } else if (*load, *offset, *adjust) == (true, 0, 16) && s.sp == -16 {
                    s.sp = 0;
                    s.s.regs[29] = s.saves.pop()?.1
                } else {
                    return None;
                }
                Some(())
            }
            Action::Assign(Some(29), 64, Bin(Add, l, r), false)
                if abi == 0 && **l == RegIn(31) && **r == K(0) && s.sp < 0 =>
            {
                s.set(29, FRAME)
            }
            Action::Assign(Some(d), w, Bin(op, l, r), _)
                if *d == sp && i64::from(*w) == word * 8 && **l == RegIn(sp) =>
            {
                let K(n) = **r else { return None };
                if n > 4096 || n % 4 != 0 {
                    return None;
                }
                s.sp = match op {
                    Add => s.sp + n as i64,
                    Sub => s.sp - n as i64,
                    _ => return None,
                };
                if !(-4096..=0).contains(&s.sp) {
                    return None;
                }
                s.slots.retain(|k, _| *k >= s.sp);
                s.s.flags = None;
                Some(())
            }
            Action::Assign(None, w, Bin(op, x, y), true)
                if matches!(op, Sub | And) && matches!(w, 32 | 64) =>
            {
                let resolve = |v: &E| match v {
                    Stack(k) => s.stack(s.sp.checked_add(i64::try_from(*k).ok()?)?),
                    _ => s.s.eval(v),
                };
                let (x, y) = (resolve(x)?, resolve(y)?);
                if *w == 64
                    && !(matches!(x, Arg(1) | Arg(2) | LEN)
                        && matches!(y, Arg(1) | Arg(2) | LEN | K(_)))
                {
                    return None;
                }
                if *op == And && x != y {
                    return None;
                }
                s.cmp(x, if *op == And { K(0) } else { y }, *w);
                Some(())
            }
            Action::Assign(d, 32, v, flags) => {
                if d == &Some(sp) {
                    return None;
                }
                if let Some(dst) = d {
                    if *dst == s.other() {
                        s.second = true
                    }
                    if *dst == 0 {
                        s.tag = false
                    }
                }
                if *flags {
                    s.width = 32
                }
                if abi != 0 && s.tag {
                    let mut reads_low = false;
                    v.leaves(&mut |v| reads_low |= v == &RegIn(0));
                    if reads_low {
                        return None;
                    }
                }
                if v.contains_stack() {
                    return None;
                }
                s.s.run(i)
            }
            Action::Choose(d, 32, _, _, _) if *d != sp => {
                if s.paired.is_some() {
                    return None;
                }
                if *d == s.other() {
                    s.second = true
                }
                if *d == 0 {
                    s.tag = false
                }
                s.s.run(i)
            }
            _ => None,
        }
    }
    fn call(&mut self, s: &mut Env, t: u64) -> Option<()> {
        let (name, n) = self.sig.get(&t)?;
        if *n > 6 || self.calls >= 12 || s.slots.keys().any(|x| *x < s.sp) {
            return None;
        }
        let mut args = vec![];
        let abi = s.s.abi;
        for k in 0..*n {
            let v = match abi {
                0 => s.s.get(k)?,
                1 => s.s.get([7, 6, 2, 1, 8, 9][k as usize])?,
                _ => s.stack(s.sp + 4 * i64::from(k))?,
            };
            args.push(self.p.value(&v, false)?)
        }
        let code = format!("{name}({})", args.join(", "));
        if code.len() > 384 {
            return None;
        }
        self.helpers.insert(t);
        self.calls += 1;
        let key = Local(40, self.calls as u8);
        self.p.labels.insert(key.clone(), code);
        for r in 0..32usize {
            if match abi {
                0 => r <= 18 || r == 30,
                1 => matches!(r,0..=2|6..=11),
                _ => r <= 2,
            } {
                s.s.regs[r] = None
            }
        }
        s.s.flags = None;
        s.second = false;
        s.paired = None;
        s.set(0, key)
    }
    fn trace(&mut self, mut pc: u64, mut s: Env, depth: usize) -> Option<Ret> {
        if depth > 10 {
            return None;
        }
        loop {
            self.fuel = self.fuel.checked_sub(1)?;
            let i = self.g.map.get(&pc)?;
            match &i.flow {
                Flow::Next if s.s.abi != 0 && i.predicate.is_some_and(|(r,_)| r != 0) => {
                    // SETcc into a scratch byte, immediately copied to AL.
                    let (r,k) = i.predicate?;
                    let copy = self.g.map.get(&i.next)?;
                    if !matches!(copy.flow, Flow::Next) || copy.byte_copy != Some((0,r))
                        || s.s.get(0)? != K(0) || s.paired.is_some() { return None; }
                    let test = s.cmp_test(k)?;
                    s.s.regs[r as usize] = None;
                    s.set(0, Pick(Box::new(test), boxed(K(1)), boxed(K(0))))?;
                    s.tag = true;
                    pc = copy.next;
                    continue;
                }
                Flow::Next => self.step(&mut s, i)?,
                Flow::Call(t) if i.indirect.is_none() => self.call(&mut s, *t)?,
                Flow::Jump(t) if *t > pc && self.g.map.contains_key(t) => {
                    pc = *t;
                    continue;
                }
                Flow::Branch(c, t) if *t > pc => {
                    let test = if let Action::Zero(r, w, eq) = i.action {
                        s.width = w;
                        Test {
                            a: s.s.get(r)?,
                            b: K(0),
                            op: if eq { "==" } else { "!=" },
                            signed: false,
                        }
                    } else {
                        s.cmp_test(condition(c)?)?
                    };
                    if s.paired.is_some() {
                        return None;
                    }
                    let mut a = s.clone();
                    if s.width == if s.s.abi == 2 { 32 } else { 64 } {
                        if self.vector && test.a != LEN {
                            return None;
                        }
                        a.bound(&test);
                        s.bound(&flip(&test)?)
                    }
                    let yes = self.trace(*t, a, depth + 1)?;
                    let no = self.trace(i.next, s, depth + 1)?;
                    return Some(if yes == no {
                        yes
                    } else {
                        Ret::Choose(test, Box::new(yes), Box::new(no))
                    });
                }
                Flow::Return if s.sp == 0 && s.saves.is_empty() => {
                    let v = s.s.get(0)?;
                    let payload = if s.second { s.s.get(s.other()) } else { None };
                    if s.tag {
                        if let Pick(t, _, _) = v {
                            if let Some(v) = payload.filter(|_| {
                                !self.vector && !self.stack && self.calls == 0
                            }) {
                                if s.paired.is_some() {
                                    return None;
                                }
                                return Some(Ret::Pair(*t, v));
                            }
                            return Some(Ret::Bool(*t, s.paired));
                        }
                    }
                    if let K(n @ 0..=1) = v {
                        return Some(Ret::Flag(n != 0, payload));
                    }
                    return Some(Ret::Num(v));
                }
                _ => return None,
            }
            pc = i.next;
        }
    }
}
impl E {
    fn contains_stack(&self) -> bool {
        let mut hit = false;
        self.leaves(&mut |v| hit |= matches!(v, Stack(_)));
        hit
    }
}
impl Pass<'_> {
    fn condition(&mut self, t: &Test) -> Option<String> {
        if (t.a == LEN || t.a == Arg(1) && self.slice) && !t.signed {
            let K(v) = t.b else { return None };
            if v > 65535 {
                return None;
            }
            return Some(match (t.op, v) {
                ("==", 0) => "data.is_empty()".into(),
                ("!=", 0) => "!data.is_empty()".into(),
                (op, _) => format!("data.len() {op} {v}"),
            });
        }
        if self.slice {
            if let (Some((off, 2)), K(v)) = (cut(&t.a), &t.b) {
                if *v <= 65535 && !t.signed && matches!(t.op, "==" | "!=") {
                    let two = literal(&(*v as u16).to_le_bytes());
                    return Some(format!("&data[{off}..{}] {} {two}", off + 2, t.op));
                }
            }
            if let (Some((off, 1)), K(v)) = (cut(&t.a), &t.b) {
                if *v <= 255 {
                    return Some(if t.signed {
                        format!("(data[{off}] as i8) {} {}", t.op, *v as i8)
                    } else {
                        format!("data[{off}] {} {v}", t.op)
                    });
                }
            }
            if t.signed {
                return None;
            }
        }
        let a = self.p.value(&t.a, true)?;
        let b = self.p.value(&t.b, true)?;
        Some(if t.signed {
            format!("({a} as i32) {} ({b} as i32)", t.op)
        } else {
            format!("{a} {} {}", t.op, b.strip_suffix("u32").unwrap_or(&b))
        })
    }
    fn bool_expr(&mut self, r: &Ret) -> Option<String> {
        match r {
            Ret::Bool(t, other) => {
                let c = self.condition(t)?;
                if let Some(q) = other {
                    if t.op != "==" {
                        return None;
                    }
                    return Some(format!("({}) && ({c})", self.condition(q)?));
                }
                Some(c)
            }
            Ret::Flag(b, _) => Some(b.to_string()),
            Ret::Choose(t, a, b) => {
                // Two branches sharing a suffix can use one short-circuit test.
                if let Ret::Choose(q, c, d) = &**b {
                    if **d == **a
                        && matches!(&**c, Ret::Flag(false, _))
                        && t.a == q.a
                        && t.op == "=="
                        && q.op == "!="
                    {
                        if let (Some((off, 1)), K(x), K(y)) = (cut(&t.a), &t.b, &q.b) {
                            if *x <= 255 && *y <= 255 {
                                return Some(format!(
                                    "matches!(data[{off}], {x} | {y}) && {}",
                                    self.bool_expr(a)?
                                ));
                            }
                        }
                    }
                }
                let x = self.bool_expr(a)?;
                let y = self.bool_expr(b)?;
                if x == y {
                    return Some(x);
                }
                Some(match (x.as_str(), y.as_str()) {
                    ("true", "false") => self.condition(t)?,
                    ("false", "true") => self.condition(&flip(t)?)?,
                    ("true", _) => format!("({}) || ({y})", self.condition(t)?),
                    (_, "true") => format!("({}) || ({x})", self.condition(&flip(t)?)?),
                    ("false", _) => format!("({}) && ({y})", self.condition(&flip(t)?)?),
                    (_, "false") => format!("({}) && ({x})", self.condition(t)?),
                    _ => format!("if {} {{ {x} }} else {{ {y} }}", self.condition(t)?),
                })
            }
            _ => None,
        }
    }
    fn number(&mut self, r: &Ret, depth: usize) -> Option<String> {
        match r {
            Ret::Num(e) => self.p.value(e, false),
            Ret::Flag(b, _) => Some(u8::from(*b).to_string()),
            Ret::Choose(t, a, b) => {
                let prefix = "    ".repeat(depth);
                let x = self.number(a, depth + 1)?;
                let y = self.number(b, depth + 1)?;
                if x == y {
                    return Some(x);
                }
                Some(format!(
                    "if {} {{\n{prefix}    {x}\n{prefix}}} else {{\n{prefix}    {y}\n{prefix}}}",
                    self.condition(t)?
                ))
            }
            _ => None,
        }
    }
    fn result(&mut self, r: &Ret) -> Option<(&'static str, String, &'static str)> {
        if let Ret::Pair(tag, payload) = r {
            if let Pick(q, y, n) = payload {
                let (ok, err) = if q.as_ref() == tag {
                    (n, y)
                } else if **q == flip(tag)? {
                    (y, n)
                } else {
                    return None;
                };
                let t = self.condition(&flip(tag)?)?;
                let a = self.p.value(ok, false)?;
                let b = self.p.value(err, false)?;
                return Some((
                    "Result<u32, u32>",
                    format!("if {t} {{ Ok({a}) }} else {{ Err({b}) }}"),
                    "inferred Result, tag 0 = Ok and 1 = Err",
                ));
            }
            if self.slice || self.indexed || self.vector { return None; }
            if payload.size() > 32 || (payload.size() < 2 && !matches!(payload, Arg(n) if tag.a == Arg(*n))) {
                return None;
            }
            if !tag.signed && tag.op == "<" {
                if let (K(limit), Bin(Sub, x, k)) = (&tag.b, payload) {
                    if **x == tag.a && **k == K(*limit) && (1..=u32::MAX as u64).contains(limit) {
                        let lhs = self.p.value(x, true)?;
                        let rhs = (1u64 << 32) - *limit;
                        return Some(("Option<u32>", format!("{lhs}.checked_add({rhs})"),
                                     "inferred Option, unsigned overflow guard"));
                    }
                }
                if let (K(limit), Bin(Add, x, k)) = (&tag.b, payload) {
                    if **x == tag.a && matches!(**k,K(v) if v > 0 && v + *limit == 1u64<<32) {
                        let lhs = self.p.value(x, true)?;
                        let rhs = self.p.value(k, false)?;
                        return Some(("Option<u32>", format!("{lhs}.checked_add({rhs})"),
                                     "inferred Option, unsigned overflow guard"));
                    }
                }
            }
            let cond = self.condition(tag)?;
            let val = self.p.value(payload, false)?;
            return Some((
                "Option<u32>",
                format!("({cond}).then_some({val})"),
                "inferred Option, tag 1 = Some",
            ));
        }
        if let Ret::Choose(t, a, b) = r {
            let (q, x, y) = if matches!(t.op, ">=" | "==" | "!=" | ">") {
                (t.clone(), &**a, &**b)
            } else {
                (flip(t)?, &**b, &**a)
            };
            // On the failure path the payload is unspecified. On success
            // both the tag and the exact addressed load must be accounted for.
            let good = flip(&q)?;
            let empty = matches!(x, Ret::Flag(false, _))
                || matches!(x, Ret::Bool(t, None) | Ret::Pair(t, _) if *t == good);
            let item = match y {
                Ret::Flag(true, Some(v)) => Some(v),
                Ret::Pair(t, v) if *t == good => Some(v),
                _ => None,
            };
            if empty && !self.vector && self.indexed && !self.slice && q ==
                (Test { a: Arg(2), b: Arg(1), op: ">=", signed: false })
                && item == Some(&AT)
            {
                let ty = match self.element {
                    8 => "Option<u8>", 16 => "Option<u16>", 32 => "Option<u32>", _ => return None,
                };
                return Some((ty,"data.get(index).copied()".into(),"inferred Option, checked slice lookup"));
            }
            if empty && !self.vector && self.slice && !self.indexed && q ==
                (Test { a: Arg(1), b: K(0), op: "==", signed: false })
                && item == Some(&Local(2, 0))
            {
                return Some(("Option<u8>", "data.first().copied()".into(),
                             "inferred Option, guarded first byte"));
            }
            if self.slice && !self.vector {
                if let (Ret::Flag(ok, Some(v)), Ret::Flag(err, Some(w))) = (x, y) {
                    if ok != err {
                        let cond = self.condition(&q)?;
                        let va = self.p.value(v, false)?;
                        let vb = self.p.value(w, false)?;
                        let (p, r) = if *ok { ("Err", "Ok") } else { ("Ok", "Err") };
                        return Some(("Result<u32, u32>",format!("if {cond} {{\n        {p}({va})\n    }} else {{\n        {r}({vb})\n    }}"),"inferred Result from tag and payload on both paths"));
                    }
                }
                if let Some(body) = prefix(t, a, b) {
                    return Some(("bool", body, "guarded constant byte comparison"));
                }
            }
        }
        if self.indexed {
            return None;
        }
        if self.slice {
            if let Some(body) = self.bool_expr(r) {
                return Some(("bool", body, "guarded byte predicate"));
            }
        }
        let note = if self.calls != 0 {
            "branch-local helper calls"
        } else if self.vector {
            "inferred buffer pointer and length, byte view"
        } else if self.slice {
            "guarded slice reads"
        } else if self.stack {
            "stack locals propagated"
        } else {
            return None;
        };
        Some(("u32", self.number(r, 1)?, note))
    }
}
fn prefix(t: &Test, a: &Ret, b: &Ret) -> Option<String> {
    let (q, x) = if matches!(b, Ret::Flag(false, _)) {
        (t.clone(), a)
    } else if matches!(a, Ret::Flag(false, _)) {
        (flip(t)?, b)
    } else {
        return None;
    };
    let (Arg(1), K(n)) = (q.a, q.b) else {
        return None;
    };
    if q.signed || !matches!(q.op, "==" | ">=") || !(1..=16).contains(&n) {
        return None;
    }
    let Ret::Bool(test, prev) = x else {
        return None;
    };
    let mut bytes = BTreeMap::new();
    for cond in prev.iter().chain(std::iter::once(test)) {
        if cond.op != "==" {
            return None;
        }
        let K(c) = cond.b else { return None };
        let v = if c == 0 && cut(&cond.a).is_none() {
            cond.a.clone()
        } else {
            binary(Xor, cond.a.clone(), K(c))
        };
        bytes_equal(&v, &mut bytes)?;
    }
    if bytes.len() as u64 != n || *bytes.keys().next_back()? as u64 != n - 1 {
        return None;
    }
    let txt = literal(&bytes.into_values().collect::<Vec<_>>());
    Some(if q.op == "==" {
        format!("data == {txt}")
    } else {
        format!("data.starts_with({txt})")
    })
}
pub(super) fn infer(
    abi: u8,
    g: &Graph,
    sig: &BTreeMap<u64, (String, u8)>,
    fallback: bool,
) -> Option<Model> {
    if g.map.len() > 96
        || g.map.iter().any(|(pc, i)| {
            matches!(i.flow,Flow::Jump(t)|Flow::Branch(_,t) if t<=*pc) || i.vector.is_some()
        })
    {
        return None;
    }
    let pointer = if abi == 2 { 4 } else { 8 };
    let vector = g.map.values().any(|i| {
        i.load
            .is_some_and(|l| l.offset == 2 * pointer && i64::from(l.bits) == 8 * pointer)
            || i.cmp_mem
                .is_some_and(|(_, o, w, _)| o == 2 * pointer && i64::from(w) == pointer * 8)
    }) && g.map.values().any(|i| {
        i.load
            .is_some_and(|l| l.offset == pointer && i64::from(l.bits) == pointer * 8)
    });
    let mut pass = Pass {
        g,
        sig,
        p: Printer {
            w: 32,
            labels: BTreeMap::new(),
            used: BTreeSet::new(),
        },
        helpers: BTreeSet::new(),
        fuel: 300,
        slice: false,
        vector,
        indexed: false,
        element: 0,
        partial_byte: false,
        stack: false,
        calls: 0,
    };
    let r = pass.trace(g.start, Env::new(abi), 0)?;
    if !fallback && !matches!(r, Ret::Pair(..)) && !pass.slice && !pass.indexed && !pass.stack {
        return None;
    }
    if pass.vector && !pass.slice || pass.calls > 0 && (pass.slice || pass.indexed) {
        return None;
    }
    let (ty, body, note) = pass.result(&r)?;
    if pass.partial_byte && ty != "Option<u8>" { return None; }
    if body.len() > 1800 {
        return None;
    }
    let args = if pass.indexed || pass.slice {
        if !pass.p.used.is_empty() {
            return None;
        }
        if pass.indexed {
            format!("data: &[u{}], index: usize", pass.element)
        } else {
            "data: &[u8]".into()
        }
    } else {
        (0..pass.p.used.last().map_or(0, |v| v + 1))
            .map(|k| {
                format!(
                    "{}{}: u32",
                    if pass.p.used.contains(&k) { "" } else { "_" },
                    pass.p.arg(k)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    Some(Model {
        signature: format!("({args}) -> {ty} {{\n    {body}\n}}\n"),
        note,
        helpers: pass.helpers,
    })
}
