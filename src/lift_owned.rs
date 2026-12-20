//! Views of immutable values, pairs and owned buffers. Image addresses are
//! read only from bounded file mappings. No input pointer becomes a host pointer.
use super::*;
#[path = "lift_arm_owned.rs"]
mod arm_owned;
#[path="lift_arm_buffer.rs"]
mod buffer;
pub(super) fn arm_constants(im:&Image,pc:u64,a:&[u32])->Option<Model>{buffer::fixed(im,pc,a)}
pub(super) fn read_only(im: &Image, addr: u64, size: u64) -> Option<Vec<u8>> {
    if !(1..=1024).contains(&size) || im.b.raw || im.b.truncated {
        return None;
    }
    let end = addr.checked_add(size)?;
    if im
        .relocations
        .range(addr.saturating_sub(7)..end)
        .next()
        .is_some()
    {
        return None;
    }
    (addr..end)
        .map(|p| im.constant(p, 1).map(|v| v as u8))
        .collect()
}
fn imm32(i: &Inst, d: u8) -> Option<u64> {
    if let Action::Assign(Some(r), 32, K(v), false) = i.action {
        if r == d {
            return Some(v & mask(32));
        }
    }
    None
}
fn normal(i: &Inst) -> bool {
    matches!(i.flow, Flow::Next)
}
fn readonly_pair(im: &Image, g: &Graph) -> Option<Model> {
    if im.b.raw || g.map.len() > 8 {
        return None;
    }
    let second = if im.abi == 0 { 1 } else { 2 };
    let mut address = None;
    let mut length = None;
    let mut known = [None; 32];
    for i in g.map.values() {
        if matches!(i.flow, Flow::Return) {
            let data = read_only(im, address?, length?)?;
            let sig = if let Ok(text) = std::str::from_utf8(&data) {
                format!("() -> &'static str {{\n    {text:?}\n}}\n")
            } else {
                format!("() -> &'static [u8] {{\n    &{data:?}\n}}\n")
            };
            return Some(Model::new(
                sig,
                "inferred static slice from a read-only address and length",
            ));
        }
        if !normal(i) || i.slot.is_some() {
            return None;
        }
        if i.written.is_empty() && matches!(i.action, Action::Nop) && i.text.is_empty() {
            continue;
        }
        let [dst] = i.written[..] else { return None };
        if let Some(n) = imm32(i, second) {
            length = Some(n);
            continue;
        }
        if let Some((r, v)) = i.pc_address.or(i.known) {
            if r != dst {
                return None;
            }
            if im.abi != 0 && i.pc_address.is_none() && read(&im.b.data, 16, 2) != Some(2) {
                if im.abi != 2
                    || known[r as usize].is_none()
                    || !matches!(&i.action,Action::Assign(_,32,Bin(Add,l,_),_) if **l==RegIn(r))
                {
                    return None;
                }
            }
            known[dst as usize] = Some(v);
            if dst == 0 {
                address = Some(v)
            }
        } else if im.abi == 0 {
            let Action::Assign(Some(_), 64, Bin(Add, l, r), false) = &i.action else {
                return None;
            };
            let (RegIn(src), K(d)) = (&**l, &**r) else {
                return None;
            };
            let v = known[*src as usize]?.checked_add(*d)?;
            known[dst as usize] = Some(v);
            if dst == 0 {
                address = Some(v)
            }
        } else {
            return None;
        }
    }
    None
}
fn projection(abi: u8, ops: &[&Inst]) -> Option<Model> {
    let bits = if abi == 2 { 32 } else { 64 };
    let w = i64::from(bits / 8);
    let (ptr, ops) = if abi == 2 {
        let (i, rest) = ops.split_first()?;
        let Action::Assign(Some(r), 32, Stack(4), false) = i.action else {
            return None;
        };
        (r, rest)
    } else {
        (if abi == 0 { 0 } else { 7 }, ops)
    };
    let load = |i: &Inst, off| -> Option<u8> {
        let l = i.load?;
        (l.base == ptr
            && l.bits == bits
            && l.offset == off
            && l.op.is_none()
            && l.index.is_none()
            && l.pair.is_none()
            && l.post == 0)
            .then_some(l.dst)
    };
    let (ty, expr, note) = match ops {
        [a, b] if load(a, 0) == Some(0) && ptr != 0 && load(b, w) == Some(2) && abi != 0 => {
            return Some(Model::new(
                format!(
                    "(pair: &[u{bits}; 2]) -> (u{bits}, u{bits}) {{\n    (pair[0], pair[1])\n}}\n"
                ),
                "two-word load and paired return",
            ))
        }
        [a] if load(a, w * 2) == Some(0) => (
            format!("u{bits}"),
            "words[2]",
            "third machine word, possibly a buffer length",
        ),
        [a, b] if a.cmp_mem == Some((ptr, w * 2, bits, 0)) && b.predicate == Some((0, 4)) => (
            "bool".to_string(),
            "words[2] == 0",
            "third word tested for zero",
        ),
        [a, b, c] if c.predicate == Some((0, 4)) => {
            let r = load(a, w * 2)?;
            if !matches!(&b.action,Action::Assign(None,k,Bin(Sub,l,v),true) if *k==bits&&**l==RegIn(r)&&**v==K(0))
            {
                return None;
            }
            ("bool".into(), "words[2] == 0", "third word tested for zero")
        }
        _ => return None,
    };
    Some(Model::new(
        format!("(words: &[u{bits}; 3]) -> {ty} {{\n    {expr}\n}}\n"),
        note,
    ))
}
fn fixed(im: &Image, g: &Graph) -> Option<Model> {
    if g.map.len() > 8 {
        return None;
    }
    let mut ops = g.map.values().collect::<Vec<_>>();
    if !matches!(ops.pop()?.flow, Flow::Return) || !ops.iter().all(|i| normal(i)) {
        return None;
    }
    if let [a] = ops[..] {
        if let Some((0, n)) = a.byte_constant {
            return Some(Model::new(
                format!("() -> u8 {{\n    {n}\n}}\n"),
                "low-byte result, upper bits unspecified",
            ));
        }
    }
    if im.abi == 1 {
        if let [a, b, c] = ops[..] {
            if matches!(a.action, Action::Assign(Some(0), 64, RegIn(7), false)) {
                let (r, addr) = b.const_vector?;
                if c.save_vector != Some((r, 7, 0)) {
                    return None;
                }
                let data = read_only(im, addr, 16)?;
                return Some(Model::new(
                    format!("() -> [u8; 16] {{\n    {data:?}\n}}\n"),
                    "16-byte constant written to return storage",
                ));
            }
        }
    }
    projection(im.abi, &ops)
}
// Only replace a branch to free when every intermediate entry is an unconditional
// jump and the last edge has an actual dynamic import, even without symbols.
fn external<'a>(im: &Image, graphs: &'a BTreeMap<u64, Graph>, mut i: &'a Inst, name: &str) -> bool {
    for _ in 0..5 {
        let t = match i.flow {
            Flow::Jump(t) | Flow::Call(t) => t,
            _ => return false,
        };
        if let Some((symbol, _)) = im.import_target(t, i) {
            return symbol == name;
        }
        let Some(next) = graphs
            .get(&t)
            .filter(|g| g.map.len() == 1)
            .and_then(|g| g.map.get(&t))
        else {
            return false;
        };
        if !matches!(next.flow, Flow::Jump(_)) {
            return false;
        }
        i = next;
    }
    false
}
fn release(im: &Image, g: &Graph, graphs: &BTreeMap<u64, Graph>) -> Option<Model> {
    if im.abi != 1 || g.map.len() != 7 {
        return None;
    }
    let v = g.map.values().collect::<Vec<_>>();
    let [a, b, c, d, e, f, h] = v[..] else {
        return None;
    };
    if ![a, b, d, e].iter().all(|i| normal(i))
        || !matches!(f.flow, Flow::Jump(_))
        || !matches!(h.flow, Flow::Return)
        || !matches!(&c.flow,Flow::Branch(k,t) if condition(k)==Some(4) && *t==f.next)
        || g.map
            .get(&f.next)
            .is_none_or(|op| !matches!(op.flow, Flow::Return))
    {
        return None;
    }
    let field = |i: &Inst, off, dst| {
        i.load.is_some_and(|l| {
            l.base == 7
                && l.offset == off
                && l.index.is_none()
                && l.bits == 64
                && l.op.is_none()
                && l.dst == dst
        })
    };
    if !field(a, 0, 6)
        || !field(d, 8, 7)
        || imm32(e, 2) != Some(1)
        || !matches!(&b.action,Action::Assign(None,64,Bin(And,l,r),true) if **l==RegIn(6)&&**r==RegIn(6))
        || !external(im, graphs, f, "free")
    {
        return None;
    }
    Some(Model::new(
        "(buffer: Vec<u8>) {\n    drop(buffer);\n}\n".into(),
        "inferred byte-buffer destructor, nonzero capacity leads to free",
    ))
}
fn table(im: &Image, g: &Graph) -> Option<Model> {
    if im.abi != 1 || g.map.len() != 8 {
        return None;
    }
    let v = g.map.values().collect::<Vec<_>>();
    let [a, b, c, d, e, f, h, last] = v[..] else {
        return None;
    };
    if ![a, b, c, e, f, h].iter().all(|i| normal(i))
        || !matches!(last.flow, Flow::Return)
        || !matches!(&d.flow,Flow::Branch(k,t) if condition(k)==Some(7)&&*t==h.next)
        || !matches!(&a.action,Action::Assign(Some(7),32,Bin(Dec,l,r),true) if **l==RegIn(7)&&**r==K(1))
        || !matches!(e.action, Action::Assign(Some(0), 32, RegIn(7), false))
    {
        return None;
    }
    let (0, default) = b.byte_constant? else {
        return None;
    };
    let Action::Assign(None, 32, Bin(Sub, l, r), true) = &c.action else {
        return None;
    };
    let (RegIn(7), K(n)) = (&**l, &**r) else {
        return None;
    };
    let (ix, addr) = f.pc_address?;
    let ld = h.load?;
    if ix == 0
        || ld.dst != 0
        || ld.base != 0
        || ld.index != Some((ix, 1))
        || ld.bits != 8
        || ld.offset != 0
        || ld.op.is_some()
    {
        return None;
    }
    let bytes = read_only(im, addr, n.checked_add(1)?)?;
    let mut groups = BTreeMap::<u8, Vec<String>>::new();
    for (pos, value) in bytes.iter().enumerate() {
        if *value != default {
            groups
                .entry(*value)
                .or_default()
                .push((pos + 1).to_string())
        }
    }
    let mut code = String::from("(x: u32) -> u8 {\n    match x {\n");
    for (value, tags) in groups {
        writeln!(code, "        {} => {value},", tags.join(" | ")).ok()?;
    }
    writeln!(code, "        _ => {default},\n    }}\n}}").ok()?;
    Some(Model::new(
        code,
        "one-based bounded byte table with default",
    ))
}
fn allocator(im: &Image, graphs: &BTreeMap<u64, Graph>, mut start: u64) -> Option<()> {
    for _ in 0..4 {
        let g = graphs.get(&start)?;
        if g.map.len() == 1 {
            let Flow::Jump(t) = g.map[&start].flow else {
                return None;
            };
            start = t;
            continue;
        }
        // Rust's small-alignment branch passes the byte count directly to malloc.
        // Prove the fast path for size >= align, align <= 8. The other path is irrelevant.
        let f = im.b.funcs.iter().find(|f| f.address == start)?;
        let data = im.b.data.get(f.offset..f.offset.checked_add(f.size)?)?;
        let head: &[u8] = &[
            0x48, 0x89, 0xfa, 0x48, 0x83, 0xfe, 0x11, 0x0f, 0x92, 0xc0, 0x48, 0x39, 0xfe, 0x0f,
            0x96, 0xc1, 0x84, 0xc8,
        ];
        if !data.starts_with(head) { return None; }
        let offset = match *data.get(18)? {
            0x74 => 20usize,
            0x75 => 20usize.checked_add_signed(*data.get(19)? as i8 as isize)?,
            _ => return None,
        };
        if data.get(offset..offset + 3) != Some(&[0x48, 0x89, 0xd7]) { return None; }
        let i = g.map.get(&start.checked_add(offset as u64 + 3)?)?;
        if matches!(i.flow, Flow::Jump(_)) && external(im, graphs, i, "malloc") {
            return Some(());
        }
        return None;
    }
    None
}
fn rust_alloc(name: &str) -> bool {
    name == "__rust_alloc" || name.starts_with("_R") && name.ends_with("___rustc12___rust_alloc")
}
fn rust_shim(name: &str) -> bool {
    name.ends_with("___rust_no_alloc_shim_is_unstable_v2")
        || name == "__rust_no_alloc_shim_is_unstable_v2"
}
fn construct(im: &Image, g: &Graph, graphs: &BTreeMap<u64, Graph>) -> Option<Model> {
    if im.abi != 1 || !(17..=50).contains(&g.map.len()) {
        return None;
    }
    let v = g.map.values().collect::<Vec<_>>();
    let [push, save, tail @ ..] = &v[..] else { return None };
    if !matches!(push.action, Action::Push(3))
        || !matches!(save.action, Action::Assign(Some(3), 64, RegIn(7), false))
        || !normal(push) || !normal(save) { return None; }
    // Rust versions use either a shim call or a volatile byte read from
    // the allocation marker. Never ignore an arbitrary call or load.
    let tail = match tail {
        [shim, tail @ ..] if matches!(shim.flow, Flow::Call(_)) => {
            let Flow::Call(noop) = shim.flow else { return None };
            if !im.import_target(noop, shim).is_some_and(|(s, _)| rust_shim(s))
                && !graphs.get(&noop).is_some_and(|q| q.map.len() == 1
                    && matches!(q.map[&noop].flow, Flow::Return)) { return None; }
            tail
        }
        [addr, read, tail @ ..] if normal(addr) && normal(read) => {
            let (0, va) = addr.pc_address? else { return None };
            if !matches!(read.load, Some(Load { base: 0, index: None, offset: 0,
                post: 0, bits: 8, dst: 0, pair: None, op: None })) { return None; }
            if !im.writable.iter().any(|range| range.contains(&va)) { return None; }
            tail
        }
        _ => return None,
    };
    let [size, align, alloc, test, guard, rest @ ..] = tail else { return None };
    let n = imm32(size, 7)?;
    let stride = imm32(align, 6)?;
    if ![size, align, test].iter().all(|i| normal(i))
        || !(1..=128).contains(&n) || !matches!(stride, 1 | 2 | 4 | 8)
        || n % stride != 0 { return None; }
    let Flow::Call(t) = alloc.flow else {
        return None;
    };
    if !im
        .import_target(t, alloc)
        .is_some_and(|(s, _)| rust_alloc(s))
    {
        allocator(im, graphs, t)?;
    }
    if !matches!(&test.action,Action::Assign(None,64,Bin(And,l,r),true) if **l==RegIn(0)&&**r==RegIn(0))
    {
        return None;
    }
    let Flow::Branch(ref k, fail) = guard.flow else {
        return None;
    };
    if condition(k) != Some(4) {
        return None;
    }
    let (writes, result, pop, ret, erralign, errsize, error) = match rest {
        [w @ .., r, p, ret, loc, a, n, e] if normal(loc) && matches!(loc.pc_address, Some((2, _))) =>
            (w, r, p, ret, a, n, e),
        [w @ .., r, p, ret, a, n, e] => (w, r, p, ret, a, n, e),
        _ => return None,
    };
    if ![result, pop, erralign, errsize].iter().all(|i| normal(i))
        || !matches!(result.action, Action::Assign(Some(0), 64, RegIn(3), false))
        || !matches!(pop.action, Action::Pop(3))
        || !matches!(ret.flow, Flow::Return)
        || ret.next != fail
        || imm32(erralign, 7) != Some(stride)
        || imm32(errsize, 6) != Some(n)
        || !matches!(&error.flow,Flow::Stop(s) if s.starts_with("no return at"))
    {
        return None;
    }
    let mut bytes = vec![None; n as usize];
    let mut words = BTreeSet::new();
    let mut regs = BTreeMap::new();
    let mut vectors = BTreeMap::new();
    for i in writes {
        if !normal(i) {
            return None;
        }
        if let Some((r, addr)) = i.const_vector {
            vectors.insert(r, read_only(im, addr, 16)?);
            continue;
        }
        if let Some((r, 0, off)) = i.save_vector {
            for j in [0, 8] {
                put_bytes(&mut bytes, off.checked_add(j as i64)?, 64, read(vectors.get(&r)?, j, 8)?)?;
            }
            continue;
        }
        if let Some((r, k)) = i.known {
            if matches!(r, 0 | 3 | 4)
                || i.slot.is_some()
                || i.pc_address.is_some()
                || !matches!(i.action, Action::Assign(_, 32 | 64, K(_), false))
            {
                return None;
            }
            regs.insert(r, k);
            continue;
        }
        let (base, off, width, ref e) = i.store.clone()?;
        if base == 3 {
            if width != 64 || !words.insert(off) {
                return None;
            }
            match (off, e) {
                (0 | 16, K(x)) if *x == n / stride => (),
                (8, RegIn(0)) => (),
                _ => return None,
            }
        } else if base == 0 {
            let val = match e {
                RegIn(r) => *regs.get(r)?,
                K(k) => *k,
                _ => return None,
            };
            put_bytes(&mut bytes, off, width, val)?;
        } else {
            return None;
        }
    }
    if words.len() != 3 {
        return None;
    }
    finish_typed(bytes, stride)
}
fn finish_typed(bytes: Vec<Option<u8>>, stride: u64) -> Option<Model> {
    if stride == 1 { return finish(bytes); }
    if !matches!(stride, 2 | 4 | 8) || bytes.len() % stride as usize != 0 {return None;}
    let bytes = bytes.into_iter().collect::<Option<Vec<_>>>()?;
    let values = bytes.chunks_exact(stride as usize)
        .map(|v| read(v, 0, v.len())).collect::<Option<Vec<_>>>()?;
    Some(Model::new(
        format!("() -> Vec<u{}> {{\n    vec!{values:?}\n}}\n", stride * 8),
        "inferred integer vector from size, alignment, capacity and initialized bytes",
    ))
}
fn finish(bytes: Vec<Option<u8>>) -> Option<Model> {
    let data = bytes.into_iter().collect::<Option<Vec<_>>>()?;
    if let Ok(s) = std::str::from_utf8(&data) {
        if s.chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
        {
            return Some(Model::new(
                format!("() -> String {{\n    String::from({s:?})\n}}\n"),
                "inferred String, UTF-8 buffer initialized on successful allocation",
            ));
        }
    }
    Some(Model::new(
        format!("() -> Vec<u8> {{\n    vec!{data:?}\n}}\n"),
        "inferred Vec<u8>, all bytes initialized on successful allocation",
    ))
}
pub(super) fn recognize(im: &Image, g: &Graph, graphs: &BTreeMap<u64, Graph>) -> Option<Model> {
    readonly_pair(im, g)
        .or_else(|| fixed(im, g))
        .or_else(|| table(im, g))
        .or_else(|| release(im, g, graphs))
        .or_else(|| construct(im, g, graphs))
        .or_else(|| arm_buffer(im, g, graphs))
        .or_else(|| arm_owned::recover(im, g))
        .or_else(|| cdecl_buffer(im, g))
}

fn put_bytes(bytes: &mut [Option<u8>], off: i64, width: u8, value: u64) -> Option<()> {
    let p = usize::try_from(off).ok()?;
    for j in 0..usize::from(width / 8) {
        let dst = bytes.get_mut(p.checked_add(j)?)?;
        let b = (value >> (j * 8)) as u8;
        if dst.replace(b).is_some_and(|old| old != b) {
            return None;
        }
    }
    Some(())
}
// Follow the linked Rust allocator for the concrete (size, alignment) in this
// constructor. A local tail stub may have no symbol or unwind range. Decode
// only its taken path, from read-only executable bytes, without running it.
fn arm_alloc(im: &Image, call: &Inst, n: u64, align: u64) -> Option<()> {
    let Flow::Call(mut pc) = call.flow else {
        return None;
    };
    if im.abi != 0 || im.b.truncated || im.b.raw || !(1..=128).contains(&n) {
        return None;
    }
    if call.via_got {
        return rust_alloc(im.import_target(pc, call)?.0).then_some(());
    }
    if call.indirect.is_some() {
        return None;
    }
    let mut regs = [None; 18];
    regs[0] = Some(n);
    regs[1] = Some(align);
    let mut cmp = None;
    let mut seen = BTreeSet::new();
    for _ in 0..24 {
        if pc % 4 != 0 || !seen.insert(pc) {
            return None;
        }
        let code = im.ranges.iter().find_map(|&(base, data, flags)| {
            if flags & 7 != 5 {
                return None;
            }
            data.get(usize::try_from(pc.checked_sub(base)?).ok()?..)?
                .get(..4)
        })?;
        // import_target checks the real PLT entry and its ELF relocation.
        if let Some((name, _)) = im.import_target(pc, call) {
            return (regs[0] == Some(n)
                && (name == "malloc" || (rust_alloc(name) && regs[1] == Some(align))))
            .then_some(());
        }
        let i = arm::one(im, pc, code, &[None; 32])?;
        let value = |e: &E| match e {
            K(k) => Some(*k),
            RegIn(r) => *regs.get(*r as usize)?,
            _ => None,
        };
        let next = i.next;
        pc = match (&i.flow, &i.action) {
            (Flow::Jump(t), Action::Nop) if i.indirect.is_none() => *t,
            (Flow::Next, Action::Nop) if i.text.is_empty() => next,
            (Flow::Next, Action::Assign(Some(dst @ 0..=17), 64, Bin(Or, l, r), false))
                if **l == K(0) && matches!(**r, RegIn(_)) =>
            {
                regs[*dst as usize] = Some(value(r)?);
                next
            }
            (Flow::Next, Action::Assign(None, 64, Bin(Sub, l, r), true)) => {
                cmp = Some((value(l)?, value(r)?));
                next
            }
            (Flow::Branch(test, t), Action::Nop) => {
                let (a, b) = cmp?;
                // The shared IR represents carry as borrow on subtraction.
                let taken = match condition(test)? {
                    2 => a < b,
                    3 => a >= b,
                    4 => a == b,
                    5 => a != b,
                    6 => a <= b,
                    7 => a > b,
                    _ => return None,
                };
                if taken {
                    *t
                } else {
                    next
                }
            }
            // Reject other calls, memory accesses, unknown values and side effects.
            _ => return None,
        };
    }
    None
}

fn arm_buffer(im: &Image, g: &Graph, graphs: &BTreeMap<u64, Graph>) -> Option<Model> {
    if im.abi != 0 || !(18..=62).contains(&g.map.len()) {
        return None;
    }
    let v = g.map.values().collect::<Vec<_>>();
    let [a, b, c, d, shim, size, align, alloc, guard, ops @ .., reload, restore, ret, erralign, errsize, error] =
        &v[..]
    else {
        return None;
    };
    let frame = |i: &Inst, load: bool, off: i64, adj: i64, rs: &[u8]| matches!(&i.action,Action::Save{load:l,offset,adjust,regs} if (*l,*offset,*adjust)==(load,off,adj)&&regs==rs);
    if !frame(a, false, -32, -32, &[29, 30])
        || !frame(b, false, 16, 0, &[19])
        || !frame(reload, true, 16, 0, &[19])
        || !frame(restore, true, 0, 32, &[29, 30])
        || !matches!(&c.action,Action::Assign(Some(29),64,Bin(Add,l,r),false) if **l==RegIn(31)&&**r==K(0))
        || !matches!(&d.action,Action::Assign(Some(19),64,Bin(Or,l,r),false) if **l==K(0)&&**r==RegIn(8))
    {
        return None;
    }
    let Flow::Call(noop) = shim.flow else {
        return None;
    };
    if !im
        .import_target(noop, shim)
        .is_some_and(|(s, _)| rust_shim(s))
        && !graphs
            .get(&noop)
            .is_some_and(|g| g.map.len() == 1 && matches!(g.map[&noop].flow, Flow::Return))
    {
        return None;
    }
    let n = imm32(size, 0)?;
    let stride = imm32(align, 1)?;
    if !matches!(stride, 1 | 2 | 4 | 8) || n % stride != 0
        || arm_alloc(im, alloc, n, stride).is_none()
        || !matches!(guard.action, Action::Zero(0, 64, true))
        || !matches!(guard.flow,Flow::Branch(_,t) if ret.next==t)
        || !matches!(ret.flow, Flow::Return)
        || imm32(erralign, 0) != Some(stride)
        || imm32(errsize, 1) != Some(n)
        || !matches!(&error.flow,Flow::Stop(s) if s.starts_with("no return at"))
    {
        return None;
    }
    let mut bytes = vec![None; n as usize];
    let mut regs = [None; 32];
    let mut pair = false;
    let mut len = false;
    let mut vectors = BTreeMap::new();
    for i in ops {
        if !normal(i) {
            return None;
        }
        if let Some((d, addr)) = i.const_vector {
            vectors.insert(d, read_only(im, addr, 16)?);
            continue;
        }
        if let Some((d, 0, off)) = i.save_vector {
            for j in [0,8] {
                put_bytes(&mut bytes, off.checked_add(j as i64)?, 64, read(vectors.get(&d)?, j, 8)?)?;
            }
            continue;
        }
        // STP stores two adjacent little-endian 64-bit chunks of the
        // buffer. Require both values and validate the full write range.
        if let Some((0, offset, a, b)) = i.pair_write {
            for (off, r) in [(offset, a), (offset.checked_add(8)?, b)] {
                let x = if r == 31 { 0 } else { regs[r as usize]? };
                put_bytes(&mut bytes, off, 64, x)?;
            }
            continue;
        }
        if let Some((19, 0, cap, 0)) = i.pair_write {
            if pair || regs[cap as usize] != Some(n / stride) {
                return None;
            }
            pair = true;
            continue;
        }
        if let Some((base, off, width, RegIn(r))) = i.store {
            let val = regs[r as usize]?;
            match (base, off, width) {
                (0, _, _) => put_bytes(&mut bytes, off, width, val)?,
                (19, 16, 64) if val == n / stride && !len => len = true,
                _ => return None,
            }
        } else if let Some((r, x)) = i.known.filter(|(r, _)| (8..=18).contains(r)) {
            if let Some(addr) = i.slot {
                if im.constant(addr, 8) != Some(x) {
                    return None;
                }
            }
            regs[r as usize] = Some(x)
        } else if let Action::Assign(Some(r @ 8..=18), w, ref e, false) = i.action {
            let K(v) = e.map(
                &|x| match *x {
                    RegIn(k) => Some(K(regs[k as usize]?)),
                    K(x) => Some(K(x)),
                    _ => None,
                },
                w,
            )?
            else {
                return None;
            };
            regs[r as usize] = Some(v)
        } else if !matches!(i.action, Action::Nop) || !i.text.is_empty() {
            return None;
        }
    }
    if !pair || !len {
        return None;
    }
    finish_typed(bytes, stride)
}
fn cdecl_buffer(im: &Image, g: &Graph) -> Option<Model> {
    if im.abi != 2 || !(22..=55).contains(&g.map.len()) {
        return None;
    }
    let v = g.map.iter().collect::<Vec<_>>();
    let [(_, push), (_, reserve), (_, pic), (_, got), (_, shim), (_, pad), (_, align), (_, size), (_, alloc), (_, clear), (_, test), (_, guard), (_, output), ops @ .., (_, r), (_, reset), (_, pop), (last, ret), (fail, errpad), (_, errsize), (_, erralign), (_, error)] =
        &v[..]
    else {
        return None;
    };
    let adjust = |i: &Inst, op, k| matches!(&i.action,Action::Assign(Some(4),32,Bin(o,l,r),true) if *o==op&&**l==RegIn(4)&&**r==K(k));
    if !matches!(push.action, Action::Push(3))
        || !adjust(reserve, Sub, 8)
        || !adjust(pad, Sub, 8)
        || !adjust(clear, Add, 16)
        || !adjust(reset, Add, 8)
        || !matches!(pop.action, Action::Pop(3))
        || !matches!(pic.pc_address, Some((3, _)))
        || !matches!(&got.action,Action::Assign(Some(3),32,Bin(Add,x,_),true) if **x==RegIn(3))
    {
        return None;
    }
    let (3, base) = got.known? else { return None };
    let name = |i: &Inst| {
        let Flow::Call(t) = i.flow else { return None };
        if let Some((s, _)) = im.import_target(t, i) {
            return Some(s.to_owned());
        }
        if im.constant(t, 2) != Some(0xa3ff) {
            return None;
        }
        let rel = im.constant(t.checked_add(2)?, 4)? as i32;
        im.slots.get(&base.checked_add_signed(rel as i64)?).cloned()
    };
    if !rust_shim(&name(shim)?) || !rust_alloc(&name(alloc)?) {
        return None;
    }
    let (true, n) = size.stack_immediate? else {
        return None;
    };
    let (true,stride) = align.stack_immediate? else {return None};
    if !(1..=128).contains(&n) || !matches!(stride,1|2|4|8) || n % stride != 0
        || !matches!(&test.action,Action::Assign(None,32,Bin(And,a,b),true) if **a==RegIn(0)&&**b==RegIn(0))
        || !matches!(&guard.flow,Flow::Branch(k,t) if condition(k)==Some(4)&&t==*fail)
        || !matches!(output.action, Action::Assign(Some(1), 32, Stack(16), false))
        || !matches!(r.action, Action::Assign(Some(0), 32, RegIn(1), false))
        || !matches!(ret.flow, Flow::Stop(_))
        || im.constant(**last, 3) != Some(0x04c2)
        || last.checked_add(3)? != **fail
        || !adjust(errpad, Sub, 8)
        || errsize.stack_immediate != Some((true, n))
        || erralign.stack_immediate != Some((true, stride))
        || !matches!(&error.flow,Flow::Stop(s) if s.starts_with("no return at"))
    {
        return None;
    }
    let mut bytes = vec![None; n as usize];
    let mut words = BTreeSet::new();
    for (_, i) in ops {
        if !normal(i) {
            return None;
        }
        match &i.store {
            Some((0, off, w, K(x))) => put_bytes(&mut bytes, *off, *w, *x)?,
            Some((1, k @ (0 | 8), 32, K(x))) if *x == n / stride && words.insert(*k) => (),
            Some((1, 4, 32, RegIn(0))) if words.insert(4) => (),
            _ => return None,
        }
    }
    if words.len() != 3 {
        return None;
    }
    finish_typed(bytes,stride)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_bytes_required() {
        let mut bytes = vec![None; 3];
        put_bytes(&mut bytes, 0, 16, 0x6261).unwrap();
        assert!(finish(bytes.clone()).is_none());
        assert!(put_bytes(&mut bytes, -1, 8, 7).is_none());
        assert!(put_bytes(&mut bytes, 1, 8, 0x78).is_none());
        let mut data = vec![None; 3];
        put_bytes(&mut data, 0, 16, 0x6261).unwrap();
        put_bytes(&mut data, 2, 8, 0x63).unwrap();
        assert!(finish(data)
            .unwrap()
            .signature
            .contains("String::from(\"abc\")"));
    }
    #[test]
    fn binary_buffer_does_not_require_utf8() {
        let sig = finish(vec![Some(255), Some(0)]).unwrap().signature;
        assert!(sig.contains("Vec<u8>") && sig.contains("vec![255, 0]"))
    }
    // Synthetic executable mapping with a six-byte constructor, shim, tail
    // thunk, two alignment checks, a rejected slow path and a real PLT shape.
    // No names or unwind entries for the allocator or its thunk.
    fn example_arm() -> [u32; 37] {
        [
            0xa9be7bfd,
            0xf9000bf3,
            0x910003fd,
            0xaa0803f3,
            0x94000013,
            0x528000c0,
            0x52800021,
            0x94000011,
            0xb4000180,
            0x52800008 | (0x6261 << 5),
            0x52800009 | (0x6665 << 5),
            0x72a00008 | (0x6463 << 5),
            0x79000809,
            0xb9000008,
            0x528000c8,
            0xa9000268,
            0xf9000a68,
            0xf9400bf3,
            0xa8c27bfd,
            0xd65f03c0,
            0x52800020,
            0x528000c1,
            0x94000040,
            0xd65f03c0,
            0x14000001,
            0xf100403f,
            0xaa0003e2,
            0x540000a8,
            0xeb02003f,
            0x54000068,
            0xaa0203e0,
            0x14000002,
            0xd65f03c0,
            0xb0000010,
            0xf9400211,
            0x91000210,
            0xd61f0220,
        ]
    }
    fn recover_arm(code: &[u32], import: &str, flags: u32) -> Option<String> {
        let data = code
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        let mut b = crate::machine::input(
            std::path::Path::new("test.raw"),
            Some("aarch64"),
            0x1000,
            Some(&data),
        )
        .ok()?;
        b.raw = false;
        let mut im = Image::new(&b, 0);
        im.ranges.push((0x1000, &data, flags));
        if !import.is_empty() {
            im.slots.insert(0x2000, import.into());
        }
        let graph = |offset: usize, size: usize| {
            decode(
                &im,
                &Function {
                    name: String::new(),
                    address: 0x1000 + offset as u64,
                    offset,
                    size,
                },
            )
            .ok()
        };
        let body = graph(0, 92)?;
        let shim = graph(92, 4)?;
        arm_buffer(&im, &body, &BTreeMap::from([(shim.start, shim)])).map(|m| m.signature)
    }
    #[test]
    fn linked_arm_allocator_recovers_constructor_bytes() {
        let mut words = example_arm();
        let text = recover_arm(&words, "malloc", 5).unwrap();
        assert!(text.contains("String::from(\"abcdef\")"));
        words[10] = 0x52800009 | (0xff65 << 5);
        let binary = recover_arm(&words, "malloc", 5).unwrap();
        assert!(binary.contains("vec![97, 98, 99, 100, 101, 255]"));
        // Calling __rust_alloc directly through its PLT entry still works.
        words[7] = 0x9400001a;
        assert_eq!(recover_arm(&words, "__rust_alloc", 5).unwrap(), binary);
    }
    #[test]
    fn linked_arm_word_buffer_checks_length_in_elements() {
        let mut words=example_arm();
        words[6]=0x52800041; // alignment = two
        words[20]=0x52800040;
        words[14]=0x52800068; // length and capacity = three
        let code=recover_arm(&words,"malloc",5).unwrap();
        assert!(code.contains("Vec<u16>") && code.contains("[25185, 25699, 26213]"),"{code}");
        words[14]=0x52800088;
        assert!(recover_arm(&words,"malloc",5).is_none());
    }
    #[test]
    fn arm_allocation_requires_a_proven_path() {
        let words = example_arm();
        for (index, replacement) in [
            (6, 0x52800041),  // inconsistent alignment
            (8, 0xb5000180),  // inverted null check
            (12, 0xd503201f), // missing bytes
            (24, 0x14000000), // loop
            (25, 0xf100003f), // align > 0 selects the slow path
            (25, 0xf100407f), // comparison with an unknown register
            (26, 0xf9000001), // side effect in the allocator
            (30, 0xaa0103e0), // wrong size passed to malloc
            (31, 0x94000002), // call with unverified continuation
            (35, 0x91002210), // PLT offsets disagree
        ] {
            let mut changed = words;
            changed[index] = replacement;
            assert!(
                recover_arm(&changed, "malloc", 5).is_none(),
                "changed word {index}"
            );
        }
        for (name, flags) in [("", 5), ("free", 5), ("malloc", 4), ("malloc", 7)] {
            assert!(recover_arm(&words, name, flags).is_none());
        }
        assert!(recover_arm(&words[..36], "malloc", 5).is_none());
    }
}

#[cfg(test)]
mod typed_buffer_tests {
    use super::*;
    #[test]
    fn typed_words_require_every_byte() {
        let data = vec![Some(0x11),Some(0x22),Some(0x33),Some(0x44)];
        assert!(finish_typed(data.clone(),2).unwrap().signature.contains("[8721, 17459]"));
        assert!(finish_typed(data.clone(),4).unwrap().signature.contains("Vec<u32>"));
        assert!(finish_typed(data,8).is_none());
        assert!(finish_typed(vec![Some(0),None],2).is_none());
    }
}

#[cfg(test)]
#[path = "lift_arm_recovery_tests.rs"]
mod arm_recovery_tests;
