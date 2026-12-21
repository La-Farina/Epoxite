//! Static navigation over reachable decoded blocks. Addresses in column
//! one always select code, even when the target is external data.
use super::*;

fn target(i: &Inst) -> Vec<u64> {
    match i.flow {
        Flow::Return | Flow::Stop(_) => vec![],
        Flow::Jump(t) => vec![t],
        Flow::Branch(_, t) => vec![t, i.next],
        _ => vec![i.next],
    }
}
fn blocks(g: &Graph, dot: bool) -> Vec<String> {
    let mut heads = g.heads.clone();
    heads.insert(g.start);
    for i in g.map.values() {
        if matches!(i.flow, Flow::Branch(..) | Flow::Jump(_)) {
            heads.extend(target(i).into_iter().filter(|t| g.map.contains_key(t)));
        }
    }
    let mut ends = BTreeMap::new();
    let mut pred: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for &h in &heads {
        let mut pc = h;
        while let Some(i) = g.map.get(&pc) {
            if matches!(i.flow, Flow::Next | Flow::Call(_))
                && !heads.contains(&i.next)
                && g.map.contains_key(&i.next)
            {
                pc = i.next;
                continue;
            }
            for t in target(i) {
                if heads.contains(&t) {
                    pred.entry(t).or_default().insert(h);
                }
            }
            ends.insert(h, (pc, i));
            break;
        }
    }
    // A back edge closes a natural loop only if its header dominates the latch.
    let mut loops: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    if heads.len() <= 256 {
        let mut dom: BTreeMap<_, _> = heads
            .iter()
            .map(|&h| {
                (
                    h,
                    if h == g.start {
                        BTreeSet::from([h])
                    } else {
                        heads.clone()
                    },
                )
            })
            .collect();
        for _ in 0..heads.len() {
            let mut changed = false;
            for (&h, from) in &pred {
                if h == g.start {
                    continue;
                }
                let mut set = dom[&h].clone();
                for p in from {
                    set.retain(|v| *v == h || dom[p].contains(v))
                }
                if set != dom[&h] {
                    dom.insert(h, set);
                    changed = true
                }
            }
            if !changed {
                break;
            }
        }
        for (&h, from) in &pred {
            for &p in from {
                if !dom[&p].contains(&h) {
                    continue;
                }
                let body = loops.entry(h).or_insert_with(|| BTreeSet::from([h]));
                let mut todo = vec![p];
                while let Some(v) = todo.pop() {
                    if body.insert(v) {
                        todo.extend(pred.get(&v).into_iter().flatten().copied())
                    }
                }
            }
        }
    }
    if dot {
        let mut lines = vec![
            "digraph flow {".into(),
            "  node [shape=box,fontname=monospace];".into(),
        ];
        for (&h, &(_, ins)) in &ends {
            let tag = match ins.flow {
                Flow::Return => " return",
                Flow::Stop(_) => " partial",
                _ if loops.contains_key(&h) => " loop",
                _ => "",
            };
            lines.push(format!("  n{h:x} [label=\"{h:#x}{tag}\"];"));
            for (ix, to) in target(ins).iter().enumerate() {
                let name = if matches!(ins.flow, Flow::Branch(..)) {
                    if ix == 0 {
                        "taken"
                    } else {
                        "else"
                    }
                } else {
                    "next"
                };
                lines.push(format!("  n{h:x} -> n{to:x} [label=\"{name}\"];"));
            }
        }
        lines.push("}".into());
        return lines;
    }
    ends.into_iter()
        .map(|(h, (pc, i))| {
            let depth = loops.values().filter(|b| b.contains(&h)).count();
            let kind = if loops.contains_key(&h) {
                format!("loop {depth}")
            } else if depth > 0 {
                format!("body {depth}")
            } else if h == g.start {
                "entry".into()
            } else {
                "block".into()
            };
            let edge = match &i.flow {
                Flow::Return => "return".into(),
                Flow::Stop(msg) => format!("partial  {msg}"),
                Flow::Branch(_, t) => format!("taken {t:#x}  else {:#x}", i.next),
                Flow::Jump(t) if !heads.contains(t) => format!("tail {t:#x}"),
                _ => format!("next {:#x}", target(i)[0]),
            };
            let incoming = pred
                .get(&h)
                .into_iter()
                .flatten()
                .map(|p| format!("{p:#x}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{h:#x}  {kind:8}  {edge}  ·  ends {pc:#x}  from [{incoming}]")
        })
        .collect()
}
fn category(s: &str) -> Option<&'static str> {
    let has = |names: &[&str]| names.iter().any(|k| s.contains(k));
    if has(&["unicode", "utf8", "utf_8", "from_utf", "char_indices"]) {
        Some("Unicode")
    } else if has(&[
        "HashMap",
        "HashSet",
        "BTree",
        "hashbrown",
        "RawVec",
        "VecDeque",
        "alloc::vec",
        "5alloc3vec",
    ]) {
        Some("collection")
    } else if has(&[
        "std::fs", "std::io", "3std2fs", "3std2io", "fopen", "fread", "fwrite", "fclose",
    ]) || matches!(s, "open" | "open64" | "read" | "write" | "close" | "lseek")
    {
        Some("file/io")
    } else if has(&[
        "alloc::string",
        "String",
        "core::str",
        "4core3str",
        "strlen",
        "strcmp",
        "strstr",
    ]) {
        Some("string")
    } else if has(&[
        "malloc",
        "realloc",
        "calloc",
        "__rust_alloc",
        "__rust_dealloc",
    ]) || s == "free"
    {
        Some("allocation")
    } else {
        None
    }
}
fn data_label(im: &Image, a: u64) -> Option<String> {
    for &(base, d, flags) in &im.ranges {
        if flags & 1 != 0 || a < base {
            continue;
        }
        let Ok(off) = usize::try_from(a - base) else {
            continue;
        };
        let Some(bytes) = d.get(off..).filter(|s| !s.is_empty()) else {
            continue;
        };
        if flags & 2 != 0 {
            return Some("writable global".into());
        }
        let b = &bytes[..bytes.len().min(64)];
        let n = b
            .iter()
            .position(|v| *v == 0 || *v < 9 || (*v > 13 && *v < 32))
            .unwrap_or(b.len());
        if n >= 3 {
            if let Ok(s) = std::str::from_utf8(&b[..n]) {
                return Some(format!("text? {:?}", s));
            }
        }
        return Some("read-only data".into());
    }
    None
}
fn readable_symbol(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((head, tail)) = rest.split_once('[') {
        out.push_str(head);
        if let Some((hash, after)) = tail.split_once("]::") {
            if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                out.push_str("::");
                rest = after;
                continue;
            }
        }
        out.push('[');
        rest = tail;
    }
    out.push_str(rest);
    out
}
// Use a bounded batch on stdin. Keep original identifiers for address selection.
fn display_names(b: &BinaryInfo) -> Option<BTreeMap<&str, String>> {
    let mut names = BTreeMap::new();
    let mut input = String::new();
    for f in &b.funcs {
        let s = f.name.as_str();
        if (s.starts_with("_R") || s.starts_with("_ZN"))
            && s.len() < 1024
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.$".contains(&c))
        {
            names.insert(s, String::new());
            if names.len() >= 4096 {
                break;
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    for s in names.keys() {
        writeln!(input, "{s}").ok()?;
    }
    let mut proc = Command::new("c++filt")
        .args(["-s", "rust", "-p"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = proc.stdin.take()?;
    let mut stream = proc.stdout.take()?;
    let send = std::thread::spawn(move || pipe.write_all(input.as_bytes()));
    let mut output = String::new();
    use std::io::Read;
    let read = (&mut stream)
        .take(4 * 1024 * 1024)
        .read_to_string(&mut output);
    drop(stream);
    let status = proc.wait().ok()?;
    send.join().ok()?.ok()?;
    if !status.success() || read.ok()? >= 4 * 1024 * 1024 || output.lines().count() != names.len() {
        return None;
    }
    for (name, line) in names.values_mut().zip(output.lines()) {
        *name = readable_symbol(line)
    }
    Some(names)
}

pub(crate) fn rows(b: &BinaryInfo, cmd: &str, addr: Option<u64>) -> io::Result<Vec<String>> {
    if matches!(cmd, "Blocks" | "blocks" | "dot") {
        let f = b
            .funcs
            .iter()
            .find(|f| Some(f.address) == addr)
            .ok_or_else(|| {
                io::Error::other("Select a function with --function NAME or 0xADDRESS")
            })?;
        let im = Image::new(
            b,
            abi(b).ok_or_else(|| io::Error::other("Unsupported CPU"))?,
        );
        return Ok(blocks(
            &decode(&im, f).map_err(io::Error::other)?,
            cmd == "dot",
        ));
    }
    let lib = matches!(cmd, "libraries" | "Library calls" | "libraries-all");
    let display = display_names(b).unwrap_or_default();
    let (_, gs, _, im) = Plan::scan(b, None);
    let names = b
        .funcs
        .iter()
        .map(|f| (f.address, f.name.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut out = vec![];
    for (&from, g) in &gs {
        let local = addr.is_none_or(|a| a == from);
        for (&pc, i) in &g.map {
            if let Some((to, k)) = edge(g, i) {
                if !local && Some(to) != addr {
                    continue;
                }
                let name = im
                    .import_target(to, i)
                    .map(|p| p.0)
                    .or_else(|| names.get(&to).copied())
                    .unwrap_or("unknown");
                let label = display.get(name).map(String::as_str).unwrap_or(name);
                let class = category(label).or_else(|| category(name));
                if lib
                    && cmd != "libraries-all"
                    && addr.is_none()
                    && (class == Some("allocation") || label.contains("drop_in_place"))
                {
                    continue;
                }
                if lib && class.is_none() {
                    continue;
                }
                let jump = if local && names.contains_key(&to) {
                    to
                } else {
                    pc
                };
                let relation = if local { k } else { "caller" };
                out.push(format!(
                    "{jump:#x}  {relation}  {from:#x} at {pc:#x} → {to:#x}  {}  {}",
                    class.unwrap_or(""),
                    label.chars().take(180).collect::<String>().escape_default()
                ));
            } else if local && !lib {
                let a = i
                    .pc_address
                    .or_else(|| if im.abi == 0 { i.known } else { None })
                    .map(|p| p.1)
                    .or(i.slot)
                    .or(i.const_vector.map(|p| p.1));
                if let Some(a) = a {
                    if let Some(tag) = data_label(&im, a) {
                        out.push(format!("{pc:#x}  {tag}  → {a:#x}  in {from:#x}"));
                    }
                }
            }
        }
    }
    Ok(out)
}
pub(crate) fn command(args: &[String]) -> io::Result<()> {
    let mut it = args.iter().skip(1);
    let mut dot = false;
    let mut all = false;
    let mut to = None;
    let mut key = None;
    let mut raw = None;
    let usage =
        || io::Error::other("Use blocks|xrefs|libraries|types FILE [--function KEY] [--raw ARCH]");
    let path = it.next().ok_or_else(usage)?;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--to" if args[0] == "xrefs" => {
                to = Some(
                    u64::from_str_radix(it.next().ok_or_else(usage)?.trim_start_matches("0x"), 16)
                        .map_err(|_| usage())?,
                )
            }
            "--all" if args[0] == "libraries" => all = true,
            "--dot" if args[0] == "blocks" => dot = true,
            "--function" => key = Some(it.next().ok_or_else(usage)?),
            "--raw" => raw = Some(it.next().ok_or_else(usage)?.as_str()),
            _ => return Err(usage()),
        }
    }
    let b = open(path, raw)?;
    let addr = key.map(|s| name(&b, s)).transpose()?;
    if args[0] == "types" {
        return types(&b, addr);
    }
    let mut lines = rows(
        &b,
        if dot {
            "dot"
        } else if all {
            "libraries-all"
        } else {
            &args[0]
        },
        addr,
    )?;
    if let Some(t) = to {
        let key = format!("{t:#x}");
        lines.retain(|l| {
            l.split_once("→ ")
                .and_then(|(_, v)| v.split_whitespace().next())
                == Some(&key)
        });
        for l in &mut lines {
            if let Some((_, site)) = l.split_once(" at ") {
                if let Some(pc) = site.split_whitespace().next() {
                    *l = format!("{pc}  reference  {l}");
                }
            }
        }
    }
    let mut out = io::stdout().lock();
    if lines.is_empty() {
        writeln!(out, "No matching references in decoded code.")?
    }
    for line in lines {
        writeln!(out, "{line}")?
    }
    Ok(())
}
fn types(b: &BinaryInfo, addr: Option<u64>) -> io::Result<()> {
    let o = recover_mode(b, false, true)?;
    let names = b
        .funcs
        .iter()
        .filter(|f| addr.is_none_or(|a| a == f.address))
        .map(|f| (ident(f), f.address))
        .collect::<BTreeMap<_, _>>();
    let mut out = io::stdout().lock();
    for line in o.source.lines() {
        if let Some(s) = line.strip_prefix("pub fn ") {
            if let Some(a) = s.split_once('(').and_then(|(n, _)| names.get(n)) {
                writeln!(out, "{a:#x}  inferred  {}", line.trim_end_matches(" {"))?
            }
        }
    }
    if let Some(a) = addr {
        if let Some(f) = b.funcs.iter().find(|f| f.address == a) {
            let im = Image::new(
                b,
                abi(b).ok_or_else(|| io::Error::other("Unsupported CPU"))?,
            );
            if let Ok(g) = decode(&im, f) {
                let regs: &[u8] = match im.abi {
                    0 => &[0, 1, 2, 3, 4, 5, 6, 7],
                    1 => &[7, 6, 2, 1, 8, 9],
                    _ => &[],
                };
                let mut live = regs.iter().copied().collect::<BTreeSet<_>>();
                let mut pc = a;
                // Only entry-block reads before the base register is overwritten.
                while let Some(ins) = g.map.get(&pc) {
                    if let Some(l) = ins.load {
                        if live.contains(&l.base) && l.index.is_none() && l.offset >= 0 {
                            let arg = regs.iter().position(|&r| r == l.base).unwrap();
                            writeln!(
                                out,
                                "{pc:#x}  pointer candidate  argument {}  +{}  {}-bit load",
                                arg + 1,
                                l.offset,
                                l.bits
                            )?;
                        }
                        if l.post != 0 {
                            live.remove(&l.base);
                        }
                    }
                    for reg in &ins.written {
                        live.remove(reg);
                    }
                    if !matches!(ins.flow, Flow::Next) || g.heads.contains(&ins.next) {
                        break;
                    }
                    pc = ins.next;
                }
            }
        }
    }
    drop(out);
    if b.raw {
        return Ok(());
    }
    let status = Command::new("python3")
        .args(["-I", "-c", include_str!("lift_types.py")])
        .arg(&b.path)
        .arg(addr.map(|a| format!("{a:x}")).unwrap_or_default())
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Debug type extraction failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_rust_symbol() {
        assert_eq!(
            readable_symbol("std[0123456789abcdef]::io::stdin"),
            "std::io::stdin"
        );
        assert_eq!(readable_symbol("[u32]::len"), "[u32]::len");
    }
    #[test]
    fn nested_latches_and_early_exit() {
        let mut g = Graph {
            map: BTreeMap::new(),
            heads: BTreeSet::from([1]),
            start: 1,
            cost: 0,
        };
        for (pc, flow) in [
            (1, Flow::Branch("".into(), 6)),
            (2, Flow::Next),
            (3, Flow::Branch("".into(), 3)),
            (4, Flow::Branch("".into(), 2)),
            (5, Flow::Return),
            (6, Flow::Return),
        ] {
            g.map.insert(
                pc,
                Inst {
                    flow,
                    next: pc + 1,
                    ..Default::default()
                },
            );
        }
        let r = blocks(&g, false);
        assert!(r.iter().any(|s| s.starts_with("0x3  loop 2")));
        assert_eq!(r.iter().filter(|s| s.contains("return")).count(), 2);
    }
    #[test]
    fn conservative_symbol_categories() {
        assert_eq!(category("std::fs::read"), Some("file/io"));
        assert_eq!(category("core::str::from_utf8"), Some("Unicode"));
        assert_eq!(category("alloc::collections::HashMap"), Some("collection"));
        assert_eq!(category("sub_2a"), None);
    }
}
