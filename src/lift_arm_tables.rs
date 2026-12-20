//! Inference for short callers of outlined Rust collection operations.
//! Never classify a structure on a field offset alone. Require a consistent
//! iterator, key comparison, bucket or node layout and destruction path.
//! These are structural signatures of a particular standard library ABI.
//! They do not prove equivalence of the allocator or of every library helper.
use super::*;
fn require(ok: bool) -> Option<()> {
    ok.then_some(())
}
fn body(im: &Image, p: u64) -> Option<Vec<u32>> {
    let f = im.b.funcs.iter().find(|f| f.address == p)?;
    require(f.size % 4 == 0 && (4..=2048).contains(&f.size))?;
    fetch(im, p, f.size / 4)
}
fn contains(v: &[u32], seq: &[u32]) -> bool {
    v.windows(seq.len()).any(|x| x == seq)
}
fn count(v: &[u32], mask: u32, op: u32) -> usize {
    v.iter().filter(|x| **x & mask == op).count()
}
fn calls(p: u64, v: &[u32]) -> Option<Vec<u64>> {
    v.iter()
        .enumerate()
        .filter(|(_, i)| **i >> 26 == 37)
        .map(|(i, _)| dest(p, v, i))
        .collect()
}
fn free(im: &Image, p: u64) -> Option<()> {
    imported(im, tail(im, p)?, "free")
}

// Hashbrown scans control bytes and tests the referenced u32 for equality
// before inserting a pointer at the end of the selected bucket. A second
// word stores the enumeration index in a map. Reject transformed keys.
fn extend(im: &Image, p: u64, map: bool) -> Option<()> {
    let v = body(im, p)?;
    let stride = if map { 16 } else { 8 };
    let off = (512 - stride) << 12;
    let key = v
        .windows(2)
        .find_map(|s| {
            let reg = s[0] & 31;
            (s[0] & !0x1f03ff == 0x8b000800 && s[1] & !31 == 0xb9400000 | (reg << 5)).then_some(reg)
        })
        .or_else(|| {
            // With the hasher outlined the reference is passed to the call.
            v.iter()
                .find_map(|i| (i & !0x1f03ff == 0x8b000800).then_some(i & 31))
        })?;
    require(v.contains(&(0xb9400010 | (key << 5))))?;
    require(v.windows(4).any(|s| {
        let r = s[0] & 31;
        s[0] == 0xf8400000 | off | (r << 5) | r
            && s[1] == 0xb9400000 | (r << 5) | r
            && s[2] == 0x6b00021f | (r << 16)
            && s[3] & 0xff00001f == 0x54000000
    }))?;
    require(v.iter().any(|i| i & !0x3e0 == 0xf8000000 | off | key))?;
    if map {
        require(v.iter().any(|i| i & !0x3ff == 0xf81f8000))?;
    }
    require(
        count(&v, !0x1f03ff, 0x2e208c00) >= 2
            && count(&v, !0x1f03ff, 0x38206800) >= 1
            && count(&v, !0x3ff, 0x39002000) >= 1
            && count(&v, !0x1f03ff, 0x38606800) >= 1,
    )?;
    let targets = calls(p, &v)?;
    // Reservation before iteration and growth in the loop share a helper.
    require(
        (2..=3).contains(&targets.len())
            && targets[targets.len() - 1] == targets[targets.len() - 2],
    )?;
    Some(())
}
fn check_drop(im: &Image, p: u64, map: bool) -> Option<()> {
    let f = fetch(im, p, 12)?;
    let [0xf9400408, 0xb4000148, scale, extra, 0x540000e0, shift, 0xf9400009, 0x52800102, 0xcb080128, base, b, RET] =
        f[..]
    else {
        return None;
    };
    require(
        (scale, extra, shift, base)
            == if map {
                (0x8b081109, 0xb1006521, 0xd37ced08, 0xd1004100)
            } else {
                (0x8b080d09, 0xb1004521, 0xd37df108, 0xd1002100)
            },
    )?;
    free(im, target(at(p, 10)?, b, false)?)
}
// A linker may relax ADRP + ADD to NOP + ADR. In the first form
// the page is relative to instruction one. In the second the offset
// starts at instruction two, even across a page boundary. An address
// in a data segment is required for each template and panic location.
fn data_ref(im: &Image, pc: u64, op: u32, add: u32, reg: u32, bytes: usize) -> Option<u64> {
    let addr = select::address(pc, op, add, reg)?;
    require(addr % 8 == 0)?;
    im.ranges.iter().find_map(|&(base, data, flags)| {
        if flags & 4 == 0 {
            return None;
        }
        let start = usize::try_from(addr.checked_sub(base)?).ok()?;
        data.get(start..start.checked_add(bytes)?)?;
        Some(addr)
    })
}
fn empty_table(im: &Image, pc: u64, op: u32, add: u32, reg: u32) -> Option<()> {
    // The control pointer may be relocated. The other three words
    // are the bucket mask, growth remaining, and item count.
    let addr = data_ref(im, pc, op, add, reg, 32)?;
    for delta in [8, 16, 24] {
        require(im.literal(addr.checked_add(delta)?, 8)? == 0)?;
    }
    Some(())
}
fn cold_paths(im: &Image, pc: u64, cold: &[u32]) -> Option<()> {
    if cold.is_empty() {
        return Some(());
    }
    require(cold.len() == 6)?;
    data_ref(im, pc, cold[0], cold[1], 0, 24)?;
    data_ref(im, at(pc, 3)?, cold[3], cold[4], 0, 24)?;
    let handler = dest(pc, cold, 2)?;
    require(handler == dest(pc, cold, 5)?)?;
    fetch(im, handler, 1)?;
    Some(())
}
// Some builds move the TLS lookup into a separate call. It returns the
// address of the two words, unlike the helper returning a pair by value.
// The initialized and lazy paths must both return the same slot.
fn seed_slot(im: &Image, pc: u64) -> Option<()> {
    let v = body(im, pc)?;
    let [0xa9be7bfd, 0xf9000bf3, 0x910003fd, hi, lo, 0xd53bd049, 0x8b080133, 0x39404268, 0x360000a8, 0xaa1303e0, 0xf9400bf3, 0xa8c27bfd, RET, 0xaa0003e1, 0xaa1303e0, _, exit @ ..] =
        v.as_slice()
    else {
        return None;
    };
    // MOVZ/MOVK encode the linked TLS offset, never an absolute pointer.
    require(hi & !0x1fffe0 == 0xd2a00008 && lo & !0x1fffe0 == 0xf2800008)?;
    require(matches!(exit, [0x17fffff9] | [0xf9400bf3, 0xa8c27bfd, RET]))?;
    let init = dest(pc, &v, 15)?;
    let init_code = body(im, init)?;
    fetch(im, default_loader(init, &init_code)?, 1)?;
    Some(())
}

// The caller passes a null optional initializer. Check the two reachable
// paths. The size of the skipped Some arm can change across toolchains.
fn default_loader(pc: u64, code: &[u32]) -> Option<u64> {
    let [0x39404008, ready, absent, _, rest @ ..] = code else {
        return None;
    };
    // TBNZ w8,#0 to the final ret. CBZ x1 to the default path.
    require(ready & !0x7ffe0 == 0x37000008 && absent & !0xffffe0 == 0xb4000001)?;
    let ret = 1 + ((ready >> 5) & 0x3fff) as usize;
    let start = 2 + ((absent >> 5) & 0x7ffff) as usize;
    require(ret == code.len() - 1 && start >= 4)?;
    let path = rest.get(start - 4..)?;
    let [0xa9be7bfd, 0xf9000bf3, 0x910003fd, 0xaa0003f3, _, 0xaa0003e8, 0xaa1303e0, 0xf9400bf3, 0xa8c27bfd, 0xa9000408, 0x52800028, 0x39004008, RET] =
        path
    else {
        return None;
    };
    dest(pc, code, start + 4)
}

// Track the values that reach the stack argument, independently of
// instruction scheduling and temporary scalar/vector register numbers.
// x0 points at TLS until it is replaced by sp. x19/x20 remain the start
// and end. The only other writable address is the known stack frame.
fn map_setup(im: &Image, pc: u64, ops: &[u32]) -> Option<()> {
    #[derive(Copy, Clone, PartialEq, Eq)]
    enum Value {
        Unknown,
        Template,
        Low,
        High,
        Pair,
        Next,
        Table0,
        Table1,
    }
    use Value::*;
    let (mut x, mut q) = ([Unknown; 18], [Unknown; 8]);
    let (mut args, mut slice, mut zero) = (false, false, false);
    let (mut bumped, mut output, mut state, mut table) = (false, false, false, false);
    let mut i = 0;
    while let Some(&op) = ops.get(i) {
        let dst = (op & 31) as usize;
        let src = ((op >> 5) & 31) as usize;
        let other = ((op >> 10) & 31) as usize;
        let scratch = |r| (8..18).contains(&r);
        let fresh = !output && !bumped;
        match op {
            0xd10063a1 if !args => args = true,   // x1 = fp - 24
            0xa93ed3b3 if !slice => slice = true, // [fp-24, fp-16] = start,end
            0xf81f83bf if !zero => zero = true,   // [fp-8] = initial index
            0x910003e0 if bumped && !output => output = true,
            _ if op == 0xd503201f || op & 0x9f000000 == 0x90000000 => {
                let add = *ops.get(i + 1)?;
                let r = (add & 31) as usize;
                require(scratch(r))?;
                empty_table(im, at(pc, i)?, op, add, r as u32)?;
                x[r] = Template;
                i += 1;
            }
            // Load/store the two halves of the empty RawTable.
            _ if op & !0x7fff == 0xad400000 => {
                require(x.get(src) == Some(&Template) && dst != other)?;
                *q.get_mut(dst)? = Table0;
                *q.get_mut(other)? = Table1;
            }
            _ if op & !0x7c1f == 0xad0003e0 && !table => {
                require(q.get(dst) == Some(&Table0) && q.get(other) == Some(&Table1))?;
                table = true;
            }
            // Scalar pair and 128-bit copies are interchangeable here.
            _ if op & !0x7c1f == 0xa9400000 && fresh => {
                require(scratch(dst) && scratch(other) && dst != other)?;
                x[dst] = Low;
                x[other] = High;
            }
            _ if op & !31 == 0xf9400000 && fresh && scratch(dst) => x[dst] = Low,
            _ if op & !31 == 0x3dc00000 && fresh => *q.get_mut(dst)? = Pair,
            _ if op & !0x3ff == 0x91000400 && scratch(dst) && fresh => {
                require(x.get(src) == Some(&Low))?;
                x[dst] = Next;
            }
            _ if op & !31 == 0xf9000000 && fresh => {
                require(x.get(dst) == Some(&Next))?;
                bumped = true;
            }
            _ if op & !0x7c1f == 0xa90203e0 && !state => {
                require(x.get(dst) == Some(&Low) && x.get(other) == Some(&High))?;
                state = true;
            }
            _ if op & !31 == 0x3d800be0 && !state => {
                require(q.get(dst) == Some(&Pair))?;
                state = true;
            }
            _ => return None,
        }
        i += 1;
    }
    require(args && slice && zero && bumped && output && state && table)
}

// Load the item count into x20 and the remaining growth into x19.
// The result must be their sum after releasing the table.
fn outlined_map(im: &Image, pc: u64, a: &[u32]) -> Option<[u64; 3]> {
    let rest = a.strip_prefix(&[
        0xd101c3ff, 0xa9057bfd, 0xa9064ff4, 0x910143fd, 0xaa0003f3, // saved start
        0x8b010814, // end = start + length * sizeof(u32)
        0xaa1f03e0, // default lazy initializer
    ])?;
    let [_, setup @ .., _, 0xa940cfe9, 0xf9400ff4, 0xb4000149, 0xd37ced28, 0x8b090109, 0xb1006521, 0x540000c0, 0xf94003e9, 0x52800102, 0xcb080128, 0xd1004100, _, 0x8b130280, 0xa9464ff4, 0xa9457bfd, 0x9101c3ff, RET] =
        rest
    else {
        return None;
    };
    map_setup(im, at(pc, 8)?, setup)?;
    Some([
        dest(pc, a, 7)?,
        dest(pc, a, 8 + setup.len())?,
        dest(pc, a, a.len() - 6)?,
    ])
}

fn hash(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    // Check both the tuple of iterator arguments and the projection of
    // RawTable after extension. Capacity is items + growth_left.
    let map = a.contains(&0x8b130280);
    let list = calls(pc, a)?;
    let &[first, second, third] = list.as_slice() else {
        return None;
    };
    if a.starts_with(&[0xd101c3ff]) {
        require(map && outlined_map(im, pc, a)? == [first, second, third])?;
        seed_slot(im, first)?;
        extend(im, second, true)?;
        free(im, third)?;
    } else if a.starts_with(&[
        0xd10203ff, 0xa9067bfd, 0xa9074ff4, 0x910183fd, 0xaa0003f3, 0x8b010814,
    ]) {
        let [seed_page, seed, _, table_page, empty, 0xa90507e0, 0xad400500, 0x9100c3e0, args @ .., 0xad0187e0, _, 0xad4183e1, 0x910003e0, 0x3dc017e2, 0xad0003e1, read, 0x3d800be2, _, ret, 0xa9474ff4, 0xa9467bfd, 0x910203ff, RET] =
            &a[6..]
        else {
            return None;
        };
        data_ref(im, at(pc, 6)?, *seed_page, *seed, 0, 8)?;
        empty_table(im, at(pc, 9)?, *table_page, *empty, 8)?;
        require(if map {
            args == [0x910003e1, 0xa90053f3, 0xf9000bff]
                && *read == 0xa9414ff4
                && *ret == 0x8b130280
        } else {
            args == [0xaa1303e1, 0xaa1403e2] && *read == 0xf9400ff3 && *ret == 0xaa1303e0
        })?;
        body(im, first)?;
        check_drop(im, third, map)?;
        extend(im, second, map)?;
    } else {
        let prefix = if map {
            [0xd10203ff, 0xa9057bfd, 0xf90033f5, 0xa9074ff4, 0x910143fd]
        } else {
            [0xd10183ff, 0xa9037bfd, 0xf90023f5, 0xa9054ff4, 0x9100c3fd]
        };
        let v = a.strip_prefix(&prefix)?;
        let (slow, idx) = match (map, v) {
            (
                false,
                [0xd2a00009, 0xd53bd048, 0x8b010802, tls, 0xaa0003f3, 0x8b090114, 0x39404288, 0x7100051f, 0x540003c1, 0xa9400680, page, adr, 0x91000408, 0xad400520, 0xa90207e0, 0x910003e0, 0xaa1303e1, 0xf9000288, 0xad0007e0, _, ..],
            ) if tls & !0x1fffe0 == 0xf2800009
                && empty_table(im, at(pc, 15)?, *page, *adr, 9).is_some() =>
            {
                (false, 25)
            }
            (
                true,
                [0xd2a00009, 0xd53bd048, 0x8b010813, tls, 0x8b090114, 0x39404288, 0x7100051f, 0x54000401, 0xa9400688, page, adr, 0x91000509, 0xad400540, 0xa90207e8, 0xa93ecfa0, 0x910003e0, 0xd10063a1, 0xf9000289, 0xad0007e0, 0xf81f83bf, _, ..],
            ) if tls & !0x1fffe0 == 0xf2800009
                && empty_table(im, at(pc, 14)?, *page, *adr, 10).is_some() =>
            {
                (false, 26)
            }
            (
                false,
                [0xd2a00008, 0x8b010802, 0xaa0003f3, tls, 0xd53bd049, 0x8b080134, 0x39404288, 0x360004e8, page, adr, 0x910003e0, 0xad400500, 0xaa1303e1, 0xa9402289, 0xad0007e0, 0x9100052a, 0xa90223e9, 0xf900028a, _, ..],
            ) if tls & !0x1fffe0 == 0xf2800008
                && empty_table(im, at(pc, 13)?, *page, *adr, 8).is_some() =>
            {
                (true, 24)
            }
            (
                true,
                [0xd2a00008, 0x8b010813, tls, 0xd53bd049, 0x8b080134, 0x39404288, 0x36000528, page, adr, 0xa93ecfa0, 0xad400500, 0x910003e0, 0xa9402289, 0xd10063a1, 0xf81f83bf, 0xad0007e0, 0x9100052a, 0xa90223e9, 0xf900028a, _, ..],
            ) if tls & !0x1fffe0 == 0xf2800008
                && empty_table(im, at(pc, 12)?, *page, *adr, 8).is_some() =>
            {
                (true, 25)
            }
            _ => return None,
        };
        let read = if map {
            [0xa940cfe9, 0xf9400ff4]
        } else {
            [0xf94007e9, 0xf9400ff3]
        };
        let rest = a.get(idx..)?.strip_prefix(&read)?;
        let shift = if map { 0xd37ced08 } else { 0xd37df108 };
        let rest = if slow {
            let [0xb4000209, 0x91000528, test, 0xb500026a, k, 0x91002529, 0xab080121, 0x540001e2, 0xb27defe9, 0xeb09003f, 0x52800109, 0x9a8983e2, 0xb4000081, 0xf94003e9, 0xcb080120, _, t @ ..] =
                rest
            else {
                return None;
            };
            require(*k == shift && *test == if map { 0xd37cfd0a } else { 0xd37dfd0a })?;
            t
        } else {
            let [0xb4000149, k, 0x8b090109, extra, 0x540000c0, 0xf94003e9, 0x52800102, 0xcb080128, base, _, t @ ..] =
                rest
            else {
                return None;
            };
            require(
                *k == shift + 32
                    && (*extra, *base)
                        == if map {
                            (0xb1006521, 0xd1004100)
                        } else {
                            (0xb1004521, 0xd1002100)
                        },
            )?;
            t
        };
        let epilogue = if map {
            [
                0x8b130280, 0xa9474ff4, 0xf94033f5, 0xa9457bfd, 0x910203ff, RET,
            ]
        } else {
            [
                0xaa1303e0, 0xa9454ff4, 0xf94023f5, 0xa9437bfd, 0x910183ff, RET,
            ]
        };
        let rest = rest.strip_prefix(&epilogue)?;
        let rest = if slow {
            rest.strip_prefix(&[0xaa1f03e2, 0xb5fffec1, 0x17fffff8])?
        } else {
            rest
        };
        let (save, store, back) = match (map, slow) {
            (false, false) => (0xaa0203f5, 0xf9000681, 0x17ffffde),
            (true, false) => (0xaa0003f5, 0xf9000681, 0x17ffffdb),
            (false, true) => (0xaa0203f5, 0xa9000680, 0x17ffffd4),
            (true, true) => (0xaa0003f5, 0xa9000688, 0x17ffffd1),
        };
        let [s, _, moves @ .., write, flag, j] = rest else {
            return None;
        };
        require(
            (*s, *write, *j) == (save, store, back)
                && if map {
                    moves == [0xaa0003e8, 0xaa1503e0, 0x52800029] && *flag == 0x39004289
                } else {
                    moves == [0xaa1503e2, 0x52800028] && *flag == 0x39004288
                },
        )?;
        body(im, third)?;
        free(im, second)?;
        extend(im, first, map)?;
    }
    Some(scalar(
        "data: &[u32]",
        "usize",
        if map {
            "data.iter().enumerate().map(|(i, key)| (key, i)).collect::<std::collections::HashMap<_, _>>().capacity()"
        } else {
            "data.iter().collect::<std::collections::HashSet<_>>().len()"
        },
    ))
}
pub(super) fn infer(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    if im.b.raw
        || !im.unlinked.is_empty()
        || !(15..=96).contains(&a.len())
        || a[0] & 0xffc003ff != 0xd10003ff
    {
        return None;
    }
    tree(im, pc, a).or_else(|| hash(im, pc, a))
}

// B-tree leaf nodes in this layout have eleven keys, a parent edge, then
// a 16-bit parent index and a 16-bit length. Match the same key stride in
// construction, bulk insertion and drop. A Vec length alone is ambiguous.
fn tree_build(im: &Image, p: u64, drop: u64, refs: bool) -> Option<()> {
    let size = if refs { 104 } else { 56 };
    let len_field = ((if refs { 98 } else { 54 }) / 2) << 10;
    let build = body(im, p)?;
    let release = body(im, drop)?;
    require(build.contains(&(0x7900001f | len_field)))?;
    let descends = release
        .iter()
        .any(|i| i & !0x3ff == 0xf9400000 | ((size / 8) << 10));
    let reads = count(&release, !0x3ff, 0x79400000 | len_field) > 0
        && count(&release, !0x3ff, 0x79400000 | (len_field - 1024)) > 0;
    require(
        descends
            && (reads
                || release
                    .starts_with(&[0xd10303ff, 0xa90a7bfd, 0xf9005bf3, 0x910283fd, 0xf9400008])),
    )?;
    for sub in calls(p, &build)? {
        let Some(push) = body(im, sub) else { continue };
        if count(&push, !0x3ff, 0x79400000 | len_field) < 3
            || count(&push, !0x3ff, 0x79000000 | len_field) < 2
        {
            continue;
        }
        if count(&push, !0x3e0, 0x71002c1f) < 1 || count(&push, !0x3e0, 0x7100281f) < 1 {
            continue;
        }
        // Look for adjacent unsigned-word equality in the sorted iterator.
        let equal = contains(&push, &[0x6b09011f, 0x52800028, 0x54fffe40])
            || push.windows(2).any(|s| {
                s[0] & !0x1f03e0 == 0x6b00001f
                    && matches!(s[1] & 0xff00001f, 0x54000000 | 0x54000001)
            });
        if !equal {
            continue;
        }
        if refs && count(&push, !0x3ff, 0xb9400000) < 2 {
            continue;
        }
        return Some(());
    }
    None
}

// An unbounded lower endpoint and a strict unsigned upper endpoint.
// The result is a pair of cursors. The caller must only count steps.
fn upper(im: &Image, p: u64) -> Option<()> {
    let b = body(im, p)?;
    if b.starts_with(&[
        0xd10043ff, 0x910033e9, 0x5280002c, 0xb9000fe2, 0xf100099f, 0x54000061, 0x79406c0a,
        0x14000017, 0x79406c0a, 0xb940012c, 0x9100200e, 0x9280000b, 0xd37ef54d, 0xb40001ad,
        0xb84045cf, 0x9100056b, 0xd10011ad, 0x6b0f019f, 0x1a9f97ef, 0x5a9f21ef, 0x12001def,
        0x710005ff, 0x54fffee0, 0x350000af, 0x5280004c, 0x14000004, 0x5280002c, 0x14000003,
        0x5280002c, 0xaa0b03ea,
    ]) {
        require(contains(
            &b,
            &[
                0x6b1001bf, 0x1a9f97f0, 0x5a9f2210, 0x12001e10, 0x7100061f, 0x54fffee0,
            ],
        ))?;
    } else if b.starts_with(&[
        0xd10043ff, 0x910033e9, 0x5280002a, 0x5280004d, 0x52800030, 0xb9000fe2, 0xf1000a1f,
        0x54000081, 0x79406c0c, 0xb400038c, 0x14000021, 0x79406c0c, 0xb940012e, 0x91002010,
        0x9280000b, 0xd37ef58f, 0xb40001af, 0xb8404611, 0x9100056b, 0xd10011ef, 0x6b1101df,
        0x1a9f97f1, 0x5a9f2231, 0x12001e31, 0x7100063f, 0x54fffee0, 0x350000b1, 0x2a1f03ee,
        0x14000004, 0x5280002e, 0x14000003, 0x5280002e, 0xaa0b03ec,
    ]) {
        require(b.contains(&0xf9401c00))?;
    } else {
        require(
            contains(
                &b,
                &[0x910013f5, 0x52800056, 0x52800037, 0xb90007e2, 0xf90007e0],
            ) && contains(&b, &[0x910023e0, 0xaa1703e1, 0xaa1503e2, 0xaa1903e3]),
        )?;
        let c = calls(p, &b)?;
        let &[lo, hi, lo2, hi2] = c.as_slice() else {
            return None;
        };
        require(lo == lo2 && hi == hi2)?;
        let right = body(im, hi)?;
        require(
            contains(
                &right,
                &[
                    0x6b0d015f, 0x1a9f97ed, 0x5a9f21ad, 0x12001dad, 0x710005bf, 0x54fffee0,
                ],
            ) && contains(&right, &[0xb940004b, 0x79406d49]),
        )?;
    }
    Some(())
}
fn tree(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    if let [0xd10103ff, 0xa9027bfd, 0xf9001bf3, 0x910083fd, 0x8b010801, 0x910023e8, _, 0xf9400ff3, 0x910023e0, _, 0xaa1303e0, 0xa9427bfd, 0xf9401bf3, 0x910103ff, RET] =
        a
    {
        tree_build(im, dest(pc, a, 6)?, dest(pc, a, 9)?, true)?;
        return Some(scalar(
            "data: &[u32]",
            "usize",
            "data.iter().collect::<std::collections::BTreeSet<_>>().len()",
        ));
    }
    let rest = a.strip_prefix(&[0xd101c3ff, 0xa9057bfd, 0xf90033f3, 0x910143fd, 0x8b010801])?;
    let end = [0xaa1303e0, 0xa9457bfd, 0xf94033f3, 0x9101c3ff, RET];
    let ret = rest.windows(end.len()).position(|w| w == end)?;
    let (main, t) = rest.split_at(ret);
    // Cold paths may only report a failed iterator invariant.
    let cold = &t[end.len()..];
    cold_paths(im, at(pc, a.len() - cold.len())?, cold)?;
    let op = match main {
        [0x910023e8, _, 0xf94007e0, 0xb40000c0, 0xf9400be1, 0x910083e8, k, _, 0x14000003, 0xf90013ff, 0xf9001fff, loop_code @ .., 0x910023e0, _] =>
        {
            if matches!(
                loop_code,
                [0x92800013, 0x910083e0, _, 0x91000673, 0xb5ffffa0]
            ) {
                let next = body(im, dest(pc, a, 18)?)?;
                require(
                    contains(&next, &[0x7940690b, 0x79406d48, 0x91000529, 0x6b08017f])
                        && contains(&next, &[0x8b0b0948, 0x9100e141, 0x91002108]),
                )?;
            } else {
                require(
                    *loop_code
                        == [
                            0xa94323ed, 0xaa1f03f3, 0xa9422fec, 0xf94027e9, 0xf100011f, 0x1a9f17ea,
                            0x14000004, 0x910005ad, 0xaa1f03eb, 0x91000673, 0x2a0a03ee, 0xb40000ac,
                            0xeb08019f, 0x54000081, 0xeb0901bf, 0x1a9f17ee, 0x3700034e, 0xb50000cc,
                            0x1400001f, 0x7940698d, 0x9100056b, 0xaa0e03ec, 0xb400014c, 0x79406d8e,
                            0xeb0e01bf, 0x540000e3, 0xf940018e, 0xb5ffff0e, 0xaa0b03ed, 0xaa0c03eb,
                            0xaa1f03ec, 0xb5ffff0c, 0xb400028c, 0xb4fffccb, 0x8b0d0d8c, 0x9101018d,
                            0xf94001ac, 0xf100056b, 0x9100e18d, 0x54ffffa1, 0xaa1f03ed, 0x17ffffdf,
                        ],
                )?;
            }
            *k
        }
        [0xd10063a8, _, 0xf85e83a0, empty, 0xf85f03a1, 0x910023e8, k, _, 0xf94007eb, 0xf94013e8, done, 0xf9401be9, 0xf9400fec, 0xeb08017f, 0x54000061, 0xeb09019f, stop, 0xf9400bea, 0xaa1f03f3, walk @ .., 0xb5000188, 0xaa1f03f3, 0xd10063a0, _] =>
        {
            // The same parent climb and leftmost descent with two possible
            // placements of the increment and endpoint comparison.
            let (before, after) = match (*empty, *done, *stop) {
                (0xb4000600, 0xb400050b, 0x54000460) => (
                    &[][..],
                    &[
                        0x9100058c, 0xaa0d03eb, 0xaa1f03ea, 0xeb08017f, 0x91000673, 0x54fffca1,
                        0xeb09019f, 0x54fffc61, 0x14000003,
                    ][..],
                ),
                (0xb4000680, 0xb400058b, 0x540004e0) => (
                    &[
                        0x14000009, 0x9100058c, 0xaa0d03eb, 0xaa1f03ea, 0xeb0801bf, 0x91000673,
                        0x54000061, 0xeb09019f, 0x540003a0,
                    ][..],
                    &[0xaa1f03ea, 0xeb08017f, 0x91000673, 0x54fffcc0, 0x17ffffe7][..],
                ),
                _ => return None,
            };
            let middle = walk.strip_prefix(before)?.strip_suffix(after)?;
            let [0x79406d6d, 0xeb0d019f, 0x54000062, 0xaa0b03ed, 0x14000009, 0xf940016d, fail, 0x7940696c, 0x79406dab, 0x9100054a, 0x6b0b019f, 0xaa0d03eb, 0x54ffff22, leaf, 0x8b0c0dab, 0x9101016c, 0xf940018b, 0xf100054a, 0x9100e16c, 0x54ffffa1, 0xaa1f03ec, j @ ..] =
                middle
            else {
                return None;
            };
            require(if before.is_empty() {
                *fail == 0xb400044d && *leaf == 0xb400012a && j == [0x14000003]
            } else {
                *fail == 0xb40003ad && *leaf == 0xb4fffd6a && j.is_empty()
            })?;
            *k
        }
        _ => return None,
    };
    require(op & !0x1fffe0 == 0x52800002)?;
    tree_build(im, dest(pc, a, 6)?, dest(pc, a, ret + 4)?, false)?;
    upper(im, dest(pc, a, 12)?)?;
    Some(scalar("data: &[u32]","usize",format!("data.iter().copied().collect::<std::collections::BTreeSet<_>>().range(..{}u32).count()",imm16(op))))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> crate::binary::BinaryInfo {
        crate::machine::input(
            std::path::Path::new("probe.raw"),
            Some("aarch64"),
            0,
            Some(&RET.to_le_bytes()),
        )
        .unwrap()
    }
    #[test]
    fn address_pairs_across_page_boundary() {
        let bin = input();
        let mut im = Image::new(&bin, 0);
        im.ranges.push((0x2040, &[0; 32], 6));
        // PC 0x1ffc. The second instruction is on the next page.
        let pc = 0x1ffc;
        let gnu = (0xb0000009, 0x91010129);
        let relaxed = (0xd503201f, 0x10000209);
        for (page, add) in [gnu, relaxed] {
            assert_eq!(data_ref(&im, pc, page, add, 9, 32), Some(0x2040));
            assert!(empty_table(&im, pc, page, add, 9).is_some());
            assert!(empty_table(&im, pc, page, add, 8).is_none());
        }
        // Incorrect base, scaled ADD, flag-setting ADD, incorrect PC or
        // missing second half cannot form the same object reference.
        for (a, b) in [
            (gnu.0 ^ 1, gnu.1),
            (gnu.0, gnu.1 ^ 32),
            (gnu.0, gnu.1 ^ 0x400000),
            (gnu.0, gnu.1 ^ 0x20000000),
            (gnu.0, relaxed.1),
            (relaxed.0, gnu.1),
        ] {
            assert!(empty_table(&im, pc, a, b, 9).is_none());
        }
        assert!(empty_table(&im, pc + 4, gnu.0, gnu.1, 9).is_none());
        assert!(empty_table(&im, u64::MAX - 3, relaxed.0, relaxed.1, 9).is_none());
    }
    #[test]
    fn reject_invalid_table_template() {
        let bin = input();
        let mut im = Image::new(&bin, 0);
        let mut nonempty = [0; 32];
        nonempty[24] = 1;
        im.ranges.push((0x2040, &nonempty, 6));
        let check = |im: &Image| empty_table(im, 0x1ffc, 0xb0000009, 0x91010129, 9);
        assert!(check(&im).is_none());
        im.ranges[0] = (0x2040, &[0; 31], 6);
        assert!(check(&im).is_none());
        im.ranges[0] = (0x2040, &[0; 32], 2);
        assert!(check(&im).is_none());
        im.ranges[0] = (0x2040, &[0; 32], 6);
        im.relocations.insert(0x2050, 1);
        assert!(check(&im).is_none());
    }
    #[test]
    fn tree_failure_blocks_share_a_handler() {
        let mut bin = input();
        bin.raw = false; // Simulate a linked image with the mappings below.
        let mut im = Image::new(&bin, 0);
        im.ranges.push((0x2040, &[0; 64], 6));
        im.ranges.push((0x2000, &[0; 12], 5));
        let blocks = [
            0xb0000000, 0x91010000, 0x940003be, 0xb0000000, 0x91016000, 0x940003bb,
        ];
        assert!(cold_paths(&im, 0x1100, &blocks).is_some());
        assert!(cold_paths(&im, 0x1100, &blocks[..5]).is_none());
        for (idx, change) in [(0, 1), (1, 32), (2, 0x80000000), (3, 1), (4, 1), (5, 1)] {
            let mut bad = blocks;
            bad[idx] ^= change;
            assert!(cold_paths(&im, 0x1100, &bad).is_none(), "word {idx}");
        }
    }
    // These are the two stripped Gentoo caller bodies. Their PCs and
    // resolved callees are test expectations only. The table mapping is
    // synthetic, and helper behavior is checked on linked builds.
    const OPT2: &[u32] = &[
        0xd101c3ff, 0xa9057bfd, 0xa9064ff4, 0x910143fd, 0xaa0003f3, 0x8b010814, 0xaa1f03e0,
        0x94000f41, 0xa9402809, 0xd00002e8, 0x91304108, 0xd10063a1, 0xa93ed3b3, 0xad400500,
        0xf81f83bf, 0x9100052b, 0xf900000b, 0x910003e0, 0xad0007e0, 0xa9022be9, 0x94000a25,
        0xa940cfe9, 0xf9400ff4, 0xb4000149, 0xd37ced28, 0x8b090109, 0xb1006521, 0x540000c0,
        0xf94003e9, 0x52800102, 0xcb080128, 0xd1004100, 0x9400133a, 0x8b130280, 0xa9464ff4,
        0xa9457bfd, 0x9101c3ff, 0xd65f03c0,
    ];
    const OPT3: &[u32] = &[
        0xd101c3ff, 0xa9057bfd, 0xa9064ff4, 0x910143fd, 0xaa0003f3, 0x8b010814, 0xaa1f03e0,
        0x94000dfa, 0xd00002e8, 0x91304108, 0xf9400009, 0xad400500, 0x3dc00002, 0x91000529,
        0xd10063a1, 0xa93ed3b3, 0xf9000009, 0x910003e0, 0xad0007e0, 0x3d800be2, 0xf81f83bf,
        0x94000899, 0xa940cfe9, 0xf9400ff4, 0xb4000149, 0xd37ced28, 0x8b090109, 0xb1006521,
        0x540000c0, 0xf94003e9, 0x52800102, 0xcb080128, 0xd1004100, 0x940011fc, 0x8b130280,
        0xa9464ff4, 0xa9457bfd, 0x9101c3ff, 0xd65f03c0,
    ];

    #[test]
    fn separate_slot_callers() {
        let bin = input();
        let mut im = Image::new(&bin, 0);
        im.ranges.push((0x6dc10, &[0; 32], 6));
        for (pc, ops, expected) in [
            (0xf4d8, OPT2, [0x131f8, 0x11dbc, 0x14240]),
            (0xfb20, OPT3, [0x13324, 0x11dd8, 0x14394]),
        ] {
            assert_eq!(outlined_map(&im, pc, ops), Some(expected));
            // No signature may be emitted without the linked helpers.
            assert!(hash(&im, pc, ops).is_none());
            for len in 0..ops.len() {
                assert!(outlined_map(&im, pc, &ops[..len]).is_none());
            }
            for (index, op) in [
                (ops.len() - 5, 0xaa1403e0),  // len(), no growth count
                (ops.len() - 6, 0xd503201f),  // free removed
                (ops.len() - 18, 0xd503201f), // extend removed
                (7, 0xd503201f),              // no slot
                (5, 0x8b010c14),              // stride 8
                (ops.len() - 14, 0xd37df128), // wrong bucket width
            ] {
                let mut v = ops.to_vec();
                v[index] = op;
                assert!(outlined_map(&im, pc, &v).is_none(), "changed op {index}");
            }
        }
    }

    #[test]
    fn map_argument_dataflow() {
        let bin = input();
        let mut im = Image::new(&bin, 0);
        im.ranges.push((0x6dc10, &[0; 32], 6));
        let check = |v: &[u32]| outlined_map(&im, 0xf4d8, v);
        let mut v = OPT2.to_vec();
        // Reorder independent instructions. Use x12 in place of x11.
        v.swap(11, 14);
        v[15] = 0x9100052c;
        v[16] = 0xf900000c;
        assert_eq!(check(&v), check(OPT2));
        // Loading fresh values after mutating the slot is not equivalent.
        v.swap(8, 16);
        assert!(check(&v).is_none());
        for (idx, replacement) in [
            (16, 0xf9000009),
            (19, 0xa9022beb),
            (12, 0xa93ed3b4),
            (14, 0xf81f83b3),
            (13, 0xad400501),
        ] {
            let mut changed = OPT2.to_vec();
            changed[idx] = replacement;
            assert!(check(&changed).is_none(), "changed op {idx}");
        }
        let mut q = OPT3.to_vec();
        q[12] = 0x3dc00007;
        q[19] = 0x3d800be7;
        assert!(outlined_map(&im, 0xfb20, &q).is_some());
        // Both stores cannot use the same vector register.
        q[12] = 0x3dc00000;
        q[19] = 0x3d800be0;
        assert!(outlined_map(&im, 0xfb20, &q).is_none());
    }

    #[test]
    fn only_follow_the_default_initializer() {
        let mut v = vec![
            0x39404008, 0x37000268, 0xb40000c1, 0xb9400029, 0xaa0103ea, 0xa9408428, 0xf900015f,
            0x37000149, 0xa9be7bfd, 0xf9000bf3, 0x910003fd, 0xaa0003f3, 0x9400ad08, 0xaa0003e8,
            0xaa1303e0, 0xf9400bf3, 0xa8c27bfd, 0xa9000408, 0x52800028, 0x39004008, RET,
        ];
        let f = |v: &[u32]| default_loader(0x4c10, v);
        let target = f(&v).unwrap();
        assert_eq!(target, 0x4c10 + 4 * (12 + 0xad08));
        for (i, k) in [(0, 1), (1, 32), (2, 32), (12, 0x80000000), (17, 1), (19, 1)] {
            v[i] ^= k;
            assert!(f(&v).is_none());
            v[i] ^= k;
        }
        // An extra instruction in the unreachable arm shifts the call.
        v.insert(5, 0xd503201f);
        v[1] += 32;
        v[2] += 32;
        v[13] -= 1;
        assert_eq!(f(&v), Some(target));
    }
}
