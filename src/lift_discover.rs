//! Recover function starts without a static symbol table. No byte-by-byte
//! search for opcodes. Only follow instructions decoded from known starts.
use super::*;
type Region = (u64, usize, usize);

fn skip_leb(bytes: &[u8], pos: &mut usize) -> Option<()> {
    for _ in 0..10 {
        let x = *bytes.get(*pos)?;
        *pos += 1;
        if x & 128 == 0 {
            return Some(());
        }
    }
    None
}
fn encoding(c: &[u8], ptr: usize) -> Option<usize> {
    if !matches!(c.first(), Some(1 | 3)) {
        return None;
    }
    let end = 1 + c.get(1..)?.iter().take(32).position(|&x| x == 0)?;
    let aug = c.get(1..end)?;
    let mut at = end + 1;
    for _ in 0..3 {
        skip_leb(c, &mut at)?;
    }
    if aug.first() != Some(&b'z') {
        return None;
    }
    skip_leb(c, &mut at)?;
    for tag in &aug[1..] {
        match tag {
            b'R' => {
                return match *c.get(at)? {
                    0x1b => Some(4),
                    0x1c => Some(8),
                    _ => None,
                }
            }
            b'L' => at += 1,
            b'P' => {
                at += 1 + match *c.get(at)? & 15 {
                    0 => ptr,
                    3 | 11 => 4,
                    4 | 12 => 8,
                    _ => return None,
                }
            }
            b'S' | b'B' => (),
            _ => return None,
        }
    }
    None
}
fn locate(regions: &[Region], addr: u64) -> Option<(usize, usize)> {
    regions.iter().find_map(|&(base, off, size)| {
        let d = usize::try_from(addr.checked_sub(base)?).ok()?;
        if d >= size {
            return None;
        }
        Some((off.checked_add(d)?, size - d))
    })
}
pub(crate) fn frames(b: &mut BinaryInfo, text: Region, frame: Region) {
    let (va, off, len) = frame;
    let Some(data) = b.data.get(off..off.saturating_add(len)) else {
        return;
    };
    let mut cies = BTreeMap::new();
    let mut at = 0;
    for _ in 0..50_000 {
        if b.funcs.len() >= 16000 {
            break;
        }
        let Some(n) = read(data, at, 4) else { break };
        if !(4..=1_048_576).contains(&n) {
            break;
        }
        let start = at;
        at += 4 + n as usize;
        let Some(rec) = data.get(start + 4..at) else {
            break;
        };
        let id = read(rec, 0, 4).unwrap() as usize;
        if id == 0 {
            if let Some(w) = encoding(&rec[4..], if b.arch == "x86" { 4 } else { 8 }) {
                cies.insert(start, w);
            }
            continue;
        }
        let Some(&w) = (start + 4).checked_sub(id).and_then(|pos| cies.get(&pos)) else {
            continue;
        };
        let (Some(d), Some(size)) = (read(rec, 4, w), read(rec, 4 + w, w)) else {
            continue;
        };
        let delta = if w == 4 { d as i32 as i64 } else { d as i64 };
        let Some(address) = va
            .checked_add(start as u64 + 8)
            .and_then(|a| a.checked_add_signed(delta))
        else {
            continue;
        };
        let Some((offset, remaining)) = locate(&[text], address) else {
            continue;
        };
        if size == 0
            || size > remaining as u64
            || size > 65536
            || (b.arch == "aarch64" && (address | size) & 3 != 0)
        {
            continue;
        }
        b.funcs.push(Function {
            name: format!("sub_{address:x}_frame"),
            address,
            offset,
            size: size as usize,
        });
    }
}
fn startup(im: &Image, regions: &[Region]) -> Option<u64> {
    let mut pc = im.b.entry;
    let mut known = [None; 32];
    let mut pushed = None;
    for _ in 0..52 {
        let (o, n) = locate(regions, pc)?;
        let bytes = im.b.data.get(o..o.checked_add(n.min(16))?)?;
        let i = if im.abi == 0 {
            arm::one(im, pc, bytes, &known)
        } else {
            x86::one(im, pc, bytes, &known)
        }?;
        if let Flow::Call(t) = i.flow {
            if im.import_target(t, &i)?.0 != "__libc_start_main" {
                return None;
            }
            let addr = match im.abi {
                0 => known[0]?,
                1 => known[7]?,
                _ => pushed?,
            };
            locate(regions, addr)?;
            return Some(addr);
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if im.abi == 2 {
            pushed = match bytes.first()? {
                0x68 => read(bytes, 1, 4),
                op @ 0x50..=0x57 => known[(op - 0x50) as usize],
                _ => None,
            };
        }
        for r in i.written {
            known[r as usize] = None
        }
        if let Some((r, val)) = i.known {
            known[r as usize] = Some(val)
        }
        pc = i.next;
    }
    None
}
fn guessed(f: &Function) -> bool {
    f.name.starts_with("sub_")
        && ["_call", "_entry", "_unwind"]
            .iter()
            .any(|e| f.name.ends_with(e))
}
fn insert(
    map: &mut BTreeMap<u64, Function>,
    regions: &[Region],
    addr: u64,
    arm: bool,
    kind: &str,
) -> bool {
    if map.len() >= 8192 || map.contains_key(&addr) || arm && addr & 3 != 0 {
        return false;
    }
    let Some((offset, len)) = locate(regions, addr) else {
        return false;
    };
    if let Some((_, prev)) = map.range(..addr).next_back() {
        if !guessed(prev) && addr - prev.address < prev.size as u64 {
            return false;
        }
    }
    let size = len.min(16384).min(
        map.range(addr..)
            .next()
            .map_or(usize::MAX, |(&end, _)| (end - addr) as usize),
    );
    map.insert(
        addr,
        Function {
            name: format!("sub_{addr:x}_{kind}"),
            address: addr,
            offset,
            size,
        },
    );
    true
}
// A stripped ELF may retain the program-header unwind pointer even when
// the section table and section names have been discarded. Only follow
// standard PC-relative encodings into a file-backed, read-only segment.
fn segment_frames(b: &BinaryInfo, im: &Image) -> Option<Region> {
    let d = &b.data;
    let (p, e, n, w, size, off) = if im.abi == 2 {
        (28, 42, 44, 4, 16, 4)
    } else {
        (32, 54, 56, 8, 32, 8)
    };
    let start = usize::try_from(read(d, p, w)?).ok()?;
    let stride = read(d, e, 2)? as usize;
    if stride < if w == 4 { 32 } else { 56 } {
        return None;
    }
    for i in 0..read(d, n, 2)?.min(1024) as usize {
        let at = start.checked_add(stride * i)?;
        let ph = d.get(at..at.checked_add(stride)?)?;
        if read(ph, 0, 4)? != 0x6474e550 {
            continue;
        }
        let pos = usize::try_from(read(ph, off, w)?).ok()?;
        let va = read(ph, off + w, w)?;
        let len = usize::try_from(read(ph, size, w)?).ok()?;
        let hdr = d.get(pos..pos.checked_add(len)?)?;
        if hdr.get(..4)? != [1, 0x1b, 3, 0x3b] {
            continue;
        }
        let count = usize::try_from(read(hdr, 8, 4)?).ok()?;
        if count == 0 || count > (len - 12) / 8 {
            continue;
        }
        let address = va
            .checked_add(4)?
            .checked_add_signed(read(hdr, 4, 4)? as i32 as i64)?;
        for &(base, bytes, flags) in &im.ranges {
            if flags & 6 != 4 || address < base {
                continue;
            }
            let delta = usize::try_from(address - base).ok()?;
            if delta >= bytes.len() {
                continue;
            }
            let offset = bytes.as_ptr() as usize - d.as_ptr() as usize + delta;
            return Some((address, offset, bytes.len() - delta));
        }
    }
    None
}
// A function compiled without unwind tables can sit between two FDEs.
// Only try a single complete, aligned frame in a small, padded gap.
// Keep its inferred provenance in the name and never subdivide known ranges.
fn padded_frame(im: &Image, left: &Function, right: &Function, regions: &[Region]) -> Option<Function> {
    if im.abi != 1 || !left.name.ends_with("_frame") || !right.name.ends_with("_frame") {
        return None;
    }
    let from = left.address.checked_add(left.size as u64)?;
    let len = usize::try_from(right.address.checked_sub(from)?).ok()?;
    if !(16..=512).contains(&len) || right.address & 15 != 0 {return None;}
    let (offset, space) = locate(regions, from)?;
    if space < len {return None;}
    let data = im.b.data.get(offset..offset.checked_add(len)?)?;
    let mut pos = 0;
    let mut last = 0;
    let mut entry = None;
    let mut pops = false;
    let mut prev_pop = false;
    let mut pushes = 0;
    let mut save = None;
    while pos < len {
        let pc = from.checked_add(pos as u64)?;
        let ins = x86::one(im, pc, &data[pos..], &[None;32])?;
        let next = usize::try_from(ins.next.checked_sub(from)?).ok()?;
        if next <= pos || next > len { return None; }
        let nop = matches!(ins.action, Action::Nop) && matches!(ins.flow, Flow::Next)
            && ins.text.is_empty() && ins.written.is_empty();
        if !nop {
            if entry.is_none() {
                if pc & 15 != 0 || pos > 15 || pos == 0 {return None;}
                let Action::Push(reg @ (3 | 5 | 12..=15)) = ins.action else {return None};
                save = Some(reg);
                entry = Some(pos);
            }
            if matches!(ins.flow,Flow::Stop(_)) {return None;}
            if matches!(ins.action,Action::Push(_)) {pushes += 1;}
            if matches!(ins.flow,Flow::Return) {
                if !prev_pop { return None; }
                pops = true;
            }
            prev_pop = matches!(ins.action, Action::Pop(reg) if Some(reg) == save);
            last = next;
        }
        pos = next;
    }
    let start = entry?;
    if !pops || pushes == 0 || !(1..=15).contains(&(len - last)) {return None;}
    let address = from.checked_add(start as u64)?;
    let f = Function { address, offset: offset.checked_add(start)?,
        size: last.checked_sub(start)?, name: format!("sub_{address:x}_gap") };
    let g = decode(im, &f).ok()?;
    // Reject hidden code, invalid decodes and holes between reachable blocks.
    let mut expected = address;
    for (&at, i) in &g.map {
        if at != expected || matches!(&i.flow,Flow::Stop(s) if !s.starts_with("no return at")) {
            return None;
        }
        expected = i.next;
    }
    (expected == from.checked_add(last as u64)?).then_some(f)
}

pub(crate) fn discover(b: &mut BinaryInfo, text: Option<Region>) {
    let Some(mode) = abi(b) else { return };
    if b.raw || b.truncated || !matches!(read(&b.data, 16, 2), Some(2 | 3)) {
        return;
    }
    let regions: Vec<Region> = if let Some(r) = text {
        vec![r]
    } else {
        Image::new(b, mode)
            .ranges
            .iter()
            .filter(|(_, _, flags)| flags & 1 != 0)
            .take(16)
            .map(|&(v, d, _)| (v, d.as_ptr() as usize - b.data.as_ptr() as usize, d.len()))
            .collect()
    };
    if regions.is_empty() {
        return;
    }
    if text.is_none() && b.funcs.is_empty() {
        if let Some(frame) = segment_frames(b, &Image::new(b, mode)) {
            // Most systems put all executable code in one segment.
            for &code in &regions {
                frames(b, code, frame);
                if !b.funcs.is_empty() {
                    break;
                }
            }
        }
    }
    let im = Image::new(b, mode);
    let mut map: BTreeMap<_, _> = b.funcs.iter().map(|f| (f.address, f.clone())).collect();
    let unnamed = !map.values().any(|f| !f.name.starts_with("sub_"));
    if b.entry != 0 {
        insert(&mut map, &regions, b.entry, mode == 0, "entry");
    }
    let candidate = if !map.values().any(|f| f.name == "main") {
        startup(&im, &regions)
    } else {
        None
    };
    if let Some(addr) = candidate {
        insert(&mut map, &regions, addr, mode == 0, "call");
    }
    if unnamed || map.values().any(|f| f.name.starts_with("sub_")) {
        let mut todo: Vec<_> = map.keys().rev().copied().collect();
        let mut budget = 100_000usize;
        while let Some(a) = todo.pop() {
            if budget == 0 || map.len() >= 8192 {
                break;
            }
            let f = &map[&a];
            budget = budget.saturating_sub(1 + f.size / 8);
            let Ok(g) = decode(&im, f) else { continue };
            for (&site, i) in &g.map {
                let Flow::Call(t) = i.flow else { continue };
                if i.via_got
                    || !i.text.is_empty()
                    || t == i.next
                    || t == site
                    || g.map.contains_key(&t)
                    || im.import_target(t, i).is_some()
                {
                    continue;
                }
                if insert(&mut map, &regions, t, mode == 0, "call") {
                    todo.push(t)
                }
            }
        }
    }
    if unnamed && mode == 1 && map.len() < 8192 {
        let ordered = map.values().collect::<Vec<_>>();
        let extra = ordered.windows(2).take(4096)
            .filter_map(|pair| padded_frame(&im, pair[0], pair[1], &regions))
            .take((8192-map.len()).min(256)).collect::<Vec<_>>();
        for f in extra { map.entry(f.address).or_insert(f); }
    }
    let mut list = map.into_values().collect::<Vec<_>>();
    for j in 0..list.len() {
        if guessed(&list[j]) && j + 1 < list.len() {
            list[j].size = list[j]
                .size
                .min((list[j + 1].address - list[j].address) as usize)
        }
    }
    for f in &mut list {
        if Some(f.address) == candidate && f.name.starts_with("sub_") {
            f.name = "main".into()
        }
    }
    b.funcs = list;
}
fn role(f: &Function, external: &BTreeSet<String>, reachable: bool) -> &'static str {
    if f.name == "main" {
        return "main";
    }
    if matches!(
        f.name.as_str(),
        "_start"
            | "_init"
            | "_fini"
            | "call_weak_fn"
            | "__libc_csu_init"
            | "__libc_csu_fini"
            | "__do_global_dtors_aux"
            | "frame_dummy"
            | "register_tm_clones"
            | "deregister_tm_clones"
    ) || external.contains("__libc_start_main")
    {
        return "runtime";
    }
    if matches!(
        f.name.as_str(),
        "rust_eh_personality"
            | "__rust_alloc"
            | "__rust_dealloc"
            | "__rust_realloc"
            | "__rust_alloc_zeroed"
            | "__rust_start_panic"
            | "__rust_probestack"
            | "_dl_relocate_static_pie"
            | "__rdl_alloc" | "__rdl_dealloc" | "__rdl_realloc" | "__rdl_alloc_zeroed"
    ) {
        return "runtime";
    }
    if f.name.starts_with("_R") || f.name.starts_with("_ZN") {
        let path = ident(f);
        if [
            "rust_std_",
            "rust_core_",
            "rust_alloc_",
            "rust_panic_unwind_",
            "rust_compiler_builtins_",
        ]
        .iter()
        .any(|k| path.starts_with(k))
        {
            return "rust-library";
        }
    }
    if reachable {
        return "from-main";
    }
    if f.name.starts_with("sub_")
        && external
            .iter()
            .any(|s| matches!(s.as_str(), "__gmon_start__" | "__cxa_finalize"))
    {
        return "runtime";
    }
    "unknown"
}
pub(super) fn roles(
    b: &BinaryInfo,
    im: &Image,
    graphs: &BTreeMap<u64, Graph>,
) -> BTreeMap<u64, &'static str> {
    let mut externals: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&a, g) in graphs {
        for i in g.map.values() {
            if let Flow::Call(t) | Flow::Jump(t) = i.flow {
                if let Some((name, _)) = im.import_target(t, i) {
                    externals.entry(a).or_default().insert(name.into());
                } else if graphs.contains_key(&t) {
                    children.entry(a).or_default().push(t)
                }
            }
        }
    }
    let mut q: Vec<_> = b
        .funcs
        .iter()
        .filter(|f| f.name == "main")
        .map(|f| f.address)
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(a) = q.pop() {
        if seen.insert(a) {
            if let Some(c) = children.get(&a) {
                q.extend(c)
            }
        }
    }
    let empty = BTreeSet::new();
    b.funcs
        .iter()
        .map(|f| {
            (
                f.address,
                role(
                    f,
                    externals.get(&f.address).unwrap_or(&empty),
                    seen.contains(&f.address),
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_checked_frames() {
        // CIE and one PC-relative FDE covering the first 12 bytes of code.
        let mut bytes = crate::machine::parse(
            "0d000000 00000000 017a5200 017810 011b 0d000000 15000000",
            false,
        )
        .unwrap();
        bytes.extend_from_slice(&(-0x1019i32).to_le_bytes());
        bytes.extend_from_slice(&12u32.to_le_bytes());
        bytes.push(0);
        let full = bytes.len();
        let mut b = crate::machine::input(
            std::path::Path::new("x.raw"),
            Some("x86_64"),
            0,
            Some(&bytes),
        )
        .unwrap();
        b.funcs.clear();
        for len in 0..full {
            frames(&mut b, (0x1000, 0, 20), (0x2000, 0, len));
        }
        assert!(b.funcs.is_empty());
        frames(&mut b, (0x1000, 0, 20), (0x2000, 0, full));
        assert_eq!(b.funcs.len(), 1);
        assert_eq!((b.funcs[0].address, b.funcs[0].size), (0x1000, 12));
        b.funcs.clear();
        frames(&mut b, (0x1000, 0, 11), (0x2000, 0, full));
        assert!(b.funcs.is_empty());
        b.data[21] = 0xff;
        frames(&mut b, (0x1000, 0, 20), (0x2000, 0, full));
        assert!(b.funcs.is_empty());
    }
}
