//! Validate loop-carried state in a recursive AArch64 function.
//! The caller can keep n or the next value of n in a saved register.
use super::*;

struct Frame<'a> {
    g: &'a Graph,
    saved: &'a [u8],
}

fn save(i: &Inst, load: bool, off: i64, by: i64) -> Option<&[u8]> {
    match &i.action {
        Action::Save {
            load: l,
            offset,
            adjust,
            regs,
        } if (*l, *offset, *adjust) == (load, off, by) && matches!(i.flow, Flow::Next) => {
            Some(regs)
        }
        _ => None,
    }
}

fn decrease(v: &E, bound: u64) -> Option<u64> {
    let Bin(Sub, n, k) = v else { return None };
    let K(delta) = **k else { return None };
    (**n == Arg(0) && (1..=bound).contains(&delta)).then_some(delta)
}

impl Frame<'_> {
    fn compute(&self, s: &mut State, i: &Inst) -> Option<()> {
        let Action::Assign(d, 32, _, _) = &i.action else {
            return None;
        };
        if d.is_some_and(|r| r > 17 && !self.saved.contains(&r)) {
            return None;
        }
        s.run(i)?;
        if let Some(r) = d {
            if s.get(*r)?.size() > 32 {
                return None;
            }
        }
        Some(())
    }
    // Both exits must restore the exact saved registers and stack pointer.
    fn finish(&self, mut s: State, mut pc: u64) -> Option<E> {
        for _ in 0..10 {
            let i = self.g.map.get(&pc)?;
            match i.flow {
                Flow::Jump(t) if t > pc && i.indirect.is_none() => pc = t,
                Flow::Next if save(i, true, 16, 0) == Some(self.saved) => {
                    let pair = self.g.map.get(&i.next)?;
                    if save(pair, true, 0, 32)? != [29, 30]
                        || !matches!(self.g.map.get(&pair.next)?.flow, Flow::Return)
                    {
                        return None;
                    }
                    return s.get(0);
                }
                Flow::Next => {
                    self.compute(&mut s, i)?;
                    pc = i.next;
                }
                _ => return None,
            }
        }
        None
    }
}

pub(super) fn recover(g: &Graph, name: &str) -> Option<String> {
    if !(12..=40).contains(&g.map.len()) {
        return None;
    }
    let pair = g.map.get(&g.start)?;
    if save(pair, false, -32, -32)? != [29, 30] {
        return None;
    }
    let store = g.map.get(&pair.next)?;
    let saved = save(store, false, 16, 0)?;
    if saved.len() != 2 || saved[0] == saved[1] || !saved.iter().all(|r| (19..=28).contains(r)) {
        return None;
    }
    let frame = Frame { g, saved };
    let fp = g.map.get(&store.next)?;
    if !matches!(&fp.action,Action::Assign(Some(29),64,Bin(Add,l,r),false) if **l==RegIn(31) && **r==K(0))
        || !matches!(fp.flow, Flow::Next)
    {
        return None;
    }
    let mut branches = g.map.iter().filter_map(|(&pc, i)| match &i.flow {
        Flow::Branch(c, t) if matches!(i.action, Action::Nop) => Some((pc, i, c, *t)),
        _ => None,
    });
    let (guard, first, cond, dst) = branches.next()?;
    let (back, last, repeat, head) = branches.next()?;
    if branches.next().is_some() || guard < fp.next || head <= guard || back <= head {
        return None;
    }
    let mut s = State::new(0, 32);
    s.regs[1..].fill(None);
    let mut pc = fp.next;
    while pc < guard {
        let i = g.map.get(&pc)?;
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        frame.compute(&mut s, i)?;
        pc = i.next;
    }
    let test = s.branch(first, cond)?;
    let K(bound @ 1..=65536) = test.b else {
        return None;
    };
    if test.a != Arg(0) || test.signed {
        return None;
    }
    let (base, mut pc) = match test.op {
        "<" => (dst, first.next),
        ">=" => (first.next, dst),
        _ => return None,
    };
    if frame.finish(s.clone(), base)? != Arg(0) || pc > head {
        return None;
    }
    while pc < head {
        let i = g.map.get(&pc)?;
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        frame.compute(&mut s, i)?;
        pc = i.next;
    }
    let acc = *saved.iter().find(|&&r| s.get(r) == Some(K(0)))?;
    let carry = *saved.iter().find(|&&r| r != acc)?;
    let initial = s.get(carry)?;
    // No implicit live-ins. An argument in W0 is only usable when
    // the back edge reestablishes it, as in the pre-subtracted form.
    let presub = initial != Arg(0);
    if presub && (decrease(&initial, bound).is_none() || s.get(0)? != Arg(0)) {
        return None;
    }
    let (a, v) = (Local(1, 0), Local(1, 1));
    s.regs.fill(None);
    s.flags = None;
    s.regs[acc as usize] = Some(a.clone());
    s.regs[carry as usize] = Some(initial.clone());
    if presub {
        s.regs[0] = Some(Arg(0));
    }
    let mut call = None;
    for (_, i) in g.map.range(head..back) {
        match i.flow {
            Flow::Next => frame.compute(&mut s, i)?,
            Flow::Call(t) if t == g.start && call.is_none() && i.indirect.is_none() => {
                call = Some(decrease(&s.get(0)?, bound)?);
                s.regs[..19].fill(None);
                s.regs[0] = Some(v.clone());
                s.flags = None;
            }
            _ => return None,
        }
    }
    let delta = call?;
    let rest = s.get(if presub { 0 } else { carry })?;
    let step = decrease(&rest, bound)?;
    let again = initial.map(
        &|x| {
            Some(if *x == Arg(0) {
                rest.clone()
            } else {
                x.clone()
            })
        },
        32,
    )?;
    if again != s.get(carry)? {
        return None;
    }
    let test = s.branch(last, repeat)?;
    if test.signed
        || test.a != rest
        || !matches!((test.op,&test.b),(">=",K(k)) if *k==bound)
            && !matches!((test.op,&test.b),(">",K(k)) if *k==bound-1)
    {
        return None;
    }
    let total = s.get(acc)?;
    let Bin(op @ (Add | Xor | Or), _, _) = total else {
        return None;
    };
    if total != simplify(op, a, v, 32)
        || frame.finish(s, last.next)? != simplify(op, total, rest, 32)
    {
        return None;
    }
    emit_fold(name, bound, delta, step, op)
}
