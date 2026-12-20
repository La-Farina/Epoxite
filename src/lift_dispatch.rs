// Recover nested decisions over one u32. Split its whole domain at every
// reachable comparison. No samples, symbol hints or guessed table sizes.
use super::*;

pub(super) fn cases(input: &[(u32, u32, u32)], default: u32) -> Option<String> {
    let mut arms = BTreeMap::<u32, Vec<String>>::new();
    for &(lo, hi, value) in input {
        if value == default {
            continue;
        }
        arms.entry(value).or_default().push(if lo == hi {
            lo.to_string()
        } else {
            format!("{lo}..={hi}")
        })
    }
    if arms.is_empty() {
        return None;
    }
    let mut body = String::from("match x {\n");
    let mut written = BTreeSet::new();
    for &(_, _, v) in input {
        if v != default && written.insert(v) {
            writeln!(body, "        {} => {v},", arms.get(&v)?.join(" | ")).ok()?;
        }
    }
    write!(body, "        _ => {default},\n    }}").ok()?;
    Some(word(body))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Input,
    Constant(u32),
}
use Value::*;
fn condition(a: u32, b: u32, cc: u32) -> Option<bool> {
    Some(match cc {
        0 => a == b,
        1 => a != b,
        2 => a >= b,
        3 => a < b,
        8 => a > b,
        9 => a <= b,
        10 => (a as i32) >= (b as i32),
        11 => (a as i32) < (b as i32),
        12 => (a as i32) > (b as i32),
        13 => (a as i32) <= (b as i32),
        _ => return None,
    })
}
fn imm_cmp(op: u32) -> Option<u32> {
    if op & 0xff80001f != 0x7100001f {
        return None;
    }
    Some(imm12(op) << if op & 0x400000 != 0 { 12 } else { 0 })
}
fn trace(a: &[u32], x: u32) -> Option<u32> {
    let mut regs = [None; 32];
    regs[0] = Some(Input);
    regs[31] = Some(Constant(0));
    let mut flags = None;
    let mut pc = 0usize;
    for _ in 0..a.len() {
        let op = *a.get(pc)?;
        let d = wreg(op, 0) as usize;
        let l = wreg(op, 5) as usize;
        let r = wreg(op, 16) as usize;
        if op == 0xd65f03c0 {
            let Constant(result) = regs[0]? else {
                return None;
            };
            return Some(result);
        }
        if let Some(k) = imm_cmp(op) {
            if regs[l] != Some(Input) {
                return None;
            }
            flags = Some(k);
        } else if op & 0xff000010 == 0x54000000 {
            let off = ((op as i32) << 8) >> 13;
            if off <= 0 {
                return None;
            }
            if condition(x, flags?, op & 15)? {
                pc = pc.checked_add(off as usize)?;
                continue;
            }
        } else if op & 0xfc000000 == 0x14000000 {
            let off = op & 0x3ffffff;
            if off == 0 {
                return None;
            }
            pc = pc.checked_add(off as usize)?;
            continue;
        } else {
            if d > 17 {
                return None;
            }
            let v = if op & 0xffe0ffe0 == 0x2a0003e0 {
                regs[r]?
            } else if op & 0xffe00000 == 0x52800000 {
                Constant(imm16(op))
            } else if op & 0xffe00800 == 0x1a800000 {
                if condition(x, flags?, (op >> 12) & 15)? {
                    regs[l]?
                } else if op & 0x400 == 0 {
                    regs[r]?
                } else {
                    let Constant(v) = regs[r]? else { return None };
                    Constant(v.wrapping_add(1))
                }
            } else {
                return None;
            };
            regs[d] = Some(v)
        }
        pc += 1;
    }
    None
}
pub(super) fn arm(a: &[u32]) -> Option<String> {
    if !(5..=96).contains(&a.len()) {
        return None;
    }
    let mut cuts = BTreeSet::from([0, 1u64 << 31, 1u64 << 32]);
    let mut tests = 0;
    for &op in a {
        if let Some(k) = imm_cmp(op) {
            tests += 1;
            cuts.extend([k as u64, k as u64 + 1]);
        }
    }
    if !(2..=32).contains(&tests) {
        return None;
    }
    let cuts = cuts.into_iter().collect::<Vec<_>>();
    let mut spans = Vec::<(u32, u32, u32)>::new();
    for w in cuts.windows(2) {
        let start = w[0] as u32;
        let stop = (w[1] - 1) as u32;
        // The only data-dependent operations allowed in trace are the
        // predicates above. They are constant across this entire interval.
        let v = trace(a, start)?;
        if let Some(last) = spans.last_mut().filter(|last| last.2 == v) {
            last.1 = stop
        } else {
            spans.push((start, stop, v))
        }
    }
    if spans.len() < 3 {
        return None;
    }
    cases(&spans, spans.iter().max_by_key(|(l, h, _)| h - l)?.2)
}

// Indexed PC-relative switch. Load offsets from immutable data and follow
// each target to a return. A secondary equality test outside the main table
// is admitted only if it cannot alias a table index.
pub(super) fn table(mut c: Code, im: &Image, base: u64) -> Option<String> {
    let init = c.imm32(0)?;
    c.expect(&[0x8d, 0x4f])?;
    let first = (c.u8()? as i8 as u32).wrapping_neg();
    c.expect(&[0x83, 0xf9])?;
    let span = c.u8()? as u32;
    if !(1..=63).contains(&span) {
        return None;
    }
    let last = first.checked_add(span)?;
    let miss = c.jump(0x77)?;
    c.expect(&[0x48, 0x8d, 0x15])?;
    let delta = c.u32()? as i32;
    let table = base
        .checked_add(c.at as u64)?
        .checked_add_signed(delta.into())?;
    c.expect(&[0x48, 0x63, 0x0c, 0x8a, 0x48, 1, 0xd1, 0xff, 0xe1])?;
    let entry = c.at;
    if miss < entry {
        return None;
    }
    let mut slow = c;
    slow.at = miss;
    let extra = if slow.bytes.get(miss) == Some(&0xc3) {
        None
    } else {
        let k = threshold(&mut slow)?;
        if (first..=last).contains(&k) {
            return None;
        }
        Some(k)
    };
    let run = |at: usize, x: u32| -> Option<u32> {
        if at < entry || at >= c.bytes.len() {
            return None;
        }
        let mut p = c;
        p.at = at;
        let mut result = init;
        for _ in 0..6 {
            if p.matches(&[0xc3]) {
                return Some(result);
            }
            if p.at == miss {
                let key = threshold(&mut p)?;
                let other = p.jump(0x75)?;
                if x != key {
                    p.at = other
                }
            } else if p.matches(&[0xb8]) {
                result = p.u32()?
            } else if p.matches(&[0x31, 0xc0]) {
                result = 0
            } else {
                return None;
            }
        }
        None
    };
    let default = run(miss, extra.unwrap_or(0).wrapping_add(1))?;
    let mut entries = Vec::new();
    for n in 0..=span {
        let at = table.checked_add(n as u64 * 4)?;
        let offset = im.constant(at, 4)? as i32;
        let dst = table.checked_add_signed(offset.into())?.checked_sub(base)?;
        let k = first + n;
        entries.push((k, k, run(usize::try_from(dst).ok()?, k)?))
    }
    if let Some(k) = extra {
        entries.push((k, k, run(miss, k)?))
    }
    cases(&entries, default)
}

// A self call on n-1 followed by an n-=2 loop, with equal base cases.
// This recurrence is equivalent to an iterative two-register sequence.
pub(super) fn recurrence(base: u32) -> String {
    scalar("n: u32","u32",format!("let (mut a, mut b) = ({base}u32, {base}u32);\n    for _ in 0..n {{\n        (a, b) = (b, a.wrapping_add(b));\n    }}\n    a"))
}
pub(super) fn recur_x86(mut c: Code) -> Option<String> {
    c.expect(&[0x41, 0x56, 0x53, 0x50])?;
    let base = c.imm32(3)?;
    c.expect(&[0x83, 0xff, 2])?;
    let exit = c.jump(0x72)?;
    c.expect(&[0x41, 0x89, 0xfe, 0x31, 0xdb])?;
    c.pad();
    let head = c.at;
    c.expect(&[0x41, 0x8d, 0x7e, 0xff, 0xe8])?;
    if c.rel(true)? != 0 {
        return None;
    }
    c.expect(&[0x41, 0x83, 0xc6, 0xfe, 0x01, 0xc3, 0x41, 0x83, 0xfe, 1])?;
    if c.jump(0x77)? != head {
        return None;
    }
    let increment = if c.matches(&[0xff, 0xc3]) {
        1
    } else {
        c.expect(&[0x83, 0xc3])?;
        c.u8()? as i8 as u32
    };
    if increment != base {
        return None;
    }
    c.check(exit)?;
    c.expect(&[0x89, 0xd8, 0x48, 0x83, 0xc4, 8, 0x5b, 0x41, 0x5e, 0xc3])?;
    c.finish()?;
    Some(recurrence(base))
}
pub(super) fn recur_arm(a: &[u32]) -> Option<String> {
    let [0x7100081f, 0x54000062, base, 0xd65f03c0, 0xf81e0ffe, 0xa9014ff4, 0x2a0003f3, 0x2a1f03f4, 0x51000660, 0x97fffff7, 0x51000a73, 0x0b140014, 0x7100067f, 0x54ffff68, add, 0xa9414ff4, 0xf84207fe, 0xd65f03c0] =
        *a
    else {
        return None;
    };
    if base & !0x1fffe0 != 0x52800000 || add & !0x3ffc00 != 0x11000280 || imm16(base) != imm12(add)
    {
        return None;
    }
    Some(recurrence(imm16(base)))
}
