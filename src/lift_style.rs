//! Views over validated Rust. Only names of anonymous top-level functions
//! are inferred. Keep provenance separate from the ELF and the machine ABI.
use super::*;
#[path = "lift_idioms.rs"]
mod idioms;
#[path = "lift_polish.rs"]
mod polish;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    Clean,
    Readable,
    Faithful,
}
#[derive(Default)]
pub(crate) struct Rendered {
    pub code: String,
    pub names: String,
    pub omitted: String,
    pub fields: String,
    pub tags: String,
    format: bool,
    parts: BTreeMap<&'static str, String>,
}
fn function(line: &str) -> Option<&str> {
    line.strip_prefix("pub fn ")
        .or_else(|| line.strip_prefix("pub unsafe fn "))?
        .split_once('(')
        .map(|p| p.0)
}
pub(crate) fn shapes(code: &str) -> (&'static str, &'static str) {
    if let Some(role) = polish::special(code) {
        return role;
    }
    let sig = code.lines().next().unwrap_or("");
    if sig.contains("fn main(") {
        return ("main", "entry");
    }
    if sig.contains(" -> String {") {
        return ("make_text", "strings");
    }
    if sig.contains(" -> Vec<u8> {") {
        return ("make_bytes", "buffers");
    }
    if sig.contains(" -> Vec<u") {
        return ("make_words", "buffers");
    }
    if sig.contains("data: &[u8]") && code.contains("data.iter().fold(") {
        return ("fold_bytes", "slices");
    }
    if sig.contains("&[u32]") && code.contains(".iter().fold(") {
        for (op, name) in [("^", "xor_words"), ("&", "and_words"), ("|", "or_words")] {
            if code.contains(&format!("acc {op} item")) {
                return (name, "buffers");
            }
        }
    }
    if sig.contains("Option<") && code.contains(".checked_add(") {
        return ("checked_add", "results");
    }
    if code.contains("data.first().copied()") {
        return ("first_byte", "buffers");
    }
    if sig.contains("buffer: Vec<u8>") {
        return ("release_buffer", "buffers");
    }
    if sig.contains(" -> [u8; 16]") {
        return ("constant_bytes", "buffers");
    }
    if sig.contains(" -> &'static [u8]") {
        return ("static_bytes", "buffers");
    }
    if sig.contains(" -> Result<") {
        return (
            if sig.contains("&[u8]") {
                "parse_bytes"
            } else {
                "checked_value"
            },
            "results",
        );
    }
    if sig.contains(" -> Option<") && !sig.contains("&[") {
        return ("optional_value", "results");
    }
    if sig.contains("words: &[") && code.contains("words[2]") {
        return (
            if sig.contains("bool") {
                "third_word_is_zero"
            } else {
                "third_word"
            },
            "records",
        );
    }
    if sig.contains("(pair: &[") {
        return ("read_pair", "records");
    }
    if sig.contains(" -> u8 {") && !sig.contains("x: ") {
        return ("byte_value", "constants");
    }
    if code.contains("data.starts_with(") {
        return ("has_prefix", "predicates");
    }
    if code.contains("data == b\"") {
        return ("matches_bytes", "predicates");
    }
    if code.contains("data.len()") && sig.contains("bool") {
        return ("check_bytes", "predicates");
    }
    if code.contains("data.len()") && sig.contains("&[u8]") {
        return ("combine_bytes", "buffers");
    }
    if sig.contains(" -> &'static str") {
        return ("static_text", "strings");
    }
    if sig.contains("&Record") {
        return ("combine_fields", "records");
    }
    if sig.contains(" -> bool") {
        if code.contains(".contains(") {
            return ("in_range", "predicates");
        }
        if code.contains("x < y") {
            return ("less_than", "predicates");
        }
        if code.contains("x < ") {
            return ("below_limit", "predicates");
        }
        if code.contains("x == 0") {
            return ("is_zero", "predicates");
        }
        return ("test_value", "predicates");
    }
    if code.contains("let previous = ") {
        return ("recursive_mix", "transforms");
    }
    if code.contains("match x {") {
        return ("map_value", "dispatch");
    }
    if code.contains("for j in ") {
        return ("fold_grid", "loops");
    }
    if code.contains("data.get_mut(") {
        return ("update_item", "slices");
    }
    if code.contains("data.get(") {
        return (
            if sig.contains("Option<u8>") {
                "read_byte"
            } else {
                "read_item"
            },
            "slices",
        );
    }
    if sig.contains("&[u32]") && code.contains(".map(|&item| item.wrapping_add(1))") {
        return ("sum_incremented_words", "slices");
    }
    if code.contains(".fold(0, u32::wrapping_add)") {
        return (
            if sig.contains("; ") {
                "sum_array"
            } else {
                "sum_words"
            },
            "slices",
        );
    }
    if code.contains(".fold(0, |acc, &item| acc ^ item)") {
        return ("xor_words", "slices");
    }
    if sig.contains("data: &[u8]") && code.contains("wrapping_mul(") && code.contains(" ^ ") {
        return ("hash_bytes", "slices");
    }
    if sig.contains("&[u") {
        return ("fold_words", "slices");
    }
    if code.contains("while n >= ") && code.contains("n -= ") && code.contains("(n - ") {
        return ("recursive_fold", "loops");
    }
    if code.contains("while ") {
        return ("fold_bits", "loops");
    }
    if code.contains("for ") {
        return ("iterate", "loops");
    }
    if code.contains("let value = recovered_") {
        return ("transform", "transforms");
    }
    if code.contains("recovered_") && code.lines().skip(1).any(|l| l.contains("recovered_")) {
        return ("call_helper", "dispatch");
    }
    if code.contains(".count_ones(") {
        return ("count_bits", "arithmetic");
    }
    if code.contains(".clamp(") {
        return ("clamp_value", "arithmetic");
    }
    if code.contains(".abs_diff(") {
        return ("absolute_difference", "arithmetic");
    }
    if code.contains(".rotate_") {
        return ("mix_bits", "transforms");
    }
    if code.contains("if ") {
        return ("select_value", "dispatch");
    }
    if code.contains("wrapping_mul(") {
        return ("scale_value", "arithmetic");
    }
    if code.contains("wrapping_add(") {
        return ("add_values", "arithmetic");
    }
    if code.contains("wrapping_sub(") {
        return ("subtract_values", "arithmetic");
    }
    ("", "other")
}

// Keep Rust literals, format strings, comments and identifier boundaries intact.
// The pass only sees our generated function bodies. Unfamiliar syntax is kept.
fn rewrite(code: &str, changes: &BTreeMap<String, String>, numbers: bool) -> String {
    let bytes = code.as_bytes();
    let mut at = 0;
    let mut out = String::with_capacity(code.len());
    while at < bytes.len() {
        let start = at;
        if bytes[at..].starts_with(b"//") {
            at += bytes[at..]
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(bytes.len() - at);
        } else if bytes[at] == b'"' {
            at += 1;
            while at < bytes.len() {
                let c = bytes[at];
                at += 1;
                if c == b'\\' {
                    at = (at + 1).min(bytes.len());
                    continue;
                }
                if c == b'"' {
                    break;
                }
            }
        } else if bytes[at] == b'_' || bytes[at].is_ascii_alphanumeric() {
            at += 1;
            while at < bytes.len() && (bytes[at] == b'_' || bytes[at].is_ascii_alphanumeric()) {
                at += 1
            }
            let token = &code[start..at];
            if let Some(new) = changes.get(token) {
                out.push_str(new);
                continue;
            }
            if numbers
                && token.ends_with("u32")
                && ["^ ", "& ", "| "]
                    .iter()
                    .any(|op| code[..start].ends_with(op))
            {
                if let Ok(v) = token[..token.len() - 3].parse::<u32>() {
                    if v >= 65536 {
                        write!(out, "0x{:04X}_{:04X}u32", v >> 16, v & 65535).unwrap();
                        continue;
                    }
                }
            }
        } else {
            at += code[at..].chars().next().unwrap().len_utf8()
        }
        out.push_str(&code[start..at]);
    }
    out
}
// In the annotated view expose a discriminant model with a catch-all.
// A machine switch alone does not establish a source language enum.
fn tags(body: &str, ty: &str) -> Option<(String, BTreeSet<u32>)> {
    if !body.lines().next()?.ends_with("(x: u32) -> u32 {") {
        return None;
    }
    let (begin, arms) = body.split_once("    match x {\n")?;
    if begin.lines().count() != 1 {
        return None;
    }
    let arms = arms.trim_end().strip_suffix("\n    }\n}")?;
    let mut keys = BTreeSet::new();
    let mut branches = String::new();
    let mut fallback = false;
    for line in arms.lines() {
        let (key, value) = line.trim().split_once(" => ")?;
        if !value.ends_with(',') || fallback {
            return None;
        }
        let mut patterns = vec![];
        if key == "_" {
            fallback = true;
            patterns.push(format!("{ty}::Other(_)"))
        } else {
            for word in key.split(" | ") {
                let (from, to) = word.split_once("..=").unwrap_or((word, word));
                let (from, to) = (from.parse::<u32>().ok()?, to.parse::<u32>().ok()?);
                if from > to || to - from >= 16 {
                    return None;
                }
                for n in from..=to {
                    if !keys.insert(n) || keys.len() > 16 {
                        return None;
                    }
                    patterns.push(format!("{ty}::Case{n}"))
                }
            }
        }
        writeln!(branches, "        {} => {value}", patterns.join(" | ")).ok()?;
    }
    if !fallback || keys.len() < 2 {
        return None;
    }
    let mut code=format!("{begin}    match {ty}::from(x) {{\n{branches}    }}\n}}\n\n// Possible tag values inferred from a switch. Other inputs use the default arm.\n#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub enum {ty} {{\n");
    for k in &keys {
        writeln!(code, "    Case{k},").ok()?
    }
    write!(code,"    Other(u32),\n}}\n\nimpl From<u32> for {ty} {{\n    fn from(value: u32) -> Self {{\n        match value {{\n").ok()?;
    for k in &keys {
        writeln!(code, "            {k} => Self::Case{k},").ok()?
    }
    code.push_str("            _ => Self::Other(value),\n        }\n    }\n}\n");
    writeln!(
        code,
        "\nimpl From<{ty}> for u32 {{\n    fn from(tag: {ty}) -> Self {{\n        match tag {{"
    )
    .ok()?;
    for k in &keys {
        writeln!(code, "            {ty}::Case{k} => {k},").ok()?;
    }
    writeln!(
        code,
        "            {ty}::Other(value) => value,\n        }}\n    }}\n}}"
    )
    .ok()?;
    Some((code, keys))
}
fn locals(code: &str, role: &str) -> String {
    if code.contains('"') || code.contains("//") {
        return code.into();
    }
    let mut map = BTreeMap::new();
    let mut label = |from: &str, to: &str| {
        if !code
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|s| s == to)
        {
            map.insert(from.to_string(), to.to_string());
        }
    };
    match role {
        "transform" => label("value", "mixed"),
        "hash_bytes" => {
            label("item", "byte");
            label("value", "hash")
        }
        "fold_grid" => {
            label("n", "rows");
            label("m", "cols");
            label("i", "row");
            label("j", "col");
            label("value", "acc")
        }
        "fold_bits" if code.contains("while b != 0") => {
            label("a", "acc");
            label("b", "remaining")
        }
        "recursive_mix" => label("previous", "smaller"),
        "read_byte" => label("data", "bytes"),
        "less_than" | "at_most" | "at_least" | "greater_than" | "minimum" | "maximum"
        | "are_different" | "are_equal" => {
            label("x", "left");
            label("y", "right")
        }
        _ => (),
    }
    rewrite(code, &map, true)
}

pub(crate) fn render(
    b: &BinaryInfo,
    src: String,
    view: View,
    report: &str,
    all: bool,
    format: bool,
) -> io::Result<Rendered> {
    let src = if view != View::Faithful {
        polish::without_reports(&src)
    } else {
        src
    };
    let format = format && view != View::Faithful;
    let mut records = polish::Layouts::default();
    let mut enums = 0;
    let roles = report
        .lines()
        .filter_map(|line| {
            let mut row = line.split('\t');
            let a = u64::from_str_radix(row.next()?.strip_prefix("0x")?, 16).ok()?;
            Some((a, row.last()?))
        })
        .collect::<BTreeMap<_, _>>();
    let mut out = Rendered {
        omitted: "address\toriginal\treason\n".into(),
        tags: "address\ttype\tvalue\tvariant\n".into(),
        fields: "address\ttype\toffset\tstorage\toriginal\tname\n".into(),
        format,
        names: "address\toriginal\trust_name\tgroup\tnaming\n".into(),
        ..Default::default()
    };
    if view == View::Clean && !all && src.contains("pub fn main() -> std::io::Result<()> {") {
        if let Some(app) = super::report::app(b, None, true) {
            let code = app.source();
            if typecheck(&code).is_ok() {
                for (pc, group, name, item) in app.items {
                    let original = b
                        .funcs
                        .iter()
                        .find(|f| f.address == pc)
                        .map(ident)
                        .unwrap_or_default();
                    writeln!(out.names, "{pc:#x}\t{original}\t{name}\t{group}\tinferred").unwrap();
                    writeln!(out.parts.entry(group).or_default(), "{item}").unwrap();
                }
                out.code = if format {
                    polish::formatted(&code).unwrap_or(code)
                } else {
                    code
                };
                return Ok(out);
            }
        }
    }
    let addrs = b
        .funcs
        .iter()
        .map(|f| (ident(f), f))
        .collect::<BTreeMap<_, _>>();
    let mut assigned = names(&src)
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    let mut cuts = vec![];
    let mut at = 0;
    for line in src.split_inclusive('\n') {
        if let Some(n) = function(line) {
            if let Some(&f) = addrs.get(n) {
                cuts.push((at, n, f))
            }
        }
        at += line.len();
    }
    let labels = crate::labels::load(b);
    let mut pieces = vec![];
    let mut changes = BTreeMap::new();
    let preserve = view == View::Faithful
        || src.contains("mod __epx {")
        || src.contains("include!(")
        || src.contains("r#\"")
        || src.contains("/*")
        || src.contains("pub mod ")
        || src.starts_with(crate::linear::MARKER);
    let mut candidates = BTreeMap::new();
    if view == View::Clean && !all && !preserve && !b.raw && cuts.len() > 1 {
        // Any mention outside the definition keeps a dependency, even
        // if its caller is itself a possible library routine.
        let mut refs = BTreeMap::new();
        for t in src.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            if addrs.contains_key(t) {
                *refs.entry(t).or_insert(0usize) += 1;
            }
        }
        for (j, &(pos, n, f)) in cuts.iter().enumerate() {
            if labels.contains_key(&f.address) || refs.get(n) != Some(&1) {
                continue;
            }
            let role = roles.get(&f.address).copied().unwrap_or("unknown");
            let body = &src[pos..cuts.get(j + 1).map_or(src.len(), |x| x.0)];
            let reason = match role {
                "runtime" | "rust-library" => Some(role),
                "unknown" if f.name.starts_with("sub_") && n.starts_with("recovered_") => {
                    polish::trivial(body)
                }
                _ => None,
            };
            if let Some(reason) = reason {
                candidates.insert(f.address, reason);
            }
        }
        if candidates.len() == cuts.len() {
            candidates.clear();
        }
    }
    for (j, &(pos, n, f)) in cuts.iter().enumerate() {
        if let Some(reason) = candidates.get(&f.address) {
            writeln!(out.omitted, "{:#x}\t{n}\t{reason}", f.address).unwrap();
            continue;
        }
        let text = &src[pos..cuts.get(j + 1).map_or(src.len(), |x| x.0)];
        let idiom = if preserve {
            None
        } else {
            idioms::analyze(text)
        };
        let (hint, group) = if preserve {
            ("", "source")
        } else {
            idiom
                .as_ref()
                .map_or_else(|| shapes(text), |i| (i.role, i.group))
        };
        let generated = f.name.starts_with("sub_") && n.starts_with("recovered_");
        let wanted = labels
            .get(&f.address)
            .filter(|v| !preserve && generated && !assigned.contains(*v));
        let (new, origin) = if let Some(v) = wanted {
            assigned.insert(v.clone());
            changes.insert(n.to_string(), v.clone());
            (v.clone(), "user")
        } else if generated && !hint.is_empty() {
            let base = idiom.as_ref().map(|i| i.name.as_str()).unwrap_or(hint);
            let mut selected = base.to_owned();
            let mut num = 1;
            while assigned.contains(&selected) {
                num += 1;
                selected = format!("{base}_{num}")
            }
            assigned.insert(selected.clone());
            changes.insert(n.to_string(), selected.clone());
            (selected, "inferred")
        } else {
            (n.to_string(), if generated { "address" } else { "symbol" })
        };
        writeln!(
            out.names,
            "{:#x}\t{}\t{new}\t{group}\t{origin}",
            f.address, n
        )
        .unwrap();
        pieces.push((text, group, hint, f.address, origin, idiom));
    }
    if preserve || pieces.is_empty() {
        out.code = src;
        return Ok(out);
    }
    let prefix = &src[..cuts[0].0];
    let split = prefix.trim().is_empty()
        && pieces.iter().all(|(text, ..)| {
            !text.contains("#[cfg") && !text.contains("mod ") && !text.contains("pub unsafe fn ")
        });
    let mut layouts = BTreeMap::new();
    for (text, ..) in &pieces {
        if let Some(key) = polish::layout(text) {
            *layouts.entry(key).or_insert(0usize) += 1;
        }
    }
    out.code.push_str(prefix);
    for (text, group, hint, addr, origin, idiom) in pieces {
        let text = idiom
            .as_ref()
            .and_then(|i| i.code.as_deref())
            .unwrap_or(text);
        let text = if view == View::Readable {
            let mut next = enums + 1;
            let name = loop {
                let name = if next == 1 {
                    "Tag".to_string()
                } else {
                    format!("Tag{next}")
                };
                if !assigned.contains(&name) {
                    break name;
                }
                next += 1;
            };
            if let Some((code, keys)) = tags(text, &name) {
                for k in keys {
                    writeln!(out.tags, "{addr:#x}\t{name}\t{k}\tCase{k}").unwrap();
                }
                assigned.insert(name);
                enums = next;
                code
            } else {
                text.into()
            }
        } else {
            text.into()
        };
        let shared =
            polish::layout(&text).is_some_and(|k| layouts.get(k).copied().unwrap_or(0) > 1);
        let text = polish::record(
            &text,
            addr,
            &mut records,
            shared,
            &mut assigned,
            &mut out.fields,
        )
        .unwrap_or(text);
        let mut code = rewrite(&text, &changes, false);
        code = locals(&code, hint);
        code = polish::simplify(&code);
        if shared || view == View::Readable {
            if let Some(api) = polish::method(&code) {
                code = api;
            }
        }
        if view == View::Readable {
            code = format!(
                "// {addr:#x}  |  {group}  |  name from {origin}  |  inferred signature\n{code}"
            );
        }
        code = code.trim_end().to_owned();
        code.push_str("\n\n");
        out.code.push_str(&code);
        if split {
            out.parts.entry(group).or_default().push_str(&code)
        }
    }
    if format {
        if let Some(pretty) = polish::formatted(&out.code) {
            out.code = pretty;
        }
    }
    if typecheck(&out.code).is_err() {
        typecheck(&src)?;
        eprintln!("Epoxite kept the original Rust names because the inferred version failed type checking.");
        return render(b, src, View::Faithful, report, true, false);
    }
    Ok(out)
}

pub(crate) fn save(b: &BinaryInfo, dest: &Path, view: &Rendered, report: &str) -> io::Result<()> {
    if dest.extension().is_some_and(|x| x == "rs") {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dest)?;
        if let Err(e) = f.write_all(view.code.as_bytes()) {
            drop(f);
            let _ = fs::remove_file(dest);
            return Err(e);
        }
        return Ok(());
    }
    if dest.symlink_metadata().is_ok() {
        return Err(io::Error::other("Choose a new project directory"));
    }
    let parent = dest
        .parent()
        .filter(|x| !x.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage = parent.join(format!(".epoxite-view-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| -> io::Result<()> {
        fs::create_dir(stage.join("src"))?;
        fs::create_dir(stage.join("analysis"))?;
        let root = if view.parts.len() > 1 {
            let mut index = String::new();
            for (group, text) in &view.parts {
                let pretty = if view.format {
                    polish::formatted(text)
                } else {
                    None
                };
                fs::write(
                    stage.join(format!("src/{group}.rs")),
                    pretty.as_deref().unwrap_or(text),
                )?;
                writeln!(index, "include!(\"{group}.rs\");").unwrap();
            }
            index
        } else {
            view.code.clone()
        };
        fs::write(stage.join("src/lib.rs"), root)?;
        if view.code.lines().any(|l| l == "pub fn main() -> i32 {") {
            fs::write(
                stage.join("src/main.rs"),
                "fn main() { std::process::exit(epoxite_recovered::main()); }\n",
            )?;
        }
        if view
            .code
            .lines()
            .any(|l| l == "pub fn main() -> std::io::Result<()> {")
        {
            fs::write(
                stage.join("src/main.rs"),
                "fn main() -> std::io::Result<()> { epoxite_recovered::main() }\n",
            )?;
        }
        fs::write(stage.join("Cargo.toml"),"[package]\nname = \"epoxite_recovered\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n")?;
        fs::write(stage.join("analysis/tags.tsv"), &view.tags)?;
        fs::write(stage.join("analysis/omitted.tsv"), &view.omitted)?;
        fs::write(stage.join("analysis/fields.tsv"), &view.fields)?;
        fs::write(stage.join("analysis/names.tsv"), &view.names)?;
        fs::write(stage.join("analysis/coverage.tsv"), report)?;
        fs::write(stage.join("README.md"),format!("# Recovered Rust\n\nEpoxite {}, {}. The function list for this export is in `analysis/names.tsv`. Field names and byte offsets are in analysis/fields.tsv. See analysis/tags.tsv for inferred switch values in readable mode. For hidden helpers see analysis/omitted.tsv or use clean --all. Coverage describes the analyzed input before any single-function selection. Names, widths, possible tags and record layouts are inferred. Review code and compare behavior before running it. Run `cargo check --offline` to check the code.\n",crate::VERSION,b.arch))?;
        if dest.symlink_metadata().is_ok() {
            return Err(io::Error::other("Output path is already in use"));
        }
        fs::rename(&stage, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_boundaries() {
        let map = BTreeMap::from([("recovered_12".into(), "mixed".into())]);
        assert_eq!(
            rewrite(
                "recovered_12(recovered_123) // recovered_12\n\"recovered_12\"",
                &map,
                true
            ),
            "mixed(recovered_123) // recovered_12\n\"recovered_12\""
        );
    }
    #[test]
    fn enum_switch_retains_fallback_and_rejects_trailing_items() {
        let src="pub fn k(x: u32) -> u32 {\n    match x {\n        1..=3 | 6 => 3,\n        _ => x,\n    }\n}\n";
        let (code, keys) = tags(src, "Tag").unwrap();
        assert_eq!(keys, BTreeSet::from([1, 2, 3, 6]));
        assert!(code.contains("Self::Other(value)") && code.contains("Tag::Other(value) => value"));
        assert!(tags(&format!("{src}pub fn next() {{}}"), "Tag").is_none());
        assert!(tags(&src.replace("1..=3", "1..=4294967295"), "Tag").is_none());
    }
    #[test]
    fn shared_records_keep_the_public_api_and_methods() {
        let mut b =
            crate::machine::input(Path::new("test.raw"), Some("x86_64"), 0, Some(&[0xc3; 3]))
                .unwrap();
        b.funcs = (0..3)
            .map(|i| Function {
                name: format!("sub_{i}_frame"),
                address: i,
                offset: i as usize,
                size: 1,
            })
            .collect();
        let mut src = String::new();
        for (n, op, ty) in [
            (0, "wrapping_add", "u8"),
            (1, "wrapping_sub", "u8"),
            (2, "wrapping_add", "u16"),
        ] {
            writeln!(src,"pub fn recovered_{n}(record: &Record{n}) -> u32 {{\n    record.field_0.{op}(u32::from(record.field_4))\n}}\n\n#[repr(C)]\npub struct Record{n} {{\n    pub field_0: u32,\n    pub field_4: {ty},\n}}\n").unwrap();
        }
        let v = render(&b, src, View::Clean, "", true, false).unwrap();
        assert_eq!(v.code.matches("pub struct Record").count(), 2, "{}", v.code);
        assert_eq!(v.code.matches("impl Record {").count(), 2);
        assert_eq!(v.fields.lines().count(), 7);
        let methods = v
            .names
            .lines()
            .skip(1)
            .map(|s| s.split('\t').nth(2).unwrap())
            .collect::<Vec<_>>();
        let mut check = v.code.clone();
        for method in &methods[..2] {
            writeln!(
                check,
                "fn check_{method}(r:&Record) {{ assert_eq!({method}(r),r.{method}()); }}"
            )
            .unwrap();
        }
        typecheck(&check).unwrap();
    }
    #[test]
    fn operation_names_have_narrow_conditions() {
        assert_eq!(shapes("pub fn recovered_0(data: &[u32; 9]) -> u32 {\n    data[0].wrapping_add(data[8])\n}\n").0,"sum_endpoints");
        assert_ne!(shapes("pub fn recovered_0(data: &[u32; 9]) -> u32 {\n    data[0].wrapping_add(data[7])\n}\n").0,"sum_endpoints");
        assert_eq!(
            shapes("pub fn recovered_0(x: u64) -> u64 {\n    x.wrapping_add(1)\n}\n").0,
            "increment"
        );
        assert_eq!(shapes("pub fn recovered_1(n: u32) -> u32 {\n    let (mut a, mut b) = (3u32, 7u32);\n    for _ in 0..n {\n        (a, b) = (b, a.wrapping_sub(b));\n    }\n    a\n}\n").0,"subtractive_sequence");
    }
    #[test]
    fn uncertain_switch() {
        assert!(tags("pub fn k(x: u32) -> u32 {\n    match x {\n        1 => 3,\n        _ => x,\n    }\n}\n","Tag").is_none());
    }
}
