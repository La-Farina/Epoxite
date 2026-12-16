//! Views over validated Rust. Only names of anonymous top-level functions
//! are inferred. Keep provenance separate from the ELF and the machine ABI.
use super::*;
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
    parts: BTreeMap<&'static str, String>,
}
fn function(line: &str) -> Option<&str> {
    line.strip_prefix("pub fn ")
        .or_else(|| line.strip_prefix("pub unsafe fn "))?
        .split_once('(')
        .map(|p| p.0)
}
pub(crate) fn shapes(code: &str) -> (&'static str, &'static str) {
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
            if numbers && token.ends_with("u32") && code[..start].ends_with("^ ") {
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
fn tags(body: &str, addr: u64) -> Option<String> {
    if !body.lines().next()?.ends_with("(x: u32) -> u32 {") {
        return None;
    }
    let (begin, arms) = body.split_once("    match x {\n")?;
    if begin.lines().count() != 1 {
        return None;
    }
    let arms = arms.split_once("\n    }\n}\n")?.0;
    let mut keys = BTreeSet::new();
    let mut branches = String::new();
    let mut fallback = false;
    let ty = format!("Tag{addr:X}");
    for line in arms.lines() {
        let (key, value) = line.trim().split_once(" => ")?;
        if !value.ends_with(',') || fallback {
            return None;
        }
        let mut patterns = vec![];
        if key == "_" {
            fallback = true;
            patterns.push(format!("{ty}::Other"))
        } else {
            for word in key.split(" | ") {
                let n = word.parse::<u32>().ok()?;
                if !keys.insert(n) || keys.len() > 16 {
                    return None;
                }
                patterns.push(format!("{ty}::Case{n}"))
            }
        }
        writeln!(branches, "        {} => {value}", patterns.join(" | ")).ok()?;
    }
    if !fallback || keys.len() < 2 {
        return None;
    }
    let mut code=format!("{begin}    match {ty}::from(x) {{\n{branches}    }}\n}}\n\n// Possible tag values inferred from a switch. Other inputs use the default arm.\n#[derive(Clone, Copy, Debug)]\npub enum {ty} {{\n");
    for k in &keys {
        writeln!(code, "    Case{k},").ok()?
    }
    write!(code,"    Other,\n}}\n\nimpl From<u32> for {ty} {{\n    fn from(value: u32) -> Self {{\n        match value {{\n").ok()?;
    for k in keys {
        writeln!(code, "            {k} => Self::Case{k},").ok()?
    }
    code.push_str("            _ => Self::Other,\n        }\n    }\n}\n");
    Some(code)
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
        "less_than" => {
            label("x", "left");
            label("y", "right")
        }
        _ => (),
    }
    rewrite(code, &map, true)
}

pub(crate) fn render(b: &BinaryInfo, src: String, view: View) -> io::Result<Rendered> {
    let mut out = Rendered {
        names: "address\toriginal\trust_name\tgroup\tnaming\n".into(),
        ..Default::default()
    };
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
    let mut pieces = vec![];
    let mut changes = BTreeMap::new();
    let preserve = view == View::Faithful
        || src.contains("mod __epx {")
        || src.contains("include!(")
        || src.contains("r#\"")
        || src.contains("/*")
        || src.contains("pub mod ")
        || src.starts_with(crate::linear::MARKER);
    for (j, &(pos, n, f)) in cuts.iter().enumerate() {
        let text = &src[pos..cuts.get(j + 1).map_or(src.len(), |x| x.0)];
        let (hint, group) = if preserve {
            ("", "source")
        } else {
            shapes(text)
        };
        let generated = f.name.starts_with("sub_") && n.starts_with("recovered_");
        let (new, origin) = if generated && !hint.is_empty() {
            let mut selected = hint.to_owned();
            let mut num = 1;
            while assigned.contains(&selected) {
                num += 1;
                selected = format!("{hint}_{num}")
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
        pieces.push((text, group, hint, f.address, origin));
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
    out.code.push_str(prefix);
    for (text, group, hint, addr, origin) in pieces {
        let text = if view == View::Readable {
            tags(text, addr).unwrap_or_else(|| text.into())
        } else {
            text.into()
        };
        let mut code = rewrite(&text, &changes, false);
        if !hint.is_empty() {
            code = locals(&code, hint)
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
    if typecheck(&out.code).is_err() {
        typecheck(&src)?;
        eprintln!("Epoxite kept the original Rust names because the inferred version failed type checking.");
        return render(b, src, View::Faithful);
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
                fs::write(stage.join(format!("src/{group}.rs")), text)?;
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
        fs::write(stage.join("Cargo.toml"),"[package]\nname = \"epoxite_recovered\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n")?;
        fs::write(stage.join("analysis/names.tsv"), &view.names)?;
        fs::write(stage.join("analysis/coverage.tsv"), report)?;
        fs::write(stage.join("README.md"),format!("# Recovered Rust\n\nEpoxite {}, {}. The function list for this export is in `analysis/names.tsv`. Coverage describes the analyzed input before any single-function selection. Names, widths, possible tags and record layouts are inferred. Review code and compare behavior before running it. Run `cargo check --offline` to check the code.\n",crate::VERSION,b.arch))?;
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
    fn uncertain_switch() {
        assert!(tags("pub fn k(x: u32) -> u32 {\n    match x {\n        1 => 3,\n        _ => x,\n    }\n}\n",1).is_none());
    }
}
