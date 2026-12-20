//! Collapse a grouped loop and scalar remainder only after checking that
//! repeated substitution of the scalar step yields the whole grouped step.
use super::*;
const VALUE: E = Local(1, 0);
const AT: E = Local(1, 1);
const ITEM: E = Local(1, 2);
const ROW: E = Local(1, 3);
const LEFT: E = Local(1, 4);

fn edges(g: &Graph) -> Option<[(u64, u64, u64); 2]> {
    g.map
        .iter()
        .filter_map(|(&pc, i)| {
            if let Flow::Branch(c, t) = &i.flow {
                if *t < pc && condition(c) == Some(5) {
                    return Some((*t, pc, i.next));
                }
            }
            None
        })
        .collect::<Vec<_>>()
        .try_into()
        .ok()
}
fn branch(g: &Graph, mut pc: u64, s: &mut State) -> Option<(Test, u64, u64)> {
    for _ in 0..32 {
        let i = g.map.get(&pc)?;
        step(s, i)?;
        pc = match &i.flow {
            Flow::Next => i.next,
            Flow::Jump(t) => *t,
            Flow::Branch(c, t) => return Some((s.branch(i, c)?, *t, i.next)),
            _ => return None,
        };
    }
    None
}
fn tail(g: &Graph, pc: u64, s: &mut State, left: &E) -> Option<(u64, u64)> {
    let (test, t, f) = branch(g, pc, s)?;
    if test.a != *left || test.b != K(0) {
        return None;
    }
    match test.op {
        "==" => Some((t, f)),
        "!=" => Some((f, t)),
        _ => None,
    }
}
fn plus(x: E, k: u64) -> E {
    simplify(Add, x, K(k), 32)
}
fn repeated(expr: &E, runs: u64, bytes: bool) -> Option<E> {
    let mut value = VALUE;
    for k in 0..runs {
        value = expr.map(
            &|v| {
                Some(if *v == VALUE {
                    value.clone()
                } else if *v == AT && !bytes {
                    plus(AT, k)
                } else if *v == ITEM && bytes {
                    Local(2, k as u8)
                } else {
                    v.clone()
                })
            },
            32,
        )?;
    }
    Some(value)
}
// Associativity of wrapping addition permits LLVM to move a constant
// out of each scalar step and add the combined bias once per group.
fn additive_terms(x: &E) -> (u32, Vec<&E>) {
    fn collect<'a>(x: &'a E, sum: &mut u32, terms: &mut Vec<&'a E>) {
        match x {
            Bin(Add,a,b) => {collect(a,sum,terms);collect(b,sum,terms);}
            Bin(Sub,a,b) if matches!(**b,K(_)) => {
                collect(a,sum,terms);
                if let K(n)=**b {*sum=sum.wrapping_sub(n as u32);}
            }
            K(k)=>*sum=sum.wrapping_add(*k as u32),
            _=>terms.push(x),
        }
    }
    let mut terms=Vec::new();
    let mut sum=0u32;
    collect(x,&mut sum,&mut terms);
    terms.sort_unstable();
    (sum,terms)
}
fn compare(s: &State, a: E, b: E) -> Option<()> {
    let x = &s.flags.as_ref()?.1;
    (*x == binary(Sub, a.clone(), b.clone()) || *x == binary(Sub, b, a)).then_some(())
}
fn inner(g: &Graph, from: u64, to: u64, s: &mut State, bytes: Option<(u8, u64)>, result: u8) -> Option<E> {
    let mut reads = 0;
    s.flags = None;
    for (&at, i) in g.map.range(from..to) {
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if let Some(load) = i.load {
            let (idx, width) = bytes?;
            if !matches!(load.bits, 8 | 16 | 32)
                || u64::from(load.bits / 8) != width
                || (load.op.is_some() && load.bits != 32)
                || load.pair.is_some()
                || load.post != 0
                || load.offset != (reads * width) as i64
                || load.index != Some((idx, width))
                || s.get(idx)? != AT
                || s.get(load.base)? != Arg(0)
                || i.text.contains("& !mask(")
                || load.dst == 4
                || reads >= 8
            {
                return None;
            }
            let item = Local(2, reads as u8);
            let value = if let Some(op) = load.op {
                let x = s.get(load.dst)?;
                if !matches!(op, Add | Sub | Xor | And | Or)
                    || !only_locals(&x, &[VALUE, Local(2,0), Local(2,1), Local(2,2), Local(2,3),
                        Local(2,4), Local(2,5), Local(2,6)]) {return None;}
                s.flags = None;
                simplify(op,x,item,32)
            } else {item};
            s.regs[load.dst as usize] = Some(value);
            reads += 1;
        } else {
            if let Action::Assign(_, w, ref e, _) = i.action {
                if bytes.is_some() {
                    for k in set_of(e) {
                        if let Some(x) = s.get(k) {
                            if w == 32
                                && !only_locals(
                                    &x,
                                    &[
                                        VALUE,
                                        Local(2, 0),
                                        Local(2, 1),
                                        Local(2, 2),
                                        Local(2, 3),
                                        Local(2, 4),
                                        Local(2, 5),
                                        Local(2, 6),
                                        Local(2, 7),
                                    ],
                                )
                            {
                                return None;
                            }
                            if w == 64 && !only_locals(&x, &[AT, LEFT]) {
                                return None;
                            }
                        }
                    }
                }
            }
            if matches!(i.action, Action::Push(_) | Action::Pop(_)) || i.next > to || i.next <= at {
                return None;
            }
            step(s, i)?;
        }
    }
    if bytes.is_some() && reads == 0 {
        return None;
    }
    s.get(result)
}
fn cleared() -> State {
    let mut s = State::new(1, 32);
    s.regs.fill(None);
    s
}
fn position(s: &State, v: &E) -> Option<u8> {
    s.regs
        .iter()
        .position(|x| x.as_ref() == Some(v))
        .map(|k| k as u8)
}

// Follow the full-length guard, aligned region, remainder guard and
// short-input path separately. Enforce pointer width for all index steps.
pub(super) fn slice(g: &Graph) -> Option<String> {
    let [(head, last, after), (rest, end, exit)] = edges(g)?;
    let loads = g
        .map
        .range(head..last)
        .filter_map(|(_, i)| i.load)
        .collect::<Vec<_>>();
    let runs = loads.len() as u64;
    if !matches!(runs, 2 | 4 | 8)
        || g.map
            .range(rest..end)
            .filter(|(_, i)| i.load.is_some())
            .count()
            != 1
    {
        return None;
    }
    let first = loads[0];
    let (ix, scale) = first.index?;
    let mut s = State::new(1, 64);
    let (_, zero, start) = guard(g, g.start, &mut s, 1, 64)?;
    let K(seed) = finish(g, zero, s.clone())? else {
        return None;
    };
    let (test, yes, no) = branch(g, start, &mut s)?;
    if s.w != 64 || test.signed || test.b != K(runs) || test.a != Arg(1) {
        return None;
    }
    let (big, small) = match test.op {
        ">=" => (yes, no),
        "<" => (no, yes),
        _ => return None,
    };
    let rem = binary(And, Arg(1), K(runs - 1));
    let full = binary(And, Arg(1), K(!(runs - 1)));
    let mut small_state = s.clone();
    // Some optimizers share the remainder guard between short and full paths.
    // The short path reaches it with 0 < len < runs and rem == len.
    if before(g, small, rest, &mut small_state).is_none() {
        small_state = s.clone();
        before(g, small, after, &mut small_state)?;
        let (_, go) = tail(g, after, &mut small_state, &rem)?;
        before(g, go, rest, &mut small_state)?;
    }
    before(g, big, head, &mut s)?;
    let acc = (0..16).find(|&r| r != ix && r != first.base && s.get(r) == Some(K(seed)))?;
    if s.get(ix)? != K(0) || s.get(first.base)? != Arg(0) {
        return None;
    }
    let limit = position(&s, &full)?;
    let remainder = position(&s, &rem)?;
    let mut group = cleared();
    for (r, value) in [
        (acc, VALUE),
        (first.base, Arg(0)),
        (ix, AT),
        (limit, LEFT),
        (remainder, rem.clone()),
    ] {
        if group.regs[r as usize].replace(value).is_some() {
            return None;
        }
    }
    let got = inner(g, head, last, &mut group, Some((ix, scale)), acc)?;
    if group.get(ix)? != plus(AT, runs)
        || group.get(limit)? != LEFT
        || group.get(first.base)? != Arg(0)
        || group.get(remainder)? != rem
    {
        return None;
    }
    compare(&group, plus(AT, runs), LEFT)?;
    // The full loop has ended. The only live outputs are these invariants.
    let mut out = cleared();
    out.regs[acc as usize] = Some(VALUE);
    out.regs[ix as usize] = Some(full.clone());
    out.regs[first.base as usize] = Some(Arg(0));
    out.regs[remainder as usize] = Some(rem.clone());
    let (done, todo) = tail(g, after, &mut out, &rem)?;
    if finish(g, done, out.clone())? != VALUE {
        return None;
    }
    before(g, todo, rest, &mut out)?;
    let l = g.map.range(rest..end).find_map(|(_, i)| i.load)?;
    let (k, stride) = l.index?;
    if stride != scale
        || out.get(l.base)? != simplify(Add, Arg(0), simplify(Mul, full, K(stride), 64), 64)
        || small_state.get(l.base)? != Arg(0)
        || out.get(k)? != K(0)
        || small_state.get(k)? != K(0)
        || out.get(0)? != VALUE
        || small_state.get(0)? != K(seed)
        || out.get(remainder)? != rem
        || small_state.get(remainder)? != rem
    {
        return None;
    }
    let mut one = cleared();
    for (r, value) in [(0, VALUE), (l.base, Arg(0)), (k, AT), (remainder, LEFT)] {
        if one.regs[r as usize].replace(value).is_some() {
            return None;
        }
    }
    // A second register may carry the accumulator into the scalar tail.
    // The short path and bulk exit must agree, as must every iteration.
    let alias = acc != 0 && out.get(acc) == Some(VALUE)
        && small_state.get(acc) == Some(K(seed)) && one.regs[acc as usize].is_none();
    if alias { one.regs[acc as usize] = Some(VALUE); }
    let raw = inner(g, rest, end, &mut one, Some((k, stride)), 0)?;
    if alias && one.get(acc)? != raw { return None; }
    if one.get(k)? != plus(AT, 1)
        || one.get(l.base)? != Arg(0)
        || one.get(remainder)? != LEFT
        || finish(g, exit, one.clone())? != raw
    {
        return None;
    }
    compare(&one, plus(AT, 1), LEFT)?;
    let expr = raw.map(
        &|v| Some(if *v == Local(2, 0) { ITEM } else { v.clone() }),
        32,
    )?;
    if !only_locals(&expr, &[VALUE, ITEM]) || additive_terms(&got) != additive_terms(&repeated(&expr, runs, true)?) {
        return None;
    }
    let mut p = printer();
    p.labels.insert(VALUE, "value".into());
    p.labels.insert(
        ITEM,
        if l.bits == 32 {
            "item".into()
        } else {
            "u32::from(item)".into()
        },
    );
    let step = p.value(&expr, false)?;
    if !step.contains("item") {
        return None;
    }
    Some(format!("(data: &[u{}]) -> u32 {{\n    let mut value = {seed}u32;\n    for &item in data {{\n        value = {step};\n    }}\n    value\n}}\n",l.bits))
}

pub(super) fn grid(g: &Graph) -> Option<String> {
    if g.map
        .values()
        .any(|i| !matches!(i.action, Action::Assign(_, 32, ..) | Action::Nop))
    {
        return None;
    }
    let [(head, last, after), (rest, end, exit)] = edges(g)?;
    let mut s = cleared();
    s.regs[7] = Some(Arg(0));
    s.regs[6] = Some(Arg(1));
    let (_, zero, mut start) = guard(g, g.start, &mut s, 0, 32)?;
    let K(seed) = finish(g, zero, s.clone())? else {
        return None;
    };
    let (_, boundary) = g.map.range(..head).find(|(_, i)| {
        matches!(&i.flow,Flow::Branch(c,_) if condition(c)==Some(4))
            && i.next > start
            && g.map
                .range(start..i.next)
                .any(|(_, v)| matches!(v.action, Action::Assign(Some(_), 32, Bin(Inc, ..), true)))
    })?;
    let outer = boundary.next;
    let hoisted = if start < outer
        && g.map
            .range(start..outer)
            .take_while(|(_, i)| matches!(i.flow, Flow::Next | Flow::Branch(..)))
            .any(|(_, i)| matches!(i.flow, Flow::Branch(..)))
    {
        let mut t = s.clone();
        let (_, cold, hot) = guard(g, start, &mut t, 1, 32)?;
        if finish(g, cold, t.clone())? != K(seed) {
            return None;
        }
        s = t;
        start = hot;
        true
    } else {
        false
    };
    before(g, start, outer, &mut s)?;
    if s.get(0)? != K(seed) {
        return None;
    }
    let row = position(&s, &K(0))?;
    s.regs[row as usize] = Some(ROW);
    s.regs[0] = Some(VALUE);
    let entry = s.clone();
    let (cold, hot) = if hoisted {
        (None, outer)
    } else {
        let (_, c, h) = guard(g, outer, &mut s, 1, 32)?;
        (Some(c), h)
    };
    let (test, short, wide) = branch(g, hot, &mut s)?;
    if test.op != "<" || test.signed {
        return None;
    }
    let K(k) = test.b else { return None };
    let runs = if test.a == Arg(1) {
        k
    } else if hoisted && test.a == binary(Sub, Arg(1), K(1)) {
        k.checked_add(1)?
    } else {
        return None;
    };
    if !matches!(runs, 2 | 4 | 8) {
        return None;
    }
    let rem = binary(And, Arg(1), K(runs - 1));
    let full = binary(And, Arg(1), K(mask(32) & !(runs - 1)));
    let mut small = s.clone();
    before(g, short, rest, &mut small)?;
    before(g, wide, head, &mut s)?;
    let col = position(&s, &K(0))?;
    if s.get(0)? != VALUE || small.get(0)? != VALUE || small.get(col)? != K(0) {
        return None;
    }
    let limit = position(&s, &full)?;
    s.regs[col as usize] = Some(AT);
    let before_group = s.clone();
    let got = inner(g, head, last, &mut s, None, 0)?;
    let advanced = plus(AT, runs);
    compare(&s, advanced.clone(), full.clone())?;
    if s.get(col)? != advanced || s.get(limit)? != full {
        return None;
    }
    for r in 1..32 {
        if r != col as usize && before_group.regs[r].is_some() && s.regs[r] != before_group.regs[r]
        {
            return None;
        }
        if before_group.regs[r].is_none() {
            s.regs[r] = None
        }
    }
    s.regs[0] = Some(VALUE);
    s.regs[col as usize] = Some(full.clone());
    let (done, remaining) = tail(g, after, &mut s, &rem)?;
    let check_outer = |mut state: State, pc: u64| -> Option<()> {
        let (test, stop, again) = branch(g, pc, &mut state)?;
        let next = plus(ROW, 1);
        if test.op != "=="
            || !((test.a == next && test.b == Arg(0)) || (test.a == Arg(0) && test.b == next))
            || again != outer
            || finish(g, stop, state.clone())? != VALUE
            || state.get(row)? != next
            || state.get(0)? != VALUE
        {
            return None;
        }
        for r in 1..32 {
            if r != row as usize && entry.regs[r].is_some() && entry.regs[r] != state.regs[r] {
                return None;
            }
        }
        Some(())
    };
    if let Some(no) = cold {
        check_outer(entry.clone(), no)?
    }
    check_outer(s.clone(), done)?;
    before(g, remaining, rest, &mut s)?;
    if s.get(0)? != VALUE || s.get(col)? != full {
        return None;
    }
    let count = (0..32u8).find(|&r| {
        s.get(r) == Some(rem.clone())
            && small.get(r) == Some(rem.clone())
            && g.map.range(rest..end).any(|(_, i)| i.written.contains(&r))
    })?;
    for r in 1..32 {
        if r != col as usize && s.regs[r] != small.regs[r] {
            s.regs[r] = None
        }
    }
    s.regs[count as usize] = Some(LEFT);
    s.regs[col as usize] = Some(AT);
    let prev = s.clone();
    let expr = inner(g, rest, end, &mut s, None, 0)?;
    if !only_locals(&expr, &[ROW, AT, VALUE])
        || got != repeated(&expr, runs, false)?
        || s.get(col)? != plus(AT, 1)
        || s.get(count)? != binary(Sub, LEFT, K(1))
        || s.flags.as_ref()?.1 != s.get(count)?
    {
        return None;
    }
    for r in 1..32 {
        if r != col as usize
            && r != count as usize
            && prev.regs[r].is_some()
            && s.regs[r] != prev.regs[r]
        {
            return None;
        }
    }
    s.regs[0] = Some(VALUE);
    check_outer(s, exit)?;
    let mut p = printer();
    p.labels.insert(ROW, "i".into());
    p.labels.insert(AT, "j".into());
    p.labels.insert(VALUE, "value".into());
    let body = p.value(&expr, false)?;
    Some(format!("(n: u32, m: u32) -> u32 {{\n    let mut value = {seed}u32;\n    for i in 0..n {{\n        for j in 0..m {{\n            value = {body};\n        }}\n    }}\n    value\n}}\n"))
}
