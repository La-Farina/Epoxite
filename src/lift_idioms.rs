//! Whole generated items only. An unknown spelling keeps its original body.
//! In particular, do not simplify a substring in a condition, literal or comment.
pub(super) struct Idiom {
    pub name: String,
    pub role: &'static str,
    pub group: &'static str,
    pub code: Option<String>,
}
fn number(s: &str) -> Option<u32> {
    s.strip_suffix("u32").unwrap_or(s).parse().ok()
}
fn arg(s: &str, head: &str) -> Option<u32> {
    number(s.strip_prefix(head)?.strip_suffix(')')?)
}
pub(super) fn analyze(text: &str) -> Option<Idiom> {
    let (sig, body) = text.trim().split_once(" {\n")?;
    let body = body.strip_suffix('}')?.trim();
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let e = flat.as_str();
    let named = |role: &'static str, group: &'static str| Idiom {
        name: role.into(),
        role,
        group,
        code: None,
    };
    let math = |role| named(role, "arithmetic");
    let expr = |role, name: String, s: String| Idiom {
        name,
        code: Some(format!("{sig} {{\n    {s}\n}}\n\n")),
        ..math(role)
    };
    if sig.ends_with("(data: &[u32]) -> usize") {
        let role = if e.contains("std::collections::BTreeSet") {
            if e.contains(".range(..") {
                Some("count_distinct_below")
            } else {
                Some("count_sorted_keys")
            }
        } else if e.contains("std::collections::HashSet") && e.ends_with(".len()") {
            Some("count_distinct")
        } else if e.contains("std::collections::HashMap") && e.ends_with(".capacity()") {
            Some("hash_map_capacity")
        } else {
            None
        };
        if let Some(role) = role {
            return Some(named(role, "collections"));
        }
    }
    if e.starts_with("data.iter().map(|&v| ") && sig.ends_with(" -> u32") {
        let role = if e.contains(".max()") {
            "max_mapped_value"
        } else if e.contains("acc.rotate_right(") {
            "rolling_sum"
        } else if e.contains("acc ^ item") {
            "xor_mapped_values"
        } else if e.contains("v.wrapping_mul(v)") {
            "sum_squares"
        } else if e.contains("v.reverse_bits()") {
            "sum_reversed_bits"
        } else if e.contains("v.swap_bytes()") {
            "sum_swapped_words"
        } else if e.contains("v.rotate_left(") {
            "sum_rotated_values"
        } else if e.contains("v & ") {
            "sum_masked_values"
        } else if e.contains("v.wrapping_mul(") {
            "sum_scaled_values"
        } else if e.contains("v.wrapping_add(") {
            "sum_incremented_values"
        } else {
            "sum_mapped_values"
        };
        return Some(named(role, "reductions"));
    }
    if sig.ends_with(" -> f32") || sig.ends_with(" -> f64") {
        let role = if sig.contains("&[") {
            "fold_samples"
        } else if e.contains("mul_add(") {
            "fused_multiply_add"
        } else if e.contains("sqrt(") {
            "square_root"
        } else if e.ends_with(".abs()") {
            "magnitude"
        } else {
            match e {
                "x + y" => "add",
                "x - y" => "subtract",
                "x / y" => "divide",
                "x * y" => "multiply",
                "x * x" => "square",
                _ => "compute",
            }
        };
        return Some(Idiom {
            name: format!("{role}_{}", sig.split_whitespace().last()?),
            ..named(role, "floats")
        });
    }
    if sig.ends_with("(x: u32) -> Result<u32, u32>") {
        let (valid, err) = e.split_once(" } else { Err(")?;
        number(err.strip_suffix(") }")?)?;
        let role = match valid {
            "if x != 0 { Ok(x)" => "require_nonzero",
            "if x != 0 { Ok(x.wrapping_sub(1))" => "checked_decrement",
            _ => {
                let limit = number(valid.strip_prefix("if x <= ")?.strip_suffix(" { Ok(x)")?)?;
                return Some(Idiom {
                    name: format!("check_limit_{limit}"),
                    ..named("check_limit", "results")
                });
            }
        };
        return Some(named(role, "results"));
    }
    if sig.contains("&Envelope") {
        return Some(named("combine_nested_fields", "records"));
    }
    if sig.contains("&Tagged") {
        return Some(named("map_payload", "records"));
    }
    if sig.contains("Option<u32>") && e.starts_with("value.unwrap_or(") {
        return Some(named("value_or_default", "results"));
    }
    if sig.contains("&mut Vec<") && e.starts_with("data.truncate(") {
        return Some(named("truncate_items", "buffers"));
    }
    if sig.contains(" -> Vec<u32>") && e.starts_with("data.iter().map(") {
        return Some(named("map_words", "buffers"));
    }
    if sig.contains("&Vec<") {
        return Some(named(
            if e.starts_with("data.first") {
                "first_item"
            } else if e.starts_with("data.last") {
                "last_item"
            } else {
                "read_item"
            },
            "buffers",
        ));
    }
    if sig.contains(" -> Box<") {
        return Some(named("box_value", "buffers"));
    }
    if sig.ends_with(" -> bool") {
        let r = match e {
            "x <= y" => "at_most",
            "x >= y" => "at_least",
            "x > y" => "greater_than",
            "x == y" => "are_equal",
            "x != 0" => "is_nonzero",
            _ if e.starts_with("x > ") => "above_limit",
            _ if e.starts_with("x == ") && e != "x == 0" => "equals_constant",
            _ => {
                let a = number(e.strip_prefix("x & ")?.strip_suffix(" == 0")?)?.checked_add(1)?;
                if a <= 2 || !a.is_power_of_two() {
                    return None;
                }
                return Some(Idiom {
                    name: format!("is_aligned_{a}"),
                    ..named("is_aligned", "predicates")
                });
            }
        };
        return Some(named(r, "predicates"));
    }
    if !sig.ends_with(" -> u32") && !sig.ends_with(" -> u64") {
        return None;
    }
    let role = match e {
        "(x & 255u32).wrapping_mul(65793)" if sig.ends_with("(x: u32) -> u32") => {
            return Some(expr(
                "repeat_low_byte",
                "repeat_low_byte".into(),
                "(x & 0xFF).wrapping_mul(0x01_01_01)".into(),
            ))
        }
        "x.min(y)" => "minimum",
        "x.max(y)" => "maximum",
        "x | y" => "bitwise_or",
        "x & y" => "bitwise_and",
        "x ^ y" => "bitwise_xor",
        "x & x.wrapping_neg()" => "lowest_set_bit",
        "x.swap_bytes()" => "swap_bytes",
        "(x & y) + ((x ^ y) >> 1)" => "midpoint",
        "(x << 16) | (y & 0xffff)" => "pack_halves",
        _ if arg(e, "x.min(").is_some() => "cap_value",
        _ if arg(e, "x.max(").is_some() => "floor_value",
        _ if arg(e, "x.saturating_add(").is_some() => "saturating_add",
        _ if e.starts_with("x ^ ") && number(&e[4..]).is_some() => "toggle_bits",
        _ if e.starts_with("x & ") && number(&e[4..]).is_some() => "mask_bits",
        _ if e.starts_with("x.wrapping_shr(") => "shift_right",
        _ if e.starts_with("x.wrapping_shl(") && e.matches('(').count() == 1 => "shift_left",
        _ => "",
    };
    if !role.is_empty() {
        return Some(math(role));
    }
    if !sig.ends_with("(x: u32) -> u32") {
        return None;
    }
    if let Some((a, b)) = e.split_once(" & ") {
        let offset = arg(a, "x.wrapping_add(")?;
        let size = offset.checked_add(1)?;
        if size > 1
            && size.is_power_of_two()
            && (number(b) == Some(!offset) || b.strip_prefix('!').and_then(number) == Some(offset))
        {
            return Some(expr(
                "align_up",
                format!("align_up_{size}"),
                format!("x.wrapping_add({offset}) & !{offset}"),
            ));
        }
    }
    if e == "if x.wrapping_sub(65) < 26u32 { x | 32u32 } else { x }" {
        return Some(expr(
            "ascii_to_lowercase",
            "ascii_to_lowercase".into(),
            "if (65..=90).contains(&x) { x + 32 } else { x }".into(),
        ));
    }
    if let Some(t) = e.strip_prefix("let value = x.wrapping_sub(") {
        let (k, test) = t.split_once("); if x ")?;
        let k = number(k)?;
        let (op, rest) = test.split_once(' ')?;
        let limit = number(rest.strip_suffix(" { value } else { value.wrapping_neg() }")?)?;
        if k == limit && matches!(op, ">" | ">=") {
            return Some(expr(
                "absolute_difference",
                format!("distance_from_{k}"),
                format!("x.abs_diff({k})"),
            ));
        }
    }
    for (op, add) in [(".wrapping_sub(", false), (".wrapping_add(", true)] {
        if let Some((l, r)) = e.split_once(op) {
            let factor = |term: &str| {
                if term == "x" {
                    Some(1u32)
                } else {
                    Some(1u32.wrapping_shl(arg(term, "x.wrapping_shl(")?))
                }
            };
            let (a, b) = (factor(l)?, factor(r.strip_suffix(')')?)?);
            let k = if add {
                a.wrapping_add(b)
            } else {
                a.wrapping_sub(b)
            };
            return Some(expr(
                "scale_value",
                format!("multiply_by_{k}"),
                format!("x.wrapping_mul({k})"),
            ));
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact() {
        let f = |s: &str| {
            analyze(&format!("pub fn f(x: u32) -> u32 {{\n{s}\n}}\n")).and_then(|i| i.code)
        };
        for (s,want) in [("x.wrapping_shl(6).wrapping_sub(x.wrapping_shl(2))","x.wrapping_mul(60)"),("x.wrapping_add(15) & 4294967280u32","& !15"),("let value = x.wrapping_sub(500); if x > 500u32 { value } else { value.wrapping_neg() }","x.abs_diff(500)")]{
 assert!(f(s).unwrap().contains(want))
 }
        for s in ["x.wrapping_add(15) & 4294967290u32","let value = x.wrapping_sub(500); if x > 502u32 { value } else { value.wrapping_neg() }","x.wrapping_add(y) & 15u32","x.wrapping_shl(3).wrapping_add(y)"] {assert!(f(s).is_none())}
    }
}
