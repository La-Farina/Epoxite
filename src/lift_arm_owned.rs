//! Wrappers for out-of-line slice and allocation helpers. Resolve call
//! targets and prove the argument and result layout without symbol names.
use super::*;

pub(super) fn instruction(im: &Image, pc: u64) -> Option<(u32, Inst)> {
    let code = im.ranges.iter().find_map(|&(base, data, flags)| {
        if flags & 7 != 5 {
            return None;
        }
        data.get(usize::try_from(pc.checked_sub(base)?).ok()?..)?
            .get(..4)
    })?;
    Some((
        read(code, 0, 4)? as u32,
        arm::one(im, pc, code, &[None; 32])?,
    ))
}
fn save(i: &Inst, load: bool, off: i64, adjust: i64, regs: &[u8]) -> bool {
    normal(i)
        && matches!(&i.action,Action::Save{load:l,offset,adjust:a,regs:r}
        if (*l,*offset,*a)==(load,off,adjust) && r==regs)
}
fn mov(i: &Inst, d: u8, r: u8) -> bool {
    normal(i)
        && matches!(&i.action,Action::Assign(Some(dst),64,Bin(Or,a,b),false)
        if *dst==d && **a==K(0) && **b==RegIn(r))
}
fn sp_op(i: &Inst, d: u8, op: Math, k: u64) -> bool {
    normal(i)
        && matches!(&i.action,Action::Assign(Some(dst),64,Bin(o,a,b),false)
        if *dst==d && op==*o && **a==RegIn(31) && **b==K(k))
}
fn cmp(i: &Inst, w: u8, l: u8, r: E) -> bool {
    normal(i)
        && matches!(&i.action,Action::Assign(None,bits,Bin(Sub,a,b),true)
        if *bits==w && **a==RegIn(l) && **b==r)
}
fn branch(i: &Inst, k: u8, to: u64) -> bool {
    matches!(&i.flow,Flow::Branch(c,t) if condition(c)==Some(k) && *t==to)
}
fn zero(i: &Inst, r: u8) -> bool {
    normal(i)
        && (imm32(i, r) == Some(0)
            || matches!(&i.action,Action::Assign(Some(d),32,Bin(Or,a,b),false) if *d==r && **a==K(0) && **b==K(0)))
}

// The caller supplies the needle. The helper must reject a short slice,
// compare precisely the specified bytes, and turn equality into true.
fn prefix(im: &Image, g: &Graph) -> Option<Model> {
    let v = g.map.values().collect::<Vec<_>>();
    let [base, offset, len, jump] = &v[..] else {
        return None;
    };
    let Flow::Jump(start) = jump.flow else {
        return None;
    };
    if jump.indirect.is_some() || !normal(base) || !normal(offset) || !normal(len) {
        return None;
    }
    let pc = g.start;
    let pair = |at| Some(instruction(im, at)?.0);
    let addr = super::super::detail::select::address(pc, pair(pc)?, pair(pc.checked_add(4)?)?, 2)?;
    let bytes = read_only(im, addr, imm32(len, 3)?)?;
    let suffix = pair(start)? == 0xeb030028;
    let ops = (0..14)
        .map(|j| Some(instruction(im, start.checked_add(4 * j)?)?.1))
        .collect::<Option<Vec<_>>>()?;
    let [check, guard, no, short_ret, push, fp, left, right, n, call, test, flag, pop, ret] =
        &ops[..]
    else {
        return None;
    };
    let Flow::Call(target) = call.flow else {
        return None;
    };
    if !(if suffix {
        pair(start.checked_add(24)?)? == 0x8b080001
    } else {
        cmp(check, 64, 1, RegIn(3)) && mov(left, 1, 0)
    }) || !branch(guard, 3, short_ret.next)
        || !zero(no, 0)
        || !matches!(short_ret.flow, Flow::Return)
        || !save(push, false, -16, -16, &[29, 30])
        || !sp_op(fp, 29, Add, 0)
        || !mov(right, 0, 2)
        || !mov(n, 2, 3)
        || call.indirect.is_some()
        || !matches!(im.import_target(target, call)?.0, "memcmp" | "bcmp")
        || !cmp(test, 32, 0, K(0))
        || flag.predicate != Some((0, 4))
        || !normal(flag)
        || !save(pop, true, 0, 16, &[29, 30])
        || !matches!(ret.flow, Flow::Return)
    {
        return None;
    }
    let txt = paths::literal(&bytes);
    let op = if suffix { "ends_with" } else { "starts_with" };
    Some(Model::new(
        format!("(data: &[u8]) -> bool {{\n    data.{op}({txt})\n}}\n"),
        "length guard and equality comparison with a read-only byte pattern",
    ))
}

// Values tracked on one bounded allocation path. Stack and heap addresses
// are opaque tokens. No address arithmetic on those tokens is permitted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Num(u64),
    Out,
    Heap,
}
use Value::*;
fn num(v: Value) -> Option<u64> {
    if let Num(n) = v {
        Some(n)
    } else {
        None
    }
}

fn compare(k: u8, x: u64, y: u64) -> Option<bool> {
    Some(match k {
        2 => x < y,
        3 => x >= y,
        4 => x == y,
        5 => x != y,
        6 => x <= y,
        7 => x > y,
        _ => return None,
    })
}

// Evaluate only the known-size, nonzero allocation. Require an actual
// allocator path, a checked return pointer, and the expected tag, capacity
// and data pointer written into the caller's result slot.
pub(super) fn allocation(im: &Image, mut pc: u64, len: u64, stride: u64) -> Option<()> {
    let size = len.checked_mul(stride)?;
    let mut regs = [None; 32];
    for (r, value) in [len, 0, stride, stride].into_iter().enumerate() {
        regs[r] = Some(Num(value));
    }
    regs[8] = Some(Out);
    let mut flags = None;
    let mut slots = [None; 3];
    let mut saved = BTreeMap::new();
    let mut sp = 0i64;
    let mut visited = BTreeSet::new();
    let mut shim = false;
    let mut allocated = false;
    let mut checked = false;
    for _ in 0..64 {
        if !visited.insert(pc) {
            return None;
        }
        let (word, i) = instruction(im, pc)?;
        let get = |r: u8| {
            if r == 31 {
                Some(Num(0))
            } else {
                regs[r as usize]
            }
        };
        let val = |e: &E| match e {
            RegIn(r) => get(*r),
            K(k) => Some(Num(*k)),
            _ => None,
        };
        let d = (word & 31) as u8;
        let x = ((word >> 5) & 31) as u8;
        let y = ((word >> 16) & 31) as u8;
        pc = i.next;
        match &i.flow {
            Flow::Call(t) if i.indirect.is_none() => {
                if !shim
                    && (im.import_target(*t, &i).is_some_and(|(s, _)| rust_shim(s))
                        || matches!(instruction(im, *t)?.1.flow, Flow::Return))
                {
                    shim = true;
                    regs[..19].fill(None);
                } else {
                    if allocated || get(0) != Some(Num(size)) || get(1) != Some(Num(stride)) {
                        return None;
                    }
                    arm_alloc(im, &i, size, stride)?;
                    allocated = true;
                    regs[..19].fill(None);
                    regs[0] = Some(Heap);
                }
                flags = None;
            }
            Flow::Branch(c, t) => {
                let take = if let Action::Zero(r, 64, eq) = i.action {
                    match get(r)? {
                        Num(n) => (n == 0) == eq,
                        Heap => {
                            checked = true;
                            !eq
                        }
                        Out => return None,
                    }
                } else if word & 0x7e000000 == 0x36000000 {
                    let bit = ((word >> 26) & 32) | ((word >> 19) & 31);
                    let set = num(get(d)?)? & (1u64 << bit) != 0;
                    set == (word & (1 << 24) != 0)
                } else {
                    let (l, r) = flags?;
                    compare(condition(c)?, l, r)?
                };
                if take {
                    pc = *t
                }
            }
            Flow::Jump(t) if i.indirect.is_none() => pc = *t,
            Flow::Return
                if sp == 0
                    && saved.is_empty()
                    && allocated
                    && checked
                    && slots == [Some(Num(0)), Some(Num(len)), Some(Heap)] =>
            {
                return Some(())
            }
            Flow::Next => {
                if let Action::Save {
                    load,
                    offset,
                    adjust,
                    regs: ref rs,
                } = i.action
                {
                    let off = sp.checked_add(offset)?;
                    let next = sp.checked_add(adjust)?;
                    if !(-512..=0).contains(&next) {
                        return None;
                    }
                    for (j, &r) in rs.iter().enumerate() {
                        let addr = off + 8 * j as i64;
                        if !(19..=30).contains(&r)
                            || addr < sp.min(next)
                            || addr > -8
                            || addr % 8 != 0
                        {
                            return None;
                        }
                        if load {
                            if saved.remove(&addr) != Some(r) {
                                return None;
                            }
                            regs[r as usize] = None;
                        } else if saved.insert(addr, r).is_some() {
                            return None;
                        }
                    }
                    sp = next;
                } else if let Some((base, off, a, b)) = i.pair_write {
                    if get(base)? != Out || off != 8 || !checked || slots[1].is_some() {
                        return None;
                    }
                    slots[1] = Some(get(a)?);
                    slots[2] = Some(get(b)?);
                } else if let Some((base, 0, 64, ref src)) = i.store {
                    if get(base)? != Out || !checked || slots[0].is_some() {
                        return None;
                    }
                    slots[0] = Some(val(src)?);
                } else if sp_op(&i, 29, Add, 0) && sp < 0 {
                    regs[29] = None;
                } else if matches!(word & 0xffe0fc00, 0x9bc07c00 | 0x9b007c00) && d < 29 {
                    let p = u128::from(num(get(x)?)?) * u128::from(num(get(y)?)?);
                    regs[d as usize] = Some(Num(if word & 0x00800000 != 0 {
                        (p >> 64) as u64
                    } else {
                        p as u64
                    }));
                } else {
                    match &i.action {
                        Action::Assign(None, 64, Bin(Sub, l, r), true) => {
                            flags = Some((num(val(l)?)?, num(val(r)?)?))
                        }
                        Action::Assign(Some(dst @ 0..=28), w @ (32 | 64), e, false) => {
                            let v = match e {
                                Bin(Or, l, r) if **l == K(0) => val(r)?,
                                Bin(Sub, l, r) => Num(num(val(l)?)?.wrapping_sub(num(val(r)?)?)),
                                _ => val(e)?,
                            };
                            regs[*dst as usize] = Some(if *w == 32 {
                                Num(num(v)? & 0xffff_ffff)
                            } else {
                                v
                            });
                        }
                        Action::Nop if i.text.is_empty() => (),
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    None
}

fn result_buffer(im: &Image, g: &Graph) -> Option<Model> {
    let v = g.map.values().collect::<Vec<_>>();
    let [frame, save_fp, save_out, fp, out, slot, count, clear, align, width, call, result, test, guard, page, address, ptr, load, length, pair, copy, set_len, pop_fp, pop_out, drop, ret, err, trap] =
        &v[..]
    else {
        return None;
    };
    let Flow::Call(target) = call.flow else {
        return None;
    };
    let n = imm32(count, 0)?;
    let stride = imm32(align, 2)?;
    // A single Q load/store initializes exactly 16 bytes.
    if !matches!(stride, 1 | 2 | 4 | 8)
        || n * stride != 16
        || imm32(width, 3) != Some(stride)
        || !v
            .iter()
            .enumerate()
            .all(|(j, i)| matches!(j, 10 | 13 | 25 | 27) || normal(i))
        || !sp_op(frame, 31, Sub, 64)
        || !save(save_fp, false, 32, 0, &[29, 30])
        || !save(save_out, false, 48, 0, &[19])
        || !sp_op(fp, 29, Add, 32)
        || !mov(out, 19, 8)
        || !sp_op(slot, 8, Add, 8)
        || !zero(clear, 1)
        || call.indirect.is_some()
        || !save(result, true, 8, 0, &[8, 0])
        || !cmp(test, 64, 8, K(1))
        || !branch(guard, 4, ret.next)
        || !save(ptr, true, 24, 0, &[8])
        || !matches!(&page.action, Action::Assign(Some(9), 64, K(_), false))
        || !matches!(&address.action,Action::Assign(Some(9),64,Bin(Add,l,r),false) if **l==RegIn(9) && matches!(**r,K(_)))
        || imm32(length, 9) != Some(n)
        || pair.pair_write != Some((19, 0, 0, 8))
        || !matches!(set_len.store, Some((19, 16, 64, RegIn(9))))
        || !save(pop_fp, true, 32, 0, &[29, 30])
        || !save(pop_out, true, 48, 0, &[19])
        || !sp_op(drop, 31, Add, 64)
        || !matches!(ret.flow, Flow::Return)
        || !save(err, true, 24, 0, &[1])
        || !matches!(&trap.flow,Flow::Stop(s) if s.starts_with("no return at"))
        || !matches!(instruction(im, err.next)?.1.flow, Flow::Call(_))
    {
        return None;
    }
    let (reg, addr) = load.const_vector?;
    if copy.save_vector != Some((reg, 8, 0)) {
        return None;
    }
    let bytes = read_only(im, addr, 16)?;
    allocation(im, target, n, stride)?;
    finish_typed(bytes.into_iter().map(Some).collect(), stride)
}
pub(super) fn recover(im: &Image, g: &Graph) -> Option<Model> {
    if im.abi != 0 || im.b.raw || im.b.truncated || !im.unlinked.is_empty() {
        return None;
    }
    match g.map.len() {
        4 => prefix(im, g),
        28 => result_buffer(im, g),
        _ => None,
    }
}
