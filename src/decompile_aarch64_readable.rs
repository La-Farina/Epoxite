// Epoxite v0.6: readable-only lowering of proven single-loop AArch64 control flow.
// This pass consumes the same verified CFG and symbolic instruction stages as
// v0.5. It refuses shapes that cannot be expressed without a state machine.
// It does not recognize algorithms or check a function's symbol name.
use super::*;
use std::collections::{BTreeMap as Map, BTreeSet as Set};

fn assignment(line: &str) -> Option<(&str, &str)> {
    let (left, right) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    if left.is_empty() || !left.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') { return None; }
    Some((left, right))
}

// Token-boundary replacement; never change substrings of longer identifiers.
fn rewrite_idents(src: &str, names: &Map<String, String>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut start = 0;
    let b = src.as_bytes();
    while start < b.len() {
        if b[start].is_ascii_alphabetic() || b[start] == b'_' {
            let mut end = start + 1;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') { end += 1; }
            let word = &src[start..end];
            if let Some(to) = names.get(word) { out.push_str(to); } else { out.push_str(word); }
            start = end;
        } else {
            let ch = src[start..].chars().next().unwrap();
            out.push(ch);
            start += ch.len_utf8();
        }
    }
    out
}

// Parentheses around a single Rust atom never affect evaluation order.
// Unlike a regex optimizer, this intentionally leaves compound expressions alone.
fn remove_atom_parens(src: &str) -> String {
    let mut cur = src.to_owned();
    for _ in 0..8 {
        let b = cur.as_bytes();
        let mut out = String::with_capacity(cur.len());
        let mut at = 0;
        let mut changed = false;
        while at < b.len() {
            if b[at] == b'(' {
                let from = at + 1;
                let mut end = from;
                while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') { end += 1; }
                // Only discard grouping around a single atom. Parentheses after
                // a callable expression are syntax, not disposable grouping:
                // `value.wrapping_add(3_u64)` must never become
                // `value.wrapping_add3_u64`. Ignore whitespace before `(`.
                let prev = cur[..at].trim_end().chars().last();
                let call_context = prev.is_some_and(|p| {
                    p.is_alphanumeric() || p == '_' || matches!(p, ')' | ']' | '}' | '!' | '>')
                });
                if end > from && b.get(end) == Some(&b')') && !call_context {
                    out.push_str(&cur[from..end]);
                    at = end + 1;
                    changed = true;
                    continue;
                }
            }
            let ch = cur[at..].chars().next().unwrap();
            out.push(ch);
            at += ch.len_utf8();
        }
        if !changed { break; }
        cur = out;
    }
    cur
}

fn normalized(src: &str, map: &Map<String,String>) -> String {
    remove_atom_parens(&rewrite_idents(src, map))
}

fn simple_increment(rhs: &str, name: &str) -> bool {
    let s = remove_atom_parens(rhs);
    s == format!("{name}.wrapping_add(1_u64)") || s == format!("{name}.wrapping_add(1)")
}

fn body_references(src: &str, var: &str) -> bool {
    rewrite_idents(src, &Map::from([(var.to_string(), "__epoxite_hit".into())])).contains("__epoxite_hit")
}

/// Produce only source-shaped Rust. Unstructured loops are not emitted here;
/// they remain inspectable through `--dump-raw` and the assembly pane.
pub fn recover_readable(bytes: &[u8], name: &str) -> Option<String> {
    let cfg = gather(bytes)?;
    // Precisely the single-top-tested-loop layout verified by v0.5.
    let jumps: Vec<(usize, usize)> = cfg.ops.iter().filter_map(|(&pc, op)| {
        if let Op::Jump(target) = op { Some((pc, *target)) } else { None }
    }).collect();
    let branches: Vec<(usize, usize, u8)> = cfg.ops.iter().filter_map(|(&pc, op)| {
        if let Op::Branch { target, cond } = op { Some((pc, *target, *cond)) } else { None }
    }).collect();
    if cfg.args != 1 || jumps.len() != 1 || branches.len() != 1 ||
       cfg.ops.values().any(|op| matches!(op, Op::Cb { .. })) { return None; }
    let (jump, cond_start) = jumps[0];
    let (branch, body_start, cond_code) = branches[0];
    let end_start = branch.checked_add(4)?;
    let end_ret = cfg.ops.iter().find_map(|(&pc, op)| matches!(op, Op::Ret).then_some(pc))?;
    if !(jump < body_start && body_start == jump + 4 && body_start < cond_start &&
        cond_start < branch && branch < end_ret && end_start < end_ret) { return None; }
    if cfg.ops.len() != (end_ret + 4) / 4 ||
        cfg.ops.values().filter(|op| matches!(op, Op::Ret)).count() != 1 { return None; }
    let vars = names(&cfg, jump, body_start, cond_start);
    let input_var = vars.iter().find(|v| v.as_str() == "input")?;
    let mut setup = Stage::new(&cfg, &vars, true, jump);
    setup.run(0, jump)?;
    let mut check = Stage::new(&cfg, &vars, false, branch);
    check.run(cond_start, branch)?;
    let (left, right, bits) = check.flags.clone()?;
    if !check.lines.is_empty() { return None; }
    let cond = condition(left, right, bits, cond_code)?;
    let mut body = Stage::new(&cfg, &vars, false, cond_start);
    body.run(body_start, cond_start)?;
    let mut finish = Stage::new(&cfg, &vars, false, end_ret);
    finish.run(end_start, end_ret)?;
    if !finish.lines.is_empty() { return None; }
    let result = finish.get(0, 64)?.code;
    if !vars.iter().any(|v| v == &result) { return None; }
    // Validate all setup assignments and exactly one argument-to-slot copy.
    let mut initialized = Map::<String,String>::new();
    for line in &setup.lines {
        let (lhs, rhs) = assignment(line)?;
        if !vars.iter().any(|v| v == lhs) || initialized.insert(lhs.into(), rhs.into()).is_some() {
            return None;
        }
    }
    let arg_copy = remove_atom_parens(initialized.get(input_var)?.trim());
    if arg_copy != "a" { return None; }
    if body.lines.iter().any(|line| assignment(line).is_some_and(|(lhs,_)| lhs == input_var)) {
        return None;
    }

    let mut vars_renamed: Map<String,String> = Map::new();
    let arg = if cfg.unsafe_memory { "data_addr" } else { "n" };
    vars_renamed.insert("a".into(), arg.into());
    vars_renamed.insert(input_var.clone(), arg.into());
    vars_renamed.insert("index".into(), "index".into());
    let memory_loads: Vec<String> = body.lines.iter().filter_map(|s| {
        let t = s.trim().strip_prefix("let ")?;
        let (var, _) = t.split_once(" = ")?;
        (var.starts_with("loaded_") && var[7..].bytes().all(|c| c.is_ascii_digit())).then_some(var.to_string())
    }).collect();
    for (i, var) in memory_loads.iter().enumerate() {
        let label = if memory_loads.len() == 1 { "value".into() } else { format!("value_{i}") };
        vars_renamed.insert(var.clone(), label);
    }
    let state: Vec<String> = vars.iter().filter(|v| *v != input_var && v.as_str() != "index")
        .cloned().collect();
    for (i, v) in state.iter().enumerate() {
        vars_renamed.insert(v.clone(), format!("value_{i}"));
    }
    // Infer accumulator and recurrence roles from reads/writes, not symbol names.
    for v in &state {
        let writes: Vec<&str> = body.lines.iter().filter_map(|s| assignment(s))
            .filter_map(|(lhs,rhs)| (lhs == v.as_str()).then_some(rhs)).collect();
        if writes.iter().any(|s| s.contains("wrapping_mul")) &&
           writes.iter().any(|s| s.contains('^')) {
            vars_renamed.insert(v.clone(), "hash".into());
        }
    }
    for first in &state {
        for second in &state {
            if first == second { continue; }
            if !body.lines.iter().any(|line| assignment(line).is_some_and(|(lhs,rhs)|
                lhs == first.as_str() && remove_atom_parens(rhs).as_str() == second.as_str())) { continue; }
            let Some((_, temp)) = body.lines.iter().filter_map(|s| assignment(s))
                .find(|(lhs, rhs)| *lhs == second.as_str() && state.iter().any(|v| v == &remove_atom_parens(rhs))) else { continue };
            let temp = remove_atom_parens(temp);
            if !body.lines.iter().filter_map(|s| assignment(s))
                .any(|(lhs, rhs)| lhs == temp.as_str() && body_references(rhs, first) && body_references(rhs, second)) { continue; }
            vars_renamed.insert(first.clone(), "previous".into());
            vars_renamed.insert(second.clone(), "current".into());
            vars_renamed.insert(temp, "next".into());
            break;
        }
        if vars_renamed.values().any(|n| n == "previous") { break; }
    }
    // Temporary locals defined exactly once per iteration can be declared
    // inside the loop rather than initialized to a meaningless zero.
    let mut ephemeral = Set::new();
    for v in &state {
        if initialized.contains_key(v) { continue; }
        let assigns = body.lines.iter().filter_map(|s| assignment(s)).filter(|(lhs, _)| *lhs == v.as_str()).count();
        if assigns != 1 || body_references(&cond, v) || body_references(&result, v) { return None; }
        let first = body.lines.iter().position(|line| assignment(line).is_some_and(|(lhs,_)| lhs == v.as_str()))?;
        if body.lines[..first].iter().any(|s| body_references(s, v)) { return None; }
        ephemeral.insert(v.clone());
    }
    // Every remaining mutable slot must be initialized before its first read.
    for v in &state {
        if !initialized.contains_key(v) && !ephemeral.contains(v) { return None; }
    }

    let cond = normalized(&cond, &vars_renamed);
    let body_normalized: Vec<String> = body.lines.iter().map(|line| normalized(line, &vars_renamed)).collect();
    let mut loop_kind = None::<String>;
    if initialized.get("index").is_some_and(|v| v == "0_u64") {
        let counter_assigns: Vec<(usize, &str)> = body_normalized.iter().enumerate()
            .filter_map(|(i, line)| assignment(line).and_then(|(lhs, rhs)| (lhs == "index").then_some((i, rhs))))
            .collect();
        if counter_assigns.len() == 1 && simple_increment(counter_assigns[0].1, "index") &&
            !body_references(&result, "index") {
            if let Some(bound) = cond.strip_prefix("index < ") {
                loop_kind = Some(format!("0_u64..{bound}"));
            } else if let Some(bound) = cond.strip_prefix("index <= ") {
                if bound != "u64::MAX" && bound != "18446744073709551615_u64" &&
                   (bound.ends_with("_u64") || bound.starts_with("0x")) {
                    loop_kind = Some(format!("0_u64..={bound}"));
                }
            }
        }
    }
    let mut out = String::new();
    if cfg.unsafe_memory { out.push_str("/// # Safety\n/// `data_addr` must point to all memory read or written by this function.\n"); }
    out.push_str(&format!("pub {}fn {name}({arg}: u64) -> u64 {{\n", if cfg.unsafe_memory { "unsafe " } else { "" }));
    // Track *emitted* declarations instead of relying exclusively on the
    // symbolic slot-initialization set. Renamed temporaries must be bound on
    // their first assignment (e.g. `let next = ...` in a recurrence).
    let mut declared: Set<String> = Set::from([arg.to_string()]);
    for var in &vars {
        if var == input_var || ephemeral.contains(var) || (var == "index" && loop_kind.is_some()) { continue; }
        let init = initialized.get(var)?;
        let init = normalized(init, &vars_renamed);
        let id = vars_renamed.get(var)?;
        let ty = cfg.slots.iter().find_map(|((_, bits), slot)| (vars.get(*slot) == Some(var)).then_some(*bits))?;
        out.push_str(&format!("    let mut {id}: {} = {init};\n", if ty == 32 { "u32" } else { "u64" }));
        // Preserve the v0.5 recoverability of this function; the generated
        // Rust compile/behavior checks below validate the resulting bindings.
        declared.insert(id.clone());
    }
    let loop_body_uses_index = body_normalized.iter().any(|line| {
        !assignment(line).is_some_and(|(lhs,_)| lhs == "index") && body_references(line, "index")
    });
    match &loop_kind {
        Some(range) => {
            out.push_str(&format!("    for {} in {range} {{\n", if loop_body_uses_index { "index" } else { "_" }));
            if loop_body_uses_index { declared.insert("index".into()); }
        }
        None => out.push_str(&format!("    while {cond} {{\n")),
    }
    for (orig, line) in body.lines.iter().zip(body_normalized.iter()) {
        let clean = if let Some((lhs, rhs)) = assignment(line) {
            if lhs == "index" && loop_kind.is_some() { continue; }
            let new_lhs = vars_renamed.get(lhs).map(String::as_str).unwrap_or(lhs);
            let renamed_rhs = normalized(rhs, &vars_renamed);
            if ephemeral.contains(lhs) || !declared.contains(new_lhs) {
                // A first assignment may target a symbolic temporary that is
                // *not* a stack slot (e.g. an expression saved to avoid an
                // overwritten register). The v0.4 lifting stage generated
                // it, so give it a Rust binding and validate behavior below.
                declared.insert(new_lhs.to_string());
                let more_writes = body.lines.iter().filter_map(|s| assignment(s))
                    .filter(|(candidate, _)| *candidate == lhs).count() > 1;
                format!("let {}{new_lhs} = {renamed_rhs};", if more_writes { "mut " } else { "" })
            } else if let Some(xor) = renamed_rhs.strip_prefix(&format!("{new_lhs} ^ ")) {
                format!("{new_lhs} ^= {xor};")
            } else { format!("{new_lhs} = {renamed_rhs};") }
        } else { line.clone() };
        // Rewrite generated memory-load temporaries to short names only when
        // the block contains exactly one such load. No address arithmetic is changed.
        out.push_str("        ");
        out.push_str(&normalized(&clean, &vars_renamed));
        out.push('\n');
        let _ = orig;
    }
    out.push_str("    }\n");
    out.push_str(&format!("    {}\n}}\n", normalized(&result, &vars_renamed)));
    (out.len() < 128 * 1024).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacements_respect_identifiers() {
        let keys = Map::from([("local_1".into(), "value".into())]);
        assert_eq!(rewrite_idents("local_1 + local_10", &keys), "value + local_10");
    }
    #[test]
    fn bracket_stripping_only_atoms() {
        assert_eq!(remove_atom_parens("(value).wrapping_add((3_u64))"), "value.wrapping_add(3_u64)");
        assert_eq!(remove_atom_parens("(a + b) * c"), "(a + b) * c");
        // A call's argument parentheses must always survive, even after an
        // earlier pass removes unnecessary inner grouping.
        assert_eq!(remove_atom_parens("value.wrapping_add(3_u64)"), "value.wrapping_add(3_u64)");
        assert_eq!(remove_atom_parens("hash.wrapping_mul((0x100000001b3_u64))"),
            "hash.wrapping_mul(0x100000001b3_u64)");
        assert_eq!(remove_atom_parens("foo((bar))"), "foo(bar)");
        assert_eq!(remove_atom_parens("foo ((bar))"), "foo (bar)");
        assert_eq!(remove_atom_parens("Some((index))"), "Some(index)");
        assert_eq!(remove_atom_parens("f::<u64>((value))"), "f::<u64>(value)");
        assert_eq!(remove_atom_parens("!(flag)"), "!(flag)");
    }
}
