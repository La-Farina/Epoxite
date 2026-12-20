//! Recover a decision tree after unsigned remainder lowering. Prove the
//! divisor using the reciprocal and product, then enumerate its entire
//! residue domain. The data value x stays symbolic on every path.
use super::*;

struct Prefix {
    at: usize,
    divisor: u32,
    residue: usize,
    input: usize,
    copy: usize,
    bias: u32,
}

fn arm(a: &[u32]) -> Option<Prefix> {
    let &[lo, 0x2a0003e8, hi, 0x9ba97c09, shift, ref rest @ ..] = a else {
        return None;
    };
    if lo & !0x1fffe0 != 0x52800009 || hi & !0x1fffe0 != 0x72a00009 {
        return None;
    }
    let s = (shift >> 16) & 63;
    let divisor = reciprocal(imm16(lo) | (imm16(hi) << 16), s as u8)?;
    if divisor > 32 || !(divisor - 1).is_power_of_two() {
        return None;
    }
    let k = (divisor - 1).trailing_zeros();
    let at = match rest {
        [mul, 0x4b090009, ..]
            if shift & !0x3f0000 == 0xd340fd29 && *mul == 0x0b090129 | (k << 10) =>
        {
            28
        }
        // A second use of the original product can supply the unscaled
        // quotient. Both right shifts must have exactly the same distance.
        [lsl, add, 0x4b090009, ..]
            if k > 0
                && shift & !0x3f0000 == 0xd340fd2a
                && *lsl == 0x5300014a | ((32 - k) << 16) | ((31 - k) << 10)
                && *add == 0x8b490149 | (s << 10) =>
        {
            32
        }
        _ => return None,
    };
    Some(Prefix {
        at,
        divisor,
        residue: 9,
        input: 0,
        copy: 8,
        bias: 0,
    })
}

fn x86(mut c: Code) -> Option<Prefix> {
    let bias = if c.matches(&[0x8d, 0x47]) {
        c.u8()? as i8 as u32
    } else if c.matches(&[0x89, 0xf8]) {
        0
    } else {
        c.expect(&[0x8d, 0x87])?;
        c.u32()?
    };
    c.expect(&[0x89, 0xf9, 0xba])?;
    let m = c.u32()?;
    c.expect(&[0x48, 0x0f, 0xaf, 0xd1, 0x48, 0xc1, 0xea])?;
    let divisor = reciprocal(m, c.u8()?)?;
    c.expect(&[0x8d, 0x14])?;
    let sib = c.u8()?;
    if sib & 63 != 0x12 || divisor != 1 + (1 << (sib >> 6)) {
        return None;
    }
    c.expect(&[0x89, 0xf9, 0x29, 0xd1])?;
    Some(Prefix {
        at: c.at,
        divisor,
        residue: 1,
        input: 7,
        copy: 0,
        bias,
    })
}

fn path(g: &Graph, abi: u8, p: &Prefix, r: u32) -> Option<String> {
    let mut pc = g.start.checked_add(p.at as u64)?;
    let mut state = State::new(abi, 32);
    state.regs.fill(None);
    state.regs[p.input] = Some(Arg(0));
    state.regs[p.copy] = Some(simplify(Add, Arg(0), K(u64::from(p.bias)), 32));
    state.regs[p.residue] = Some(K(u64::from(r)));
    for _ in 0..32 {
        let i = g.map.get(&pc)?;
        if i.indirect.is_some()
            || i.load.is_some()
            || i.vector.is_some()
            || i.written.iter().any(|&d| {
                if abi == 0 {
                    d >= 18
                } else {
                    !matches!(d,0..=2|6..=11)
                }
            })
        {
            return None;
        }
        pc = match &i.flow {
            Flow::Next if matches!(i.action, Action::Assign(_, 32, ..)) => {
                state.run(i)?;
                if i.written
                    .iter()
                    .any(|&d| state.get(d).is_none_or(|v| v.size() > 48))
                {
                    return None;
                }
                i.next
            }
            Flow::Branch(cond, t)
                if *t > pc && matches!(i.action, Action::Nop | Action::Zero(..)) =>
            {
                let test = state.branch(i, cond)?;
                let (K(a), K(b)) = (test.a, test.b) else {
                    return None;
                };
                let key = |v: u64| {
                    if test.signed {
                        v as i32 as i64
                    } else {
                        v as u32 as i64
                    }
                };
                let (x, y) = (key(a), key(b));
                let take = match test.op {
                    "==" => x == y,
                    "!=" => x != y,
                    "<" => x < y,
                    "<=" => x <= y,
                    ">" => x > y,
                    ">=" => x >= y,
                    _ => return None,
                };
                if take {
                    *t
                } else {
                    i.next
                }
            }
            Flow::Jump(t) if *t > pc && matches!(i.action, Action::Nop) && i.text.is_empty() => *t,
            Flow::Return if matches!(i.action, Action::Nop) => {
                let mut printer = Printer {
                    w: 32,
                    labels: BTreeMap::new(),
                    used: BTreeSet::new(),
                };
                return printer.value(&state.get(0)?, false);
            }
            _ => return None,
        };
    }
    None
}

pub(super) fn infer(g: &Graph, abi: u8, c: Code) -> Option<String> {
    if c.bytes.len() > 256 || !g.map.values().any(|i| matches!(i.flow, Flow::Branch(..))) {
        return None;
    }
    let p = match abi {
        0 => arm(&c
            .bytes
            .get(..32)?
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect::<Vec<_>>())?,
        1 => x86(c)?,
        _ => return None,
    };
    let values = (0..p.divisor)
        .map(|r| path(g, abi, &p, r))
        .collect::<Option<Vec<_>>>()?;
    let default = values.last()?;
    if values.iter().all(|v| v == default) || values.iter().map(String::len).sum::<usize>() > 2048 {
        return None;
    }
    Some(cases::cases(
        &format!("x % {}", p.divisor),
        &values,
        default,
    ))
}
