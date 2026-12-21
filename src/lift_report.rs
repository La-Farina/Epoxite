//! Recover a narrow Linux rustc file-or-stdin pipeline. Match the IO scaffolding,
//! decode call edges, argument storage, constants and fmt bytecode separately.
//! The runtime functions are inferred by ABI and call position, not proven.
use super::strings::{at, page, rel, word};
use super::*;
#[path = "lift_io_patterns.rs"]
mod glue;
struct Flow {
    calls: [u64; 5],
    limit: u32,
    tag: u8,
    order: [u32; 3],
    format: u64,
}
fn rip(pc: u64, d: &[u8], i: usize) -> Option<u64> {
    pc.checked_add(i as u64 + 4)?
        .checked_add_signed(word(d, i)? as i32 as i64)
}
fn verify(im: &Image, targets: &[u64]) -> Option<()> {
    let mut unique = BTreeSet::new();
    for (i, &t) in targets.iter().enumerate() {
        at(im, t, 1)?;
        if [3, 6, 7, 8, 15, 16].contains(&i) {
            if t != targets[1] {
                return None;
            }
        } else if !unique.insert(t) {
            return None;
        }
    }
    Some(())
}
fn x64(im: &Image, main: u64) -> Option<Flow> {
    let shim = at(im, main, 25)?;
    if !shim.starts_with(&[0x50, 0x48, 0x89, 0xf1]) {
        return None;
    }
    let pos = shim
        .windows(6)
        .position(|s| s == [0x48, 0x63, 0xd7, 0x48, 0x8d, 5])?
        + 6;
    let pc = rip(main, shim, pos)?;
    let d = at(im, pc, glue::X64.len())?;
    let mut norm = d.to_vec();
    let mut targets = Vec::new();
    for i in [
        0x32, 0x64, 0xb9, 0xcf, 0xfe, 0x113, 0x148, 0x199, 0x1dd, 0x1ec, 0x216, 0x229, 0x23a,
        0x246, 0x2ce, 0x2ea, 0x320, 0x25b, 0x298, 0x2b4,
    ] {
        let t = rip(pc, d, i)?;
        targets.push(if (9..14).contains(&targets.len()) {
            t
        } else {
            im.literal(t, 8)?
        });
        norm[i..i + 4].fill(0);
    }
    verify(im, &targets)?;
    let format = rip(pc, d, 0x2c3)?;
    norm[0x2c3..0x2c7].fill(0);
    let limit = word(d, 0x1fc)?;
    norm[0x1fc..0x200].fill(0);
    norm[0x204] = 0;
    let order = [0x252, 0x268, 0x277].map(|i| {
        norm[i] = 0;
        d[i] as u32
    });
    if norm != glue::X64 {
        return None;
    }
    Some(Flow {
        calls: targets[9..14].try_into().ok()?,
        limit,
        tag: d[0x204],
        order,
        format,
    })
}
fn arm(im: &Image, main: u64) -> Option<Flow> {
    let shim = at(im, main, 36)?;
    let offset = if word(shim, 4)? == 0x93407c02 && word(shim, 8)? == 0xaa0103e3 {
        12
    } else if word(shim, 16)? == 0x93407c02
        && word(shim, 20)? == 0xaa0103e3
        && word(shim, 24)? & 0xffc003ff == 0x3940011f
    {
        28
    } else {
        return None;
    };
    let a = word(shim, offset)?;
    let c = word(shim, offset + 4)?;
    let base = main + offset as u64;
    let pc = if a == 0xd503201f && c & 0x9f00001f == 0x10000008 {
        let k = ((c >> 5 & 0x7ffff) << 2) | (c >> 29 & 3);
        (base + 4).checked_add_signed(((k << 11) as i32 >> 11) as i64)?
    } else {
        if a & 31 != 8 || c & 0xffc003ff != 0x91000108 {
            return None;
        }
        page(base, a)?.checked_add(u64::from(c >> 10 & 4095))?
    };
    let d = at(im, pc, glue::ARM.len())?;
    let mut targets = Vec::new();
    const BASE: usize = 0x19c;
    let w = |j: usize| word(d, BASE + 4 * j);
    for i in (0..d.len()).step_by(4) {
        let mut x = word(d, i)?;
        if let Some(t) = rel(pc + i as u64, x) {
            targets.push(t);
            x &= 0xfc000000;
        }
        if i >= BASE {
            match (i - BASE) / 4 {
                3 | 4 => x &= !0x1fffe0,
                24 | 27 | 35 | 39 => x &= 0x9f00001f,
                25 | 26 | 28 | 31 | 33 | 37 | 41 => x &= !0x3ffc00,
                _ => {}
            }
        }
        if x != word(glue::ARM, i)? {
            return None;
        }
    }
    if targets.len() != 17 {
        return None;
    }
    for j in [24, 35, 39] {
        let slot = page(pc + (BASE + 4 * j) as u64, w(j)?)?
            .checked_add(u64::from(w(j + 2)? >> 10 & 4095) * 8)?;
        targets.push(im.literal(slot, 8)?);
    }
    verify(im, &targets)?;
    let format =
        page(pc + (BASE + 108) as u64, w(27)?)?.checked_add(u64::from(w(28)? >> 10 & 4095))?;
    Some(Flow {
        calls: targets[9..14].try_into().ok()?,
        limit: w(3)? >> 5 & 65535,
        tag: u8::try_from(w(4)? >> 5 & 65535).ok()?,
        order: [w(25)?, w(31)?, w(33)?].map(|x| x >> 10 & 4095),
        format,
    })
}
fn template(mut next: impl FnMut() -> Option<u8>) -> Option<String> {
    let mut out = String::new();
    let mut n = 0;
    for _ in 0..64 {
        match next()? {
            0 => return (n == 5).then_some(out),
            0xc0 if n < 5 => {
                out.push_str("{}");
                n += 1;
            }
            k @ 1..=127 => {
                let b = (0..k).map(|_| next()).collect::<Option<Vec<_>>>()?;
                out.push_str(
                    &std::str::from_utf8(&b)
                        .ok()?
                        .replace('{', "{{")
                        .replace('}', "}}"),
                );
            }
            _ => return None,
        }
    }
    None
}
pub(crate) struct App {
    pub items: Vec<(u64, &'static str, &'static str, String)>,
}
impl App {
    pub fn source(&self) -> String {
        self.items
            .iter()
            .map(|t| t.3.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
pub(super) fn app(b: &BinaryInfo, plan: Option<&Plan>, pretty: bool) -> Option<App> {
    if b.raw || b.truncated {
        return None;
    }
    let main = b.funcs.iter().find(|f| f.name == "main")?.address;
    let im = Image::new(b, abi(b)?);
    let (flow, slots) = match im.abi {
        0 => (arm(&im, main)?, [56, 32, 72]),
        1 => (x64(&im, main)?, [80, 56, 88]),
        _ => return None,
    };
    let mut pos = flow.format;
    let fmt = template(|| {
        let byte = im.constant(pos, 1)?;
        pos = pos.checked_add(1)?;
        Some(byte as u8)
    })?;
    let mut args = vec![];
    for off in flow.order {
        let v = ["width", "words", "matches"][slots.iter().position(|&s| s == off)?];
        if args.contains(&v) {
            return None;
        }
        args.push(v);
    }
    let own;
    let p = match plan {
        Some(p) => p,
        None => {
            own = Plan::build(b, None);
            &own
        }
    };
    let mut items = Vec::new();
    let mut names = vec![];
    let ty = format!("TaggedLimit{:X}", flow.calls[3]);
    let record = if pretty { "TaggedLimit" } else { &ty };
    for (i, a) in flow.calls.into_iter().enumerate() {
        let f = b.funcs.iter().find(|f| f.address == a)?;
        let src = clean(p, f)?;
        let id = ident(f);
        let sig = src.strip_prefix(&format!("pub fn {id}"))?;
        let (group, name) = match i {
            0 | 2 if sig.starts_with("(text: &str) -> usize {") => (
                "text",
                if sig.contains(".chars()") {
                    "character_count"
                } else if sig.contains("split_whitespace") {
                    "word_count"
                } else if sig.contains(".max()") {
                    "longest_line"
                } else {
                    "line_count"
                },
            ),
            1 if sig.starts_with("(data: &[u8]) -> usize {") && sig.contains(".filter(") => (
                "text",
                if sig.contains("b'\\t'") {
                    "count_tabs"
                } else {
                    "count_byte"
                },
            ),
            3 if sig.starts_with(&format!("(record: &{ty}, value: u32) -> bool {{")) => {
                ("rules", "exceeds")
            }
            4 if sig.starts_with("(n: u32) -> u32 {") => ("rules", "transform_count"),
            _ => return None,
        };
        let label = if pretty { name.to_string() } else { id };
        let code = format!("pub fn {label}{}", sig.replace(&ty, record));
        names.push(label);
        items.push((a, group, name, code));
    }
    let [first, bytes, second, check, guard]: [String; 5] = names.try_into().ok()?;
    let entry = format!(
        r#"pub fn main() -> std::io::Result<()> {{
    use std::io::Read;
    let text = if let Some(path) = std::env::args_os().nth(1) {{
        std::fs::read_to_string(path)?
    }} else {{
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        input
    }};
    let width = {first}(&text);
    let bounds = {record} {{ limit: {}, tag: {} }};
    let matches = {bytes}(text.as_bytes());
    let words = {second}(&text);
    let flag = {check}(&bounds, width as u32);
    let value = {guard}(matches as u32);
    print!({fmt:?}, {}, flag, value);
    Ok(())
}}
"#,
        flow.limit,
        flow.tag,
        args.join(", ")
    );
    items.push((main, "entry", "main", entry));
    if pretty && b.data.windows(12).any(|s| s == b".debug_info\0") {
        if let Some((rules, entry)) =
            debug_layout(b, flow.calls[3], flow.tag, &items[3].3, &items[5].3)
        {
            items[3].3 = rules;
            items[5].3 = entry;
        }
    }
    Some(App { items })
}
pub(crate) fn standalone(b: &BinaryInfo) -> Option<String> {
    let s = app(b, None, true)?
        .source()
        .replace("pub fn main(", "fn main(");
    typecheck(&s).ok()?;
    Some(s)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn read(b: &[u8]) -> Option<String> {
        let mut it = b.iter().copied();
        template(|| it.next())
    }
    #[test]
    fn literal_braces() {
        assert_eq!(
            read(b"\x02{}\xc0\xc0\xc0\xc0\xc0\0").unwrap(),
            "{{}}{}{}{}{}{}"
        );
    }
    #[test]
    fn rejects_unknown_fmt() {
        for b in [
            &b"\xc0\0"[..],
            b"\xc0\xc0\xc0\xc0\xc0\xc0\0",
            b"\x80",
            b"\x01\xff",
            b"\x03ab",
            b"\xc0\xc0\xc0\xc0\xc0",
        ] {
            assert!(read(b).is_none());
        }
    }
}

// Only apply a DWARF layout when both member sizes and offsets, the observed
// tag test and the constructor agree. Do not copy expressions from debug info.
fn debug_layout(
    b: &BinaryInfo,
    pc: u64,
    tag: u8,
    rules: &str,
    entry: &str,
) -> Option<(String, String)> {
    let output = Command::new("python3")
        .args(["-I", "-c", include_str!("lift_types.py")])
        .arg(&b.path)
        .arg(format!("{pc:x}"))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let rows: Vec<Vec<_>> = text
        .lines()
        .map(|s| s.split_whitespace().collect())
        .collect();
    if rows.len() < 7 || !text.lines().next()?.ends_with("u32) -> bool") {
        return None;
    }
    let [record, "8", "bytes"] = rows[1][..] else {
        return None;
    };
    let ["+0", field, "u32"] = rows[2][..] else {
        return None;
    };
    let ["+4", mode, kind] = rows[3][..] else {
        return None;
    };
    if rows[4] != [kind, "1", "bytes"] || record == kind || field == mode {
        return None;
    }
    let valid = |s: &str| {
        s.len() <= 64
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    if ![record, field, mode, kind].into_iter().all(valid) {
        return None;
    }
    let mut variants = BTreeMap::new();
    for row in &rows[5..] {
        let [v, "=", n] = row[..] else { return None };
        if !valid(v) || variants.insert(n.parse::<u8>().ok()?, v).is_some() {
            return None;
        }
    }
    let chosen = variants.get(&tag)?;
    let (test, _) = rules.split_once("#[repr(C)]")?;
    let val = test
        .split_once("record.tag == ")?
        .1
        .split_whitespace()
        .next()?
        .parse::<u8>()
        .ok()?;
    let expected = variants.get(&val)?;
    let mut code = test
        .replace("&TaggedLimit", &format!("&{record}"))
        .replace(
            &format!("record.tag == {val}"),
            &format!("record.{mode} == {kind}::{expected}"),
        )
        .replace("record.limit", &format!("record.{field}"));
    writeln!(code,"#[repr(C)]\npub struct {record} {{\n    pub {field}: u32,\n    pub {mode}: {kind},\n}}\n\n#[repr(u8)]\n#[derive(Clone, Copy, PartialEq, Eq)]\npub enum {kind} {{").ok()?;
    for (n, v) in variants.iter() {
        writeln!(code, "    {v} = {n},").ok()?;
    }
    code.push_str("}\n");
    let (head, rest) = entry.split_once("let bounds = TaggedLimit { limit: ")?;
    let (n, rest) = rest.split_once(", tag: ")?;
    let (_, tail) = rest.split_once(" };")?;
    let new =
        format!("{head}let bounds = {record} {{ {field}: {n}, {mode}: {kind}::{chosen} }};{tail}");
    typecheck(&code).ok()?;
    Some((code, new))
}
