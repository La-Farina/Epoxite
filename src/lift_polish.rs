//! Final presentation of generated, already checked Rust. All rewrites
//! in this module are scoped to a single item or performed on whole tokens.
use super::*;

pub(super) fn formatted(src: &str) -> Option<String> {
    if src.len() > 4 * 1024 * 1024 || src.is_empty() {
        return None;
    }
    let mut child = Command::new("rustfmt")
        .args([
            "--edition",
            "2021",
            "--emit",
            "stdout",
            "--config-path",
            "/dev/null",
            "--config",
            "max_width=88",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = child.stdin.take()?;
    let output = std::thread::scope(|s| {
        let writer = s.spawn(move || pipe.write_all(src.as_bytes()));
        let result = child.wait_with_output().ok()?;
        writer.join().ok()?.ok()?;
        result.status.success().then_some(result.stdout)
    })?;
    let text = String::from_utf8(output).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

// The embedded ARM64 reports are independent diagnostic modules. Keep any
// referenced module and never trim a malformed or incomplete report.
pub(super) fn without_reports(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some((before, after)) = rest.split_once("pub mod epoxite_rodata_") {
        let Some((hex, _)) = after.split_once(" {") else {
            return source.into();
        };
        if !hex.bytes().all(|c| c.is_ascii_hexdigit())
            || hex.is_empty()
            || hex.len() > 16
            || !(before.is_empty() || before.ends_with('\n'))
        {
            return source.into();
        }
        let Some((body, tail)) = after.split_once("\n}\n") else {
            return source.into();
        };
        if !body.contains("pub fn apply_load(")
            || body.contains("\npub fn ")
            || source.contains(&format!("epoxite_rodata_{hex}::"))
        {
            return source.into();
        }
        out.push_str(before);
        rest = tail;
    }
    out.push_str(rest);
    if !out.lines().any(|l| function(l).is_some()) {
        source.into()
    } else {
        out
    }
}

pub(super) fn trivial(text: &str) -> Option<&'static str> {
    let (sig, body) = text.trim().split_once(" {\n")?;
    let e = body.strip_suffix('}')?.trim();
    if e == "x" && (sig.ends_with("(x: u64) -> u64") || sig.ends_with("(x: u32) -> u32")) {
        return Some("identity");
    }
    for ty in ["u32", "u64"] {
        if sig.ends_with(&format!("() -> {ty}"))
            && e.strip_suffix(ty).unwrap_or(e).parse::<u64>().is_ok()
        {
            return Some("constant");
        }
    }
    if sig.ends_with("() -> &'static str") &&
       matches!(e, "\"description() is deprecated; use Display\"" | "\"a formatter trait implementation returned an error when the underlying stream did not\""){
        return Some("library diagnostic")
    }
    None
}

pub(super) fn special(text: &str) -> Option<(&'static str, &'static str)> {
    let (sig, body) = text.trim().split_once(" {\n")?;
    if sig.ends_with("(n: u32) -> u32") && body.trim()==
        "let (mut a, mut b) = (0u32, 1u32);\n    for _ in 0..n {\n        (a, b) = (b, a.wrapping_add(b));\n    }\n    a\n}"{
        return Some(("fibonacci","loops"))
    }
    if sig.ends_with("(n: u32) -> u32")
        && body.trim().starts_with("let (mut a, mut b) = (")
        && body
            .trim()
            .ends_with("for _ in 0..n {\n        (a, b) = (b, a.wrapping_sub(b));\n    }\n    a\n}")
    {
        return Some(("subtractive_sequence", "loops"));
    }
    if let Some(size) = sig
        .split_once("(data: &[u32; ")
        .and_then(|(_, s)| s.strip_suffix("]) -> u32"))
        .and_then(|n| n.parse::<usize>().ok())
    {
        if size > 1 && body.trim() == format!("data[0].wrapping_add(data[{}])\n}}", size - 1) {
            return Some(("sum_endpoints", "slices"));
        }
    }
    if (sig.ends_with("(x: u64) -> u64") || sig.ends_with("(x: u32) -> u32"))
        && matches!(
            body.trim(),
            "x.wrapping_add(1)\n}" | "x.wrapping_add(1u64)\n}" | "x.wrapping_add(1u32)\n}"
        )
    {
        return Some(("increment", "arithmetic"));
    }
    if sig.ends_with(" -> bool") && body.trim_start().starts_with("x & ") && body.contains(" == 0")
    {
        return Some((
            if body.trim_start().starts_with("x & 1 == 0") {
                "is_even"
            } else {
                "bits_clear"
            },
            "predicates",
        ));
    }
    if sig.contains("Result<u32, u32>") && body.contains("..") && body.contains("Ok(x - ") {
        return Some(("decode_range", "results"));
    }
    if sig.contains("(n: u32)") && body.contains(".wrapping_pow(n)") {
        return Some(("integer_power", "arithmetic"));
    }
    for (prefix, name, group) in [
        ("x != y", "are_different", "predicates"),
        (
            "let n = u64::from(n);\n    (n * (n + 1) / 2) as u32",
            "triangular_number",
            "arithmetic",
        ),
        ("data.to_ascii_uppercase()", "uppercase_bytes", "buffers"),
        ("data.to_ascii_lowercase()", "lowercase_bytes", "buffers"),
        (
            "data.iter().rev().copied().collect()",
            "reverse_bytes",
            "buffers",
        ),
        (
            "data.iter().copied().filter(|&byte| byte !=",
            "filter_bytes",
            "buffers",
        ),
        (
            "data.iter().copied().filter(|x| x & 1 == 0)",
            "sum_even_words",
            "slices",
        ),
        (
            "data.iter().copied().fold(1, u32::wrapping_mul)",
            "product_words",
            "slices",
        ),
        (
            "std::str::from_utf8(data).is_ok()",
            "is_valid_utf8",
            "strings",
        ),
        (
            "data.iter().all(|&item| item != 0)",
            "all_nonzero",
            "predicates",
        ),
        (
            "data.iter().copied().max().unwrap_or(0)",
            "max_or_zero",
            "slices",
        ),
        ("text.get(..", "text_prefix", "strings"),
        ("text.get(index..", "text_suffix", "strings"),
        ("text.is_char_boundary(", "is_char_boundary", "strings"),
        (
            "u32::from(x.is_power_of_two())",
            "power_of_two_flag",
            "predicates",
        ),
        ("x.count_ones()", "count_bits", "arithmetic"),
        ("text.pop()", "pop_char", "strings"),
        ("data.pop()", "pop_item", "buffers"),
        ("data.get(..", "prefix", "slices"),
        ("data.get(index..)", "suffix", "slices"),
        ("data.iter().rposition(", "find_last_index", "slices"),
        ("data.windows(2).all", "is_ordered", "slices"),
        ("data.windows(2).any", "contains_pair", "slices"),
        ("data.iter().take(", "sum_prefix", "slices"),
        ("data.get(data.len() / 2)", "middle_item", "slices"),
        ("data.iter().rev().fold", "reverse_fold", "slices"),
        (
            "data.iter().map(|&item| item.wrapping_mul(item))",
            "sum_squares",
            "slices",
        ),
        (
            "data.iter().map(|&item| item.wrapping_add(",
            "sum_offset_words",
            "slices",
        ),
        (
            "data.iter().map(|&byte| u32::from(byte))",
            "sum_bytes",
            "slices",
        ),
        (
            "data.iter().map(|&byte| u32::from(byte >>",
            "sum_shifted_bytes",
            "slices",
        ),
        ("data.iter().copied().fold(", "sum_from", "slices"),
        ("x.is_power_of_two()", "is_power_of_two", "predicates"),
        ("x.checked_mul(", "checked_product", "results"),
        ("x.checked_rem(", "remainder_or_zero", "arithmetic"),
        ("x % ", "remainder", "arithmetic"),
        ("x / ", "quotient", "arithmetic"),
        ("x & !y", "clear_bits", "arithmetic"),
        ("(x ^ y) < 0", "opposite_signs", "predicates"),
        ("(x ^ y) >= 0", "same_sign", "predicates"),
        ("x.wrapping_add(", "align_up", "arithmetic"),
    ] {
        if !body.trim_start().starts_with(prefix) {
            continue;
        }
        if name == "sum_prefix" && !body.contains("u32::wrapping_add") {
            return Some(("fold_prefix", "slices"));
        }
        if name == "sum_from" && (body.contains(".fold(0,") || !body.contains("u32::wrapping_add"))
        {
            continue;
        }
        if name == "align_up" && !body.contains(" & !") {
            continue;
        }
        if name == "sum_offset_words" && body.contains("item.wrapping_add(1)") {
            continue;
        }
        return Some((name, group));
    }
    if sig.ends_with("(mut n: u32) -> u32") {
        let n = function(sig)?;
        if body.trim()==format!("let mut acc = 0u32;\n    while n >= 2 {{\n        acc = acc.wrapping_add({n}(n - 1));\n        n -= 2;\n    }}\n    acc.wrapping_add(n)\n}}"){
            return Some(("fibonacci_recursive","loops"))
        }
    }
    if let Some(reason) = trivial(text) {
        return Some(match reason {
            "identity" => ("identity", "helpers"),
            "constant" => ("constant_value", "constants"),
            _ => ("diagnostic_text", "strings"),
        });
    }
    if sig.ends_with(" -> bool") && body.trim_start().starts_with("x & 0x") {
        return Some((
            if body.contains(" == 0") {
                "bits_clear"
            } else {
                "bits_set"
            },
            "predicates",
        ));
    }
    if body.contains("data.iter().filter(|&&byte|") && body.contains(".count()") {
        let name = if body.contains(r"byte == b'\t'") {
            "count_tabs"
        } else if body.contains(r"byte == b'\n'") {
            "count_newlines"
        } else if body.contains("byte == needle") {
            "count_byte"
        } else {
            "count_matching"
        };
        return Some((name, "slices"));
    }
    if !body.contains('"') {
        for (expr, name) in [
            ("data.is_ascii()", "is_ascii"),
            ("!data.contains(&", "excludes_value"),
            (".position(", "find_index"),
            (".last().copied()", "last_item"),
            (".iter().any(", "any_match"),
            (".iter().all(", "all_match"),
            ("data.contains(&", "contains_value"),
            (".iter().filter(", "count_matching"),
            (".iter().copied().max()", "max_word"),
            (".iter().copied().min()", "min_word"),
        ] {
            if body.contains(expr) {
                return Some((name, "slices"));
            }
        }
        if sig.contains("&[u32;") && body.trim().starts_with("data[0].wrapping_add(data[") {
            return Some(("add_elements", "slices"));
        }
    }
    if body.trim_start().starts_with("data.ends_with(") {
        return Some(("has_suffix", "predicates"));
    }
    None
}

// A shared type is a layout hypothesis. Only pool identical, complete
// repr(C) definitions. Keep free functions to preserve the exported API.
#[derive(Default)]
pub(super) struct Layouts {
    by_fields: BTreeMap<String, String>,
    next: usize,
}
pub(super) fn layout(text: &str) -> Option<&str> {
    let (_, def) = text.split_once("\n#[repr(C)]\npub struct Record")?;
    let fields = def.split_once(" {\n")?.1.trim().strip_suffix('}')?.trim();
    if fields
        .lines()
        .all(|l| l.trim().starts_with("pub ") && l.ends_with(','))
    {
        Some(fields)
    } else {
        None
    }
}
pub(super) fn method(text: &str) -> Option<String> {
    let (sig, _) = text.split_once(" {\n")?;
    let name = function(sig)?;
    let ty = sig.split_once("(record: &")?.1.strip_suffix(") -> u32")?;
    if !ty.starts_with("Record") || !ty.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("{text}\nimpl {ty} {{\n    pub fn {name}(&self) -> u32 {{\n        {name}(self)\n    }}\n}}\n"))
}

// Assign names only for roles witnessed in the expression. Offsets and
// padding remain available even for a structure with reordered operands.
pub(super) fn record(
    text: &str,
    addr: u64,
    layouts: &mut Layouts,
    shared: bool,
    assigned: &mut BTreeSet<String>,
    table: &mut String,
) -> Option<String> {
    let (head, def) = text.split_once("\n#[repr(C)]\npub struct ")?;
    let (old, fields) = def.split_once(" {\n")?;
    if old != format!("Record{addr:X}")
        || !head
            .lines()
            .next()?
            .ends_with(&format!("(record: &{old}) -> u32 {{"))
    {
        return None;
    }
    let key = layout(text)?.to_owned();
    let previous = layouts.by_fields.get(&key).cloned();
    let index = &mut layouts.next;
    let new = if let Some(name) = &previous {
        name.clone()
    } else {
        loop {
            *index += 1;
            let name = if *index == 1 {
                "Record".to_owned()
            } else {
                format!("Record{index}")
            };
            if assigned.insert(name.clone()) {
                break name;
            }
        }
    };
    let mut changes = BTreeMap::from([(old.to_owned(), new.clone())]);
    let mut roles = BTreeMap::new();
    let expr = head.lines().nth(1)?.trim();
    let mut operands = Vec::new();
    for line in fields.lines() {
        let Some((field, ty)) = line
            .trim()
            .strip_prefix("pub ")
            .and_then(|v| v.trim_end_matches(',').split_once(": "))
        else {
            continue;
        };
        let off = field
            .strip_prefix("field_")
            .or_else(|| field.strip_prefix("padding_"))?
            .parse::<u8>()
            .ok()?;
        let term = if ty == "u32" {
            format!("record.{field}")
        } else {
            format!("u32::from(record.{field})")
        };
        operands.push((field, off, ty, term));
    }
    for (a, _, _, l) in &operands {
        for (b, _, _, r) in &operands {
            if a != b && expr.contains(&format!("{l}.wrapping_mul({r})")) {
                roles.insert(*a, "factor");
                roles.insert(*b, "multiplier");
            }
        }
    }
    let mut used = BTreeSet::new();
    for (field, off, ty, term) in operands {
        let role = roles.get(field).copied().or_else(|| {
            if expr.contains(&format!(".wrapping_add({term})")) {
                Some("addend")
            } else if expr.starts_with(&format!("{term}.wrapping_add(")) {
                Some("base")
            } else if expr.contains(&format!(".wrapping_sub({term})")) {
                Some("subtrahend")
            } else if expr.contains(&format!(" & {term}")) {
                Some("mask")
            } else {
                None
            }
        });
        let value = if shared {
            field
        } else {
            role.filter(|name| used.insert(*name)).unwrap_or(field)
        };
        if value != field {
            changes.insert(field.to_owned(), value.to_owned());
        }
        writeln!(table, "{addr:#x}\t{new}\t{off}\t{ty}\t{field}\t{value}").ok()?;
    }
    if previous.is_none() {
        layouts.by_fields.insert(key, new);
    }
    Some(rewrite(
        if shared && previous.is_some() {
            head
        } else {
            text
        },
        &changes,
        false,
    ))
}

// Use an explicit intermediate for the product. Only reorder a pure
// expression of two fields, preserving each wrapping operation.
pub(super) fn simplify(text: &str) -> String {
    if text.contains('"') || text.contains("//") || text.contains("/*") {
        return text.to_owned();
    }
    let mut code = text.to_owned();
    if code.contains("pub struct Record") {
        let mul = "u32::from(record.factor).wrapping_mul(u32::from(record.multiplier))";
        if code.matches(mul).count() == 1 && !code.contains(" product") {
            if let Some((sig, body)) = code.split_once('\n') {
                code = format!(
                    "{sig}\n    let product = {mul};\n{}",
                    body.replacen(mul, "product", 1)
                );
            }
        }
    }
    if code
        .lines()
        .next()
        .is_some_and(|s| s.ends_with(" -> u32 {"))
    {
        for from in ["1u32", "0u32"] {
            let to = from.trim_end_matches("u32");
            code = code
                .replace(&format!("return {from};"), &format!("return {to};"))
                .replace(&format!("n - {from})"), &format!("n - {to})"));
        }
    }
    code
}
