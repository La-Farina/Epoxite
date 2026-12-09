//! Epoxite v0.8: minimal AArch64 call graph and rigorously checked call wrappers.
//! No unsafe disassembly guesses: only BL/BLR and proven cross-function B edges.
//! ET_REL CALL26/JUMP26 relocations are resolved from ELF64 symbol tables.
use crate::binary::{BinaryInfo, Function};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Call {
    pub site: u64,
    pub caller: String,
    pub target: Option<u64>,
    pub name: Option<String>,
    pub tail: bool,
    pub indirect: bool,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}
fn str_at(data: &[u8], at: usize) -> Option<String> {
    let end = data.get(at..)?.iter().position(|&x| x == 0)?;
    Some(String::from_utf8_lossy(data.get(at..at.checked_add(end)?)?).into_owned())
}
#[derive(Copy, Clone)]
struct Section { kind: u32, at: usize, len: usize, entry: usize, link: usize, info: usize, name: usize, addr: u64 }
impl Section {
    fn parse(data: &[u8], at: usize) -> Option<Self> {
        Some(Self { kind: u32_at(data,at + 4)?, addr: u64_at(data,at + 16)?,
            at: usize::try_from(u64_at(data,at + 24)?).ok()?,
            len: usize::try_from(u64_at(data,at + 32)?).ok()?,
            link: u32_at(data,at + 40)? as usize,
            info: u32_at(data,at + 44)? as usize,
            entry: usize::try_from(u64_at(data,at + 56)?).ok()?,
            name: u32_at(data,at)? as usize })
    }
    fn bytes<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        data.get(self.at..self.at.checked_add(self.len)?)
    }
}
#[derive(Clone)]
struct Reloc { addr: Option<u64>, name: Option<String>, tail: bool }
fn call_relocations(info: &BinaryInfo) -> BTreeMap<u64, Reloc> {
    let mut result = BTreeMap::new();
    let bytes = &info.data;
    if !bytes.starts_with(b"\x7fELF") || bytes.get(4) != Some(&2) ||
        bytes.get(5) != Some(&1) || u16_at(bytes,16) != Some(1) { return result; }
    let Some(shoff) = u64_at(bytes,40).and_then(|v| usize::try_from(v).ok()) else { return result };
    let Some(ent) = u16_at(bytes,58).map(usize::from) else { return result };
    let Some(count) = u16_at(bytes,60).map(usize::from) else { return result };
    let Some(names_id) = u16_at(bytes,62).map(usize::from) else { return result };
    if ent < 64 || count == 0 || count > 8192 { return result; }
    let mut sections = Vec::new();
    for i in 0..count {
        let Some(at) = i.checked_mul(ent).and_then(|x| shoff.checked_add(x)) else { return result };
        let Some(section) = Section::parse(bytes,at) else { return result };
        sections.push(section);
    }
    let Some(names) = sections.get(names_id).and_then(|s| s.bytes(bytes)) else { return result };
    let Some((text_id, text)) = sections.iter().enumerate()
        .find(|(_,s)| matches!(str_at(names,s.name).as_deref(),Some(".text"))) else { return result };
    for section in sections.iter().filter(|s| s.kind == 4 && s.info == text_id && s.entry >= 24) {
        let Some(symbols) = sections.get(section.link) else { continue };
        if !matches!(symbols.kind,2 | 11) || symbols.entry < 24 { continue; }
        let Some(strings) = sections.get(symbols.link).and_then(|s| s.bytes(bytes)) else { continue };
        let Some(raw_reloc) = section.bytes(bytes) else { continue };
        let Some(raw_syms) = symbols.bytes(bytes) else { continue };
        for r in 0..(raw_reloc.len()/section.entry).min(200_000) {
            let at = r * section.entry;
            let Some(off) = u64_at(raw_reloc,at) else { continue };
            let Some(meta) = u64_at(raw_reloc,at + 8) else { continue };
            let kind = meta as u32;
            if kind != 283 && kind != 282 { continue; } // R_AARCH64_CALL26/JUMP26
            let index = (meta >> 32) as usize;
            let Some(sa) = index.checked_mul(symbols.entry) else { continue };
            let Some(stname) = u32_at(raw_syms,sa) else { continue };
            let Some(section_id) = u16_at(raw_syms,sa + 6) else { continue };
            let Some(value) = u64_at(raw_syms,sa + 8) else { continue };
            let Some(addend) = u64_at(raw_reloc,at + 16).map(|v| v as i64) else { continue };
            let name = str_at(strings,stname as usize).filter(|s| !s.is_empty());
            let addr = if section_id as usize == text_id {
                // For an ET_REL, .text symbol values are section-relative.
                let a = value as i128 + addend as i128 + text.addr as i128;
                if a >= 0 && a <= u64::MAX as i128 { Some(a as u64) } else { None }
            } else { None };
            if let Some(site) = text.addr.checked_add(off) {
                result.insert(site, Reloc { addr, name, tail: kind == 282 });
            }
        }
    }
    result
}

/// Resolve *standard* AArch64 ELF PLT entries from their dynamic JUMP_SLOT
/// relocations. Skip nonstandard layouts instead of guessing addresses.
fn plt_imports(info: &BinaryInfo) -> BTreeMap<u64, String> {
    let mut result = BTreeMap::new();
    let bytes = &info.data;
    if info.raw || !bytes.starts_with(b"\x7fELF") || bytes.get(4) != Some(&2) ||
       bytes.get(5) != Some(&1) || u16_at(bytes,18) != Some(183) { return result; }
    let Some(shoff) = u64_at(bytes,40).and_then(|v| usize::try_from(v).ok()) else { return result };
    let Some(ent) = u16_at(bytes,58).map(usize::from) else { return result };
    let Some(count) = u16_at(bytes,60).map(usize::from) else { return result };
    let Some(names_id) = u16_at(bytes,62).map(usize::from) else { return result };
    if ent < 64 || count == 0 || count > 8192 { return result; }
    let mut sections = Vec::new();
    for i in 0..count {
        let Some(at) = i.checked_mul(ent).and_then(|x| shoff.checked_add(x)) else { return result };
        let Some(s) = Section::parse(bytes, at) else { return result };
        sections.push(s);
    }
    let Some(names) = sections.get(names_id).and_then(|s| s.bytes(bytes)) else { return result };
    let section_named = |name: &str| sections.iter().find(|s| str_at(names,s.name).as_deref()==Some(name));
    let Some(plt) = section_named(".plt") else { return result };
    let Some(rela) = section_named(".rela.plt") else { return result };
    let Some(plt_bytes) = plt.bytes(bytes) else { return result };
    // PLT0: 32 bytes, standard GNU/LLD lazy-binding sequence; entries: 16 bytes.
    if plt_bytes.len() < 48 || (plt_bytes.len()-32)%16 != 0 ||
        u32_at(plt_bytes,0) != Some(0xa9bf_7bf0) ||
        rela.kind != 4 || rela.entry != 24 { return result; }
    let Some(syms) = sections.get(rela.link) else { return result };
    if syms.kind != 11 || syms.entry != 24 { return result; }
    let Some(strings) = sections.get(syms.link).and_then(|s| s.bytes(bytes)) else { return result };
    let Some(rel) = rela.bytes(bytes) else { return result };
    let Some(symbol_data) = syms.bytes(bytes) else { return result };
    if rel.len()%24 != 0 || rel.len()/24 > (plt_bytes.len()-32)/16 { return result; }
    for (index, item) in rel.chunks_exact(24).enumerate() {
        let Some(meta) = u64_at(item, 8) else { return BTreeMap::new() };
        if meta as u32 != 1026 { return BTreeMap::new(); } // R_AARCH64_JUMP_SLOT
        let sym = (meta >> 32) as usize;
        let Some(start) = sym.checked_mul(syms.entry) else { return BTreeMap::new() };
        let Some(str_index) = u32_at(symbol_data,start) else { return BTreeMap::new() };
        let Some(name) = str_at(strings,str_index as usize) else { return BTreeMap::new() };
        if name.is_empty() || name.chars().any(|c| c == '\n' || c == '\r') { return BTreeMap::new(); }
        let Some(address) = plt.addr.checked_add(32).and_then(|v| v.checked_add((index as u64)*16)) else { return BTreeMap::new() };
        result.insert(address, format!("{name}@plt"));
    }
    result
}

fn target(pc: u64, instruction: u32) -> Option<u64> {
    let off = (((instruction & 0x03ff_ffff) as i32) << 6) >> 6;
    let absolute = (pc as i128) + (off as i128) * 4;
    if absolute < 0 || absolute > u64::MAX as i128 { None } else { Some(absolute as u64) }
}
fn by_address<'a>(info: &'a BinaryInfo, address: u64) -> Option<&'a Function> {
    info.funcs.iter().find(|f| f.address == address)
}
pub fn calls(info: &BinaryInfo) -> Vec<Call> {
    if info.arch != "aarch64" && info.arch != "arm64" { return Vec::new(); }
    let reloc = call_relocations(info);
    let plt = plt_imports(info);
    let relocatable = u16_at(&info.data,16) == Some(1) && !info.raw;
    let mut out = Vec::new();
    for func in info.funcs.iter().take(2000) {
        if func.name.starts_with('.') { continue; }
        for (i, bytes) in info.bytes_for(func).chunks_exact(4).enumerate() {
            let w = u32::from_le_bytes(bytes.try_into().expect("four-byte chunk"));
            let Some(site) = func.address.checked_add((i * 4) as u64) else { continue };
            let direct = w & 0xfc00_0000 == 0x9400_0000;
            let indirect = (w & 0xffff_fc1f) == 0xd63f_0000;
            let branch = w & 0xfc00_0000 == 0x1400_0000;
            if !direct && !indirect && !branch { continue; }
            let resolution = reloc.get(&site);
            let address = if direct || branch {
                resolution.and_then(|r| r.addr).or_else(|| if relocatable { None } else { target(site,w) })
            } else { None };
            let destination = address.and_then(|a| by_address(info,a));
            // A plain B is often an intra-function control-flow edge, not a call.
            if branch && !resolution.is_some_and(|r| r.tail) && destination.is_none() { continue; }
            if branch && address == Some(func.address) { continue; }
            let label = resolution.and_then(|r| r.name.clone())
                .or_else(|| destination.map(|f| f.name.clone()))
                .or_else(|| address.and_then(|a| plt.get(&a).cloned()));
            out.push(Call { site, caller: func.name.clone(), target: address,
                name: label, tail: branch, indirect });
        }
    }
    out
}
pub fn report(info: &BinaryInfo) -> String {
    if info.arch != "aarch64" && info.arch != "arm64" {
        return "Static call graph currently supports AArch64 ELF/raw only.\n".to_string();
    }
    let all = calls(info);
    if all.is_empty() { return "No statically recognized AArch64 call sites.\n".into(); }
    let mut out = format!("AArch64 call sites ({}; unresolved calls are not guessed)\n",all.len());
    let mut previous = "";
    for call in &all {
        if call.caller != previous {
            out.push_str(&format!("\n{}\n",call.caller));
            previous = &call.caller;
        }
        let name = call.name.clone().or_else(|| call.target.map(|a| format!("0x{a:x}")))
            .unwrap_or_else(|| if call.indirect { "indirect register target".into() } else { "unresolved target".into() });
        out.push_str(&format!("  0x{:x}  {}{}\n",call.site,
            if call.tail { "tail -> " } else { "call -> " },name));
    }
    out
}

/// Recover only an instruction-verified AArch64 wrapper which saves LR, calls
/// exactly one locally recovered integer leaf function, then optionally adjusts
/// its return value by immediate add/sub. Never invent external call signatures.
pub fn recover_wrapper(info: &BinaryInfo, func: &Function, all: &[Call]) -> Option<String> {
    if info.arch != "aarch64" && info.arch != "arm64" { return None; }
    let selected: Vec<&Call> = all.iter().filter(|c| c.caller == func.name &&
        c.site >= func.address && c.site < func.address.saturating_add(func.size as u64))
        .collect();
    if selected.len() != 1 || selected[0].indirect { return None; }
    let c = selected[0];
    let callee = c.target.and_then(|a| by_address(info,a)).or_else(||
        c.name.as_deref().and_then(|n| info.funcs.iter().find(|f| f.name == n)))?;
    if callee.address == func.address { return None; }
    let (_, args, ty) = crate::decompile_aarch64::recover_aarch64(info.bytes_for(callee))?;
    if args > 8 || !matches!(ty, "i32" | "i64" | "u32" | "u64") { return None; }
    let bytes = info.bytes_for(func);
    if c.tail {
        // A single B to a locally recovered leaf is an ABI-preserving tail call.
        // Require an exact one-instruction body so no side effects are lost.
        if bytes.len() != 4 || u32::from_le_bytes(bytes.try_into().ok()?) & 0xfc00_0000 != 0x1400_0000 {
            return None;
        }
        let name = crate::decompile_aarch64_cfg::source_name(&func.name,func.address);
        let callee_name = crate::decompile_aarch64_cfg::source_name(&callee.name,callee.address);
        let names: Vec<_> = ["a", "b", "c", "d", "e", "f", "g", "h"].into_iter().take(args).collect();
        let params = names.iter().map(|n| format!("{n}: {ty}")).collect::<Vec<_>>().join(", ");
        return Some(format!("pub fn {name}({params}) -> {ty} {{\n    {callee_name}({})\n}}\n", names.join(", ")));
    }
    if bytes.len() < 24 || bytes.len() > 96 || bytes.len() % 4 != 0 { return None; }
    let mut seen_save = false;
    let mut seen_fp = false;
    let mut seen_call = false;
    let mut seen_restore = false;
    let mut expr = String::new();
    for (i, op) in bytes.chunks_exact(4).enumerate() {
        let w = u32::from_le_bytes(op.try_into().ok()?);
        let at = func.address.checked_add(i as u64 * 4)?;
        if i == 0 && w == 0xa9bf_7bfd { seen_save = true; continue; }
        if seen_save && !seen_fp && !seen_call && w == 0x9100_03fd { seen_fp = true; continue; }
        if w & 0xfc00_0000 == 0x9400_0000 {
            if !seen_save || !seen_fp || seen_call || at != c.site { return None; }
            seen_call = true;
            let callee_name = crate::decompile_aarch64_cfg::source_name(&callee.name,callee.address);
            let params: Vec<&str> = ["a", "b", "c", "d", "e", "f", "g", "h"].into_iter().take(args).collect();
            expr = format!("{callee_name}({})",params.join(", "));
            continue;
        }
        if seen_call && !seen_restore && (w & 0x1f00_0000 == 0x1100_0000) {
            let bits = if w & 0x8000_0000 != 0 { 64 } else { 32 };
            let target_bits = if ty == "i32" || ty == "u32" { 32 } else { 64 };
            let rd = w & 31;
            let rn = (w >> 5) & 31;
            if bits != target_bits || rd != 0 || rn != 0 || w & 0x2000_0000 != 0 { return None; }
            let immediate = ((w >> 10) & 4095) << (if w & 0x0040_0000 != 0 { 12 } else { 0 });
            let method = if w & 0x4000_0000 != 0 { "wrapping_sub" } else { "wrapping_add" };
            expr = format!("({expr}).{method}({immediate})");
            continue;
        }
        if seen_call && !seen_restore && w == 0xa8c1_7bfd { seen_restore = true; continue; }
        if seen_call && seen_restore && i == bytes.len()/4 - 1 && w == 0xd65f_03c0 {
            let name = crate::decompile_aarch64_cfg::source_name(&func.name,func.address);
            let params = ["a", "b", "c", "d", "e", "f", "g", "h"]
                .into_iter().take(args).map(|n| format!("{n}: {ty}")).collect::<Vec<_>>().join(", ");
            return Some(format!("pub fn {name}({params}) -> {ty} {{\n    {expr}\n}}\n"));
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn branch_sign_extension() {
        assert_eq!(target(0x108,0x97ff_fffe),Some(0x100));
        assert_eq!(target(0x108,0x9400_0002),Some(0x110));
    }
    #[test]
    fn rejects_non_aarch64() {
        let info = BinaryInfo { path: std::path::PathBuf::new(), format: "raw".into(),
            arch: "x86_64".into(), entry: 0, base: 0, raw: true,
            truncated: false, funcs: vec![], data: vec![] };
        assert!(calls(&info).is_empty());
        assert!(report(&info).contains("AArch64"));
    }
}
