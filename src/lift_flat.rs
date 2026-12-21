//! Entry-driven recovery for headerless images. The original bytes are never
//! executed. Discovery starts only at supplied addresses and direct callees.
use super::*;
use std::fs;
use std::path::{Path, PathBuf};
const HELP:&str="epoxite recover FILE -o NEW_DIR [--format auto|bin|bits|hex] [--arch auto|aarch64|x86_64|x86] [--base ADDRESS] [--entry ADDRESS] [--start ADDRESS ...] [--expand] [--sweep] [--rom] [--strict]
--expand also writes analysis/expanded.rs for pure AArch64 W0 arithmetic streams.
--sweep tries consecutive functions after returns, including simple padding.
Addresses are absolute decimal or 0x hex. --rom assumes immutable in-image tables.
Raw output uses a generated integer ABI runner, not an inferred OS main.
--strict rejects a raw image unless every byte belongs to a supported function with no known gaps.";
fn error(s: impl Into<String>) -> io::Error {
    io::Error::other(s.into())
}
fn number(s: &str) -> io::Result<u64> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(h, 16)
    } else {
        s.parse()
    }
    .map_err(|_| error(format!("invalid address {s:?}")))
}

// Inline short branch trees with a bounded expansion. Backedges to the
// entry can use continue. Other cycles, calls and shared blocks use the
// existing checked dispatcher. Preserve every instruction's register effects.
pub(super) fn structure(g: &Graph) -> Option<String> {
    if g.map.len() > 128 || g.heads.len() > 16 {
        return None;
    }
    fn go(
        g: &Graph,
        mut pc: u64,
        seen: &mut BTreeSet<u64>,
        body: &mut String,
        looped: &mut bool,
    ) -> Option<()> {
        loop {
            if !seen.insert(pc) {
                if pc != g.start {
                    return None;
                }
                *looped = true;
                body.push_str("continue;\n");
                return Some(());
            }
            let ins = g.map.get(&pc)?;
            if g.heads.contains(&pc) {
                body.push_str("s.tick(1)?;\n")
            }
            body.push_str(&ins.text);
            match &ins.flow {
                Flow::Next => pc = ins.next,
                Flow::Jump(t) => pc = *t,
                Flow::Return => {
                    body.push_str("return Ok(());\n");
                    return Some(());
                }
                Flow::Branch(cond, t) => {
                    writeln!(body, "if {cond} {{").ok()?;
                    go(g, *t, seen, body, looped)?;
                    body.push_str("} else {\n");
                    go(g, ins.next, seen, body, looped)?;
                    body.push_str("}\n");
                    return Some(());
                }
                _ => return None,
            }
        }
    }
    let mut body = String::new();
    let mut repeat = false;
    go(g, g.start, &mut BTreeSet::new(), &mut body, &mut repeat)?;
    Some(if repeat {
        format!("loop {{\n{body}}}")
    } else {
        body
    })
}
fn valid(b: &BinaryInfo, pc: u64) -> bool {
    pc.checked_sub(b.base)
        .is_some_and(|off| off < b.data.len() as u64)
        && (b.arch != "aarch64" || pc % 4 == 0)
}
fn boundary(b: &BinaryInfo, starts: &BTreeSet<u64>, pc: u64) -> Function {
    let end = starts
        .range(pc + 1..)
        .next()
        .copied()
        .unwrap_or(b.base + b.data.len() as u64);
    Function {
        name: if pc == b.entry {
            "raw_entry".into()
        } else {
            format!("sub_{pc:x}")
        },
        address: pc,
        offset: (pc - b.base) as usize,
        size: (end - pc).min(65536) as usize,
    }
}
fn discover_calls(b: &mut BinaryInfo, mut starts: BTreeSet<u64>, sweep: bool) -> io::Result<()> {
    starts.insert(b.entry);
    if b.base
        .checked_add(b.data.len() as u64)
        .is_none_or(|end| end > u64::MAX - 4096 || b.arch == "x86" && end > 1u64 << 32)
    {
        return Err(error("address range exceeds architecture limits"));
    }
    for &pc in &starts {
        if !valid(b, pc) {
            return Err(error(format!(
                "invalid or unaligned function start {pc:#x}"
            )));
        }
    }
    let im = Image::new(
        b,
        abi(b).ok_or_else(|| {
            error("architecture ambiguous, specify --arch aarch64, x86_64 or x86")
        })?,
    );
    let mut todo: Vec<u64> = starts.iter().copied().collect();
    let mut budget = 500_000usize;
    while let Some(pc) = todo.pop() {
        if starts.len() > 4096 || budget == 0 {
            return Err(error("discovery limit reached, use a smaller image"));
        }
        let f = boundary(b, &starts, pc);
        let Ok(g) = decode(&im, &f) else {
            budget = budget.saturating_sub(4096);
            continue;
        };
        budget = budget.saturating_sub(g.map.len());
        if sweep
            && !g
                .map
                .values()
                .any(|i| matches!(i.flow, Flow::Stop(_)) || i.table.is_some())
        {
            if let Some(last) = g
                .map
                .values()
                .next_back()
                .filter(|i| matches!(i.flow, Flow::Return))
            {
                let mut next = last.next;
                let padding: &[u8] = if im.abi == 0 {
                    &[31, 32, 3, 213]
                } else {
                    &[0x90]
                };
                for _ in 0..32 {
                    let off = (next - b.base) as usize;
                    if starts.contains(&next)
                        || !b.data.get(off..).is_some_and(|d| d.starts_with(padding))
                    {
                        break;
                    }
                    next += padding.len() as u64;
                }
                if valid(b, next) && starts.insert(next) {
                    todo.push(next)
                }
            }
        }
        for ins in g.map.values() {
            let t = match ins.flow {
                Flow::Call(t) => t,
                Flow::Jump(t) if !g.heads.contains(&t) => t,
                _ => continue,
            };
            if valid(b, t) && starts.insert(t) {
                todo.push(t)
            }
        }
    }
    b.funcs = starts.iter().map(|&pc| boundary(b, &starts, pc)).collect();
    Ok(())
}
const RUNNER: &str = r#"// Generated integer-ABI harness. No input executable is launched.
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).map(|s| {
        if let Some(x) = s.strip_prefix("0x") {
            u64::from_str_radix(x,16)
        } else if s.starts_with('-') {
            s.parse::<i64>().map(|n| n as u64)
        } else {
            s.parse::<u64>()
        }.map_err(|_| format!("invalid integer {s}"))
    }).collect::<Result<Vec<_>,_>>()?;
    let mut memory = vec![0u8; 65536];
    let result = epoxite_recovered::raw_entry(&args, &mut memory)?;
    println!("{result}");
    Ok(())
}
"#;
fn raw_export(
    b: &mut BinaryInfo,
    starts: BTreeSet<u64>,
    dir: &Path,
    strict: bool,
    sweep: bool,
    expand: bool,
) -> io::Result<()> {
    let analysis = dir.join("analysis");
    fs::create_dir(dir.join("src"))?;
    fs::create_dir(&analysis)?;
    fs::write(analysis.join("image.bin"), &b.data)?;
    fs::write(dir.join("Cargo.toml"),"[package]\nname=\"epoxite_recovered\"\nversion=\"0.1.0\"\nedition=\"2021\"\n\n[workspace]\n")?;
    let mut ranges = String::from("start\tend_exclusive\tfile_offset\tlength\tstate\n");
    let mut edges = String::from("function\tsite\ttarget\tkind\tin_image\n");
    let mut report = String::from("address\tname\ttranslation\treadable\tdetails\n");
    let mut covered = vec![false; b.data.len()];
    let mut runnable = false;
    let mut gaps = 0;
    let mut linear = false;
    let mut count = 0;
    let stream = b.base == b.entry
        && starts.is_empty()
        && (b.data.len() > 4096 || expand)
        && b.base % 4 == 0
        && b.base.checked_add(b.data.len() as u64).is_some()
        && crate::linear::project(b, dir, expand)?;
    if expand && !stream {
        return Err(error("--expand needs a complete AArch64 W0 arithmetic stream from the base through RET, without extra starts"));
    }
    if stream {
        covered.fill(true);
        linear = true;
        runnable = true;
        count = 1;
        writeln!(
            report,
            "{:#x}\traw_entry\tarithmetic stream\tyes\tfull W0 stream ending in RET",
            b.base
        )
        .unwrap();
    } else {
        discover_calls(b, starts, sweep)?;
        let (_, graphs, _, _) = Plan::scan(b, None);
        let p = Plan::build(b, None);
        let (mut code, n) = p.emit(b, String::new(), 0, None);
        if n > 0 {
            typecheck(&code)?
        }
        let mut human = String::new();
        let mut num = 0;
        add_clean(b, &p, &mut human, &mut num);
        if num > 0 && typecheck(&human).is_ok() {
            fs::write(dir.join("src/readable.rs"), &human)?;
            code.push_str("\npub mod readable;\n");
        } else {
            human.clear()
        }
        let labels = names(&human);
        for f in &b.funcs {
            let a = f.address;
            let name = ident(f);
            let unit = p.units.get(&a);
            let (kind, note) = match unit {
                Some(u) if u.guard.is_some() => ("partial", u.guard.as_deref().unwrap()),
                Some(u) if u.structured.is_some() => ("structured", "checked register ABI"),
                Some(_) => ("register", "checked dispatcher"),
                None => (
                    "skipped",
                    p.errors
                        .get(&a)
                        .map(String::as_str)
                        .unwrap_or("no translation"),
                ),
            };
            let ok = unit.is_some_and(|u| u.guard.is_none());
            if !ok {
                gaps += 1
            } else {
                count += 1;
                if a == b.entry {
                    runnable = true
                }
            }
            writeln!(
                report,
                "{a:#x}\t{name}\t{kind}\t{}\t{note}",
                if labels.contains(name.as_str()) {
                    "yes"
                } else {
                    "no"
                }
            )
            .unwrap();
            if let Some(g) = graphs.get(&a) {
                for (&pc, i) in &g.map {
                    let unresolved = match i.flow {
                        Flow::Call(t) => !p.units.contains_key(&t),
                        Flow::Jump(t) => !g.heads.contains(&t) && !p.units.contains_key(&t),
                        Flow::Stop(_) => true,
                        _ => false,
                    };
                    if !unresolved && unit.is_some() {
                        covered[(pc - b.base) as usize..(i.next - b.base) as usize].fill(true);
                    }
                    let (target, k) = match i.flow {
                        Flow::Call(t) => (t, "call"),
                        Flow::Jump(t) if !g.heads.contains(&t) => (t, "tail"),
                        Flow::Branch(_, t) => (t, "branch"),
                        Flow::Jump(t) => (t, "jump"),
                        _ => continue,
                    };
                    writeln!(
                        edges,
                        "{a:#x}\t{pc:#x}\t{target:#x}\t{k}\t{}",
                        valid(b, target)
                    )
                    .unwrap();
                }
            }
        }
        fs::write(dir.join("src/lib.rs"), code)?;
        if runnable {
            fs::write(dir.join("src/main.rs"), RUNNER)?;
        }
    }
    let mut i = 0;
    while i < covered.len() {
        let start = i;
        let flag = covered[i];
        while i < covered.len() && covered[i] == flag {
            i += 1
        }
        writeln!(
            ranges,
            "{:#x}\t{:#x}\t{start}\t{}\t{}",
            b.base + start as u64,
            b.base + i as u64,
            i - start,
            if flag { "translated" } else { "unclaimed" }
        )
        .unwrap();
    }
    let bytes = covered.iter().filter(|v| **v).count();
    let summary=format!("{} · {} · base {:#x} · entry {:#x}\n{count} functions without known gaps, {gaps} partial or skipped\n{bytes}/{} bytes in translated instructions, {} unclaimed\n{}",b.arch,b.format,b.base,b.entry,b.data.len(),b.data.len()-bytes,if linear{"Generated arithmetic stream runner"}else if runnable{"Generated raw_entry integer runner"}else{"No runnable entry. Inspect analysis/coverage.tsv"});
    for (file, data) in [
        ("coverage.tsv", report),
        ("ranges.tsv", ranges),
        ("edges.tsv", edges),
    ] {
        fs::write(analysis.join(file), data)?
    }
    fs::write(dir.join("README.md"),format!("# Raw recovery\n\n{summary}\n\nThe input is stored as decoded bytes in `analysis/image.bin`. Ranges are half-open. Unclaimed bytes may be data, padding, unsupported instructions or undiscovered code. A partial function can include translated instructions. Counts do not prove behavioral equivalence.\n\nWhen present, `src/main.rs` is a generated test harness, not a recovered OS entry point. The register harness prints the unsigned return register. It assumes the Linux integer calling convention and 64 KiB of zeroed data memory. Pointer arguments use offsets. The original image is not mapped. Use the library API with your own memory for data-dependent inputs. The arithmetic stream runner accepts signed i32 inputs. Optional `src/readable.rs` contains inferred signatures. Check them against known inputs.\n"))?;
    println!("{summary}");
    if strict && (!runnable || gaps > 0 || bytes != covered.len()) {
        return Err(error(
            "strict recovery failed, retry without --strict to retain diagnostics",
        ));
    }
    Ok(())
}
fn publish(
    b: &mut BinaryInfo,
    starts: BTreeSet<u64>,
    dest: &Path,
    strict: bool,
    sweep: bool,
    expand: bool,
) -> io::Result<()> {
    if dest.symlink_metadata().is_ok() {
        return Err(error("choose an unused output directory"));
    }
    let stage = dest.with_file_name(format!(".epoxite-recover-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let r = (|| {
        raw_export(b, starts, &stage, strict, sweep, expand)?;
        if dest.symlink_metadata().is_ok() {
            return Err(error("destination appeared during export"));
        }
        fs::rename(&stage, dest)
    })();
    if r.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    r
}
pub(crate) fn run() -> io::Result<()> {
    let mut it = std::env::args_os().skip(2);
    let file = PathBuf::from(it.next().ok_or_else(|| error(HELP))?);
    if file == Path::new("--help") || file == Path::new("-h") {
        println!("{HELP}");
        return Ok(());
    }
    let mut dest = None;
    let mut arch = "auto".to_string();
    let mut format = "auto".to_string();
    let mut base = 0;
    let mut entry = None;
    let mut starts = BTreeSet::new();
    let mut strict = false;
    let mut sweep = false;
    let mut expand = false;
    let mut rom = false;
    while let Some(opt) = it.next() {
        let mut value = || {
            it.next()
                .and_then(|v| v.into_string().ok())
                .ok_or_else(|| error(HELP))
        };
        match opt.to_str() {
            Some("--arch" | "--raw") => arch = value()?,
            Some("--format") => format = value()?,
            Some("--base") => base = number(&value()?)?,
            Some("--entry") => entry = Some(number(&value()?)?),
            Some("--start") => {
                starts.insert(number(&value()?)?);
            }
            Some("-o" | "--output") => {
                dest = Some(PathBuf::from(it.next().ok_or_else(|| error(HELP))?))
            }
            Some("--expand") => expand = true,
            Some("--sweep") => sweep = true,
            Some("--rom") => rom = true,
            Some("--strict") => strict = true,
            _ => return Err(error(HELP)),
        }
    }
    let dest = dest.ok_or_else(|| error(HELP))?;
    if dest.file_name().is_none() || dest.extension().is_some_and(|x| x == "rs") {
        return Err(error("use a new project directory for -o"));
    }
    let mut b = match format.as_str() {
        "auto" => BinaryInfo::open(&file, None, base)?,
        "bin" | "hex" | "bits" => {
            use std::io::Read;
            let mut data = Vec::new();
            fs::File::open(&file)?
                .take(33554433)
                .read_to_end(&mut data)?;
            if data.len() > 33554432 {
                return Err(error("input exceeds 32 MiB"));
            }
            if format != "bin" {
                data = crate::machine::parse(
                    std::str::from_utf8(&data).map_err(|_| error("expected encoded text"))?,
                    format == "bits",
                )?;
            }
            crate::machine::input(&file, Some(&arch), base, Some(&data))?
        }
        _ => return Err(error(HELP)),
    };
    if b.truncated {
        return Err(error("input truncated, refusing recovery"));
    }
    if !b.raw {
        if !b.data.starts_with(b"\x7fELF")
            || arch != "auto"
            || base != 0
            || entry.is_some()
            || !starts.is_empty()
            || expand
            || sweep
            || rom
            || strict
        {
            return Err(error(
                "use plain recover for ELF, or --format bin for headerless bytes",
            ));
        }
        let mut recovered = recover_mode(&b, false, true)?;
        let mut view = style::View::Clean;
        if recovered.count == 0 {
            recovered = recover_mode(&b, true, false)?;
            view = style::View::Faithful;
            if recovered.count == 0 {
                return Err(error(
                    "no supported ELF functions, inspect epoxite coverage FILE",
                ));
            }
        }
        let rendered = style::render(&b, recovered.source, view, &recovered.report, false, true)?;
        style::save(&b, &dest, &rendered, &recovered.report)?;
        println!(
            "ELF export, {}",
            if dest.join("src/main.rs").exists() {
                "reconstructed main"
            } else {
                "library only, no recognized main"
            }
        );
    } else {
        b = crate::machine::configure(b, Some(&arch))?;
        b.entry = entry.unwrap_or(base);
        if arch == "auto" {
            if b.arch == "unknown" {
                let off = b
                    .entry
                    .checked_sub(base)
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| error("invalid entry"))?;
                let d = b
                    .data
                    .get(off..)
                    .ok_or_else(|| error("entry outside input"))?;
                let arm = d.chunks_exact(4).take(4096).any(|s| s == [192, 3, 95, 214]);
                if arm {
                    b.arch = "aarch64".into();
                    b.format = "Raw (guessed)".into()
                }
            }
            if b.arch == "unknown"
                && valid(&b, b.entry)
                && base
                    .checked_add(b.data.len() as u64)
                    .is_some_and(|v| v < u64::MAX - 4096)
            {
                let f = boundary(&b, &BTreeSet::new(), b.entry);
                if decode(&Image::new(&b, 1), &f).is_ok_and(|g| {
                    g.map.values().any(|i| matches!(i.flow, Flow::Return))
                        && !g.map.values().any(|i| matches!(i.flow, Flow::Stop(_)))
                }) {
                    b.arch = "x86_64".into();
                    b.format = "Raw (guessed)".into()
                }
            }
            if b.arch == "unknown" {
                return Err(error(
                    "unknown architecture, pass --arch aarch64, x86 or x86_64",
                ));
            }
            eprintln!(
                "Guessed {}. Override with --arch, especially for 32-bit x86.",
                b.arch
            );
        }
        if rom {
            b.format = "Flat ROM".into()
        }
        publish(&mut b, starts, &dest, strict, sweep, expand)?;
    }
    println!("Saved {}", dest.display());
    Ok(())
}

pub(crate) fn standalone(mut b: BinaryInfo) -> io::Result<String> {
    if b.truncated {
        return Err(error("raw image truncated"));
    }
    if let Some(stream) = crate::linear::emit(&b) {
        typecheck(&stream)?;
        return Ok(stream);
    }
    discover_calls(&mut b, BTreeSet::new(), false)?;
    let p = Plan::build(&b, None);
    if !p.units.get(&b.entry).is_some_and(|u| u.guard.is_none()) {
        return Err(error(
            "no supported raw entry. Use epoxite recover FILE --arch CPU -o DIR for diagnostics",
        ));
    }
    let (register, _) = p.emit(&b, String::new(), 0, Some(b.entry));
    let mut src = String::new();
    if let Some(f) = b.funcs.iter().find(|f| f.address == b.entry) {
        if let Some(code) = clean_bundle(&p, &b, f) {
            let pretty = format!("pub mod readable {{\n{code}\n}}\n");
            if typecheck(&pretty).is_ok() {
                src = pretty
            }
        }
    }
    src.push_str(&register);
    src.push_str(&RUNNER.replace("epoxite_recovered::raw_entry", "raw_entry"));
    typecheck(&src)?;
    eprintln!("Guessed {}. Generated an integer test harness for the reachable raw entry only. Use recover for byte coverage.",b.arch);
    Ok(src)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(a: &str, d: &str) -> BinaryInfo {
        crate::machine::input(
            Path::new("x.bin"),
            Some(a),
            0x1000,
            Some(&crate::machine::parse(d, false).unwrap()),
        )
        .unwrap()
    }
    #[test]
    fn calls_from_nonzero_entry() {
        let mut b = sample("x86_64", "89f801f0c3e8f6ffffff83c003c3");
        b.entry = 0x1005;
        discover_calls(&mut b, BTreeSet::new(), false).unwrap();
        assert_eq!(b.funcs.len(), 2);
        assert_eq!(b.funcs[0].size, 5);
        assert_eq!(b.funcs[1].name, "raw_entry");
        assert!(Plan::build(&b, None).units[&b.entry].guard.is_none());
    }
    #[test]
    fn scan_consecutive() {
        let mut b = sample("aarch64", "0000010bc0035fd61f2003d50000014bc0035fd6");
        discover_calls(&mut b, BTreeSet::new(), false).unwrap();
        assert_eq!(b.funcs.len(), 1);
        discover_calls(&mut b, BTreeSet::new(), true).unwrap();
        assert_eq!(b.funcs[1].address, 0x100c);
    }
    #[test]
    fn bad_entry() {
        let mut b = sample("aarch64", "0000010bc0035fd6");
        for pc in [0x1001, 0x1008, 0xfff] {
            b.entry = pc;
            assert!(discover_calls(&mut b, BTreeSet::new(), false).is_err());
        }
    }
    #[test]
    fn unresolved_edge_blocks_runner() {
        let b = sample("x86_64", "85ff7405e8ff000000c3");
        assert!(standalone(b).is_err());
    }
    #[test]
    fn rom_table_requires_opt_in() {
        let mut b=sample("x86_64","89ff83ff017707ff24fd20100000b805000000c3b807000000c3b809000000c314100000000000001a10000000000000");
        assert!(Plan::build(&b, None).units[&b.entry].guard.is_some());
        b.format = "Flat ROM".into();
        let p = Plan::build(&b, None);
        assert!(p.units[&b.entry].guard.is_none());
        assert!(clean(&p, &b.funcs[0]).unwrap().contains("match x"));
        b.data[32] = 0xff;
        assert!(Plan::build(&b, None).units[&b.entry].guard.is_some());
    }
}
