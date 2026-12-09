//! Whole-program static audit for AArch64 ELF binaries.
//!
//! This deliberately does not pretend an unhandled main()/CRT function has
//! been decompiled. It reports direct dependencies and control-flow evidence
//! while preserving the original readable-only Rust output.
use crate::binary::{BinaryInfo, Function};
use crate::decompile_aarch64_calls::{self, Call};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}
fn text_function_exists(source: &str, name: &str) -> bool {
    source.contains(&format!("pub fn {name}(")) ||
    source.contains(&format!("pub unsafe fn {name}("))
}
fn name_of(f: &Function) -> String {
    crate::decompile_aarch64_cfg::source_name(&f.name, f.address)
}
fn resolve<'a>(info: &'a BinaryInfo, call: &Call) -> Option<&'a Function> {
    call.target.and_then(|addr| info.funcs.iter().find(|f| f.address == addr))
        .or_else(|| call.name.as_deref().and_then(|name| info.funcs.iter().find(|f| f.name == name)))
}
fn reachable_from_main(info: &BinaryInfo, all: &[Call]) -> BTreeSet<String> {
    let mut visited = BTreeSet::new();
    let Some(main) = info.funcs.iter().find(|f| f.name == "main")
        .or_else(|| crate::decompile_aarch64_flow::find_main(info)
            .and_then(|candidate| info.funcs.iter().find(|f| f.address == candidate.address)))
        else { return visited; };
    let mut queue = VecDeque::new();
    queue.push_back(main.name.clone());
    while let Some(name) = queue.pop_front() {
        if !visited.insert(name.clone()) { continue; }
        if visited.len() > 2000 { break; }
        for call in all.iter().filter(|c| c.caller == name) {
            if let Some(target) = resolve(info, call) {
                if !visited.contains(&target.name) { queue.push_back(target.name.clone()); }
            }
        }
    }
    visited
}

#[derive(Default)]
struct Control {
    conditional: usize,
    backward: usize,
    forward: usize,
    returns: usize,
    indirect: usize,
    outside: usize,
}
fn signed_offset(raw: u32, bits: u8, shift: u8) -> i64 {
    let mask = (1_u64 << bits) - 1;
    let n = (raw as u64) & mask;
    let sign_bit = 1_u64 << (bits - 1);
    let signed = if n & sign_bit == 0 { n as i64 } else { (n as i64) - (1_i64 << bits) };
    signed << shift
}
fn control(info: &BinaryInfo, func: &Function) -> Control {
    let mut result = Control::default();
    if info.arch != "aarch64" && info.arch != "arm64" { return result; }
    let start = func.address;
    let end = start.saturating_add(func.size as u64);
    for (i, chunk) in info.bytes_for(func).chunks_exact(4).enumerate() {
        let op = u32::from_le_bytes(chunk.try_into().expect("four-byte chunk"));
        let pc = start.saturating_add(i as u64 * 4);
        let offset = if (op & 0xff00_0010) == 0x5400_0000 { // B.cond
            result.conditional += 1;
            Some(signed_offset((op >> 5) & 0x7ffff, 19, 2))
        } else if (op & 0x7e00_0000) == 0x3400_0000 { // CBZ/CBNZ
            result.conditional += 1;
            Some(signed_offset((op >> 5) & 0x7ffff, 19, 2))
        } else if (op & 0x7e00_0000) == 0x3600_0000 { // TBZ/TBNZ
            result.conditional += 1;
            Some(signed_offset((op >> 5) & 0x3fff, 14, 2))
        } else if (op & 0xfc00_0000) == 0x1400_0000 { // B, not BL
            Some(signed_offset(op & 0x03ff_ffff, 26, 2))
        } else {
            if (op & 0xffff_fc1f) == 0xd65f_0000 { result.returns += 1; }
            if (op & 0xffff_fc1f) == 0xd61f_0000 ||
                (op & 0xffff_fc1f) == 0xd63f_0000 { result.indirect += 1; }
            None
        };
        if let Some(delta) = offset {
            let dest = pc as i128 + delta as i128;
            if dest < start as i128 || dest >= end as i128 {
                result.outside += 1;
            } else if dest < pc as i128 { result.backward += 1; }
            else { result.forward += 1; }
        }
    }
    result
}

pub fn report(info: &BinaryInfo) -> String {
    let calls = decompile_aarch64_calls::calls(info);
    let main = reachable_from_main(info, &calls);
    let (source, _) = info.generated_source();
    let (raw, _) = info.generated_source_raw();
    let mut out = format!("Epoxite v0.k whole-program audit (static; source signatures uncertain)\n\
file: {}\nformat: {}\narch: {}\nfunction ranges: {}\n",
        info.path.display(), info.format, info.arch, info.funcs.len());
    if !main.is_empty() {
        let supported = info.funcs.iter().filter(|f| main.contains(&f.name) && text_function_exists(&source, &name_of(f))).count();
        out.push_str(&format!("main-reachable local functions: {supported}/{} readable\n", main.len()));
        if !info.funcs.iter().any(|f| f.name == "main") {
            if let Some(candidate) = crate::decompile_aarch64_flow::find_main(info) {
                out.push_str(&format!("stripped main inferred at 0x{:x} ({}); source symbol absent\n",
                    candidate.address, candidate.source));
            }
        }
        out.push_str("Unreachable from main does NOT necessarily mean unused or runtime-only.\n");
    } else { out.push_str("main not found; source-level application grouping unavailable.\n"); }
    out.push_str("\nADDRESS          BYTES  RUST         REGION       BRANCHES/BACKEDGES  CALLS  SYMBOL\n");
    for f in info.funcs.iter().take(2000) {
        let name = name_of(f);
        let readable = text_function_exists(&source, &name);
        let lowlevel = text_function_exists(&raw, &name);
        let kind = if readable { "readable" } else if lowlevel { "raw-only" } else { "unsupported" };
        let region = if main.is_empty() { "unknown" }
                     else if main.contains(&f.name) { "from-main" }
                     else { "other" };
        let x = control(info, f);
        let count = calls.iter().filter(|c| c.caller == f.name).count();
        out.push_str(&format!("0x{:012x} {:>6}  {:<11}  {:<11}  {:>3}/{:<3}             {:>3}   {}\n",
            f.address, f.size, kind, region, x.conditional, x.backward, count, f.name));
        if !readable && main.contains(&f.name) {
            out.push_str("      [not recovered] do not assume inferred calls or registers reconstruct source behavior\n");
            if x.indirect > 0 { out.push_str("      [analysis] has indirect branch/call instructions\n"); }
            if x.outside > 0 { out.push_str("      [analysis] branches leave this function's discovered range\n"); }
        }
    }
    out.push_str("\nCoverage counts describe static recovery, NOT binary equivalence.\n");
    out
}

fn dot_escape(value: &str) -> String {
    value.chars().flat_map(|c| match c {
        '"' => "\\\"".chars().collect::<Vec<_>>(),
        '\\' => "\\\\".chars().collect::<Vec<_>>(),
        '\n' | '\r' => " ".chars().collect::<Vec<_>>(),
        _ => vec![c],
    }).collect()
}
pub fn graph_dot(info: &BinaryInfo) -> String {
    let calls = decompile_aarch64_calls::calls(info);
    let mut out = String::from("digraph epoxite_calls {\n  rankdir=LR;\n  node [shape=box];\n");
    let mut edges = BTreeSet::new();
    for call in calls.iter().take(20_000) {
        let target = resolve(info, call).map(|f| f.name.clone())
            .or_else(|| call.name.clone())
            .unwrap_or_else(|| call.target.map(|a| format!("0x{a:x}"))
                .unwrap_or_else(|| format!("indirect@0x{:x}", call.site)));
        let edge = (call.caller.clone(), target, call.tail);
        if edges.insert(edge.clone()) {
            out.push_str(&format!("  \"{}\" -> \"{}\" [label=\"{}\"];\n",
                dot_escape(&edge.0), dot_escape(&edge.1),
                if edge.2 { "tail" } else { "call" }));
        }
    }
    out.push_str("}\n");
    out
}

#[derive(Clone, Debug)]
struct Literal { address: u64, section: String, text: String }
fn literals(info: &BinaryInfo) -> Vec<Literal> {
    let b = &info.data;
    if !b.starts_with(b"\x7fELF") || b.get(4) != Some(&2) || b.get(5) != Some(&1) { return Vec::new(); }
    let Some(shoff) = u64_at(b, 40).and_then(|v| usize::try_from(v).ok()) else { return Vec::new() };
    let Some(entry) = u16_at(b, 58).map(usize::from) else { return Vec::new() };
    let Some(count) = u16_at(b, 60).map(usize::from) else { return Vec::new() };
    let Some(names_id) = u16_at(b, 62).map(usize::from) else { return Vec::new() };
    if count > 8192 || entry < 64 || count == 0 { return Vec::new(); }
    let mut sections = Vec::new();
    for i in 0..count {
        let Some(at) = i.checked_mul(entry).and_then(|v| v.checked_add(shoff)) else { return Vec::new(); };
        let Some(raw) = b.get(at..at.saturating_add(64)) else { return Vec::new(); };
        let name = u32_at(raw,0).unwrap_or(0) as usize;
        let offset = u64_at(raw,24).unwrap_or(u64::MAX);
        let size = u64_at(raw,32).unwrap_or(0);
        let addr = u64_at(raw,16).unwrap_or(0);
        sections.push((name, offset, size, addr));
    }
    let Some((_, nameoff, namesize, _)) = sections.get(names_id).copied() else { return Vec::new() };
    let Some(names_end) = nameoff.checked_add(namesize).and_then(|v| usize::try_from(v).ok()) else { return Vec::new() };
    let Some(names_start) = usize::try_from(nameoff).ok() else { return Vec::new() };
    let Some(names) = b.get(names_start..names_end) else { return Vec::new() };
    let mut out = Vec::new();
    for (name_index, offset, size, addr) in sections {
        let Some(raw_name) = names.get(name_index..) else { continue };
        let cut = raw_name.iter().position(|v| *v == 0).unwrap_or(raw_name.len());
        let section = String::from_utf8_lossy(&raw_name[..cut]).to_string();
        if !(section == ".rodata" || section.starts_with(".rodata.")) { continue; }
        let Some(from) = usize::try_from(offset).ok() else { continue; };
        let Some(to) = offset.checked_add(size).and_then(|v| usize::try_from(v).ok()) else { continue; };
        let Some(slice) = b.get(from..to) else { continue; };
        let mut start = 0;
        for (i, &v) in slice.iter().enumerate() {
            if v != 0 { continue; }
            let candidate = &slice[start..i];
            if (4..=1024).contains(&candidate.len()) &&
               candidate.iter().all(|c| c.is_ascii_graphic() || *c == b'\n' || *c == b'\t' || *c == b'\r' || *c == b' ') {
                let text = String::from_utf8_lossy(candidate).into_owned();
                out.push(Literal { address: addr.saturating_add(start as u64), section: section.clone(), text });
                if out.len() >= 5000 { return out; }
            }
            start = i + 1;
        }
    }
    out
}
fn escaped(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        '\n' => "\\n".chars().collect::<Vec<_>>(),
        '\r' => "\\r".chars().collect::<Vec<_>>(),
        '\t' => "\\t".chars().collect::<Vec<_>>(),
        '\\' => "\\\\".chars().collect::<Vec<_>>(),
        _ => vec![c],
    }).collect()
}
pub fn strings_report(info: &BinaryInfo) -> String {
    let mut out = String::from("address\tsection\tutf8_string\n");
    for s in literals(info) {
        out.push_str(&format!("0x{:x}\t{}\t{}\n", s.address, s.section, escaped(&s.text)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_offsets() {
        assert_eq!(signed_offset(0x7ffff,19,2),-4);
        assert_eq!(signed_offset(0x1,19,2),4);
        assert_eq!(signed_offset(0x3ffffff,26,2),-4);
    }
    #[test]
    fn readable_identification_exact_prefix() {
        assert!(text_function_exists("pub unsafe fn example(a: u64) {}", "example"));
        assert!(!text_function_exists("pub fn example_extended() {}", "example"));
    }
    #[test]
    fn safe_dot_label_escape() {
        assert_eq!(dot_escape("hello\"world"), "hello\\\"world");
    }
}

