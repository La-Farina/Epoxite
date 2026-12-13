//! Streaming lift for straight-line AArch64 W0 arithmetic.
//! Validate every instruction. Never treat a recovered prefix as the entire function.
use crate::binary::BinaryInfo;
use std::fmt::Write;

pub const MARKER: &str = "// Epoxite • AArch64 arithmetic stream";
const RET: u32 = 0xd65f03c0;
const FLAT_LIMIT: usize = 512;
enum Operand {
    Reg(usize),
    Imm(u32),
}
fn decode(w: u32) -> Option<(char, Operand)> {
    // Rd and Rn must both be W0. No flags, shift, or extension.
    let imm = Operand::Imm((w >> 10) & 4095);
    match w & !0x003ffc00 {
        0x11000000 => return Some(('+', imm)),
        0x51000000 => return Some(('-', imm)),
        _ => {}
    }
    let reg = Operand::Reg(((w >> 16) & 7) as usize);
    match w & !0x00070000 {
        0x0b000000 => Some(('+', reg)),
        0x4b000000 => Some(('-', reg)),
        0x4a000000 => Some(('^', reg)),
        _ => None,
    }
}
const LOOP: &str = r#"    // Each token applies one 32-bit operation to the running value.
    // a means the current value. Other letters are unchanged input registers.
    for token in OPERATIONS.split_ascii_whitespace() {
        let (op, operand) = token.split_at(1);
        let rhs = match operand {
            "a" => value,
"#;
const END: &str = r#"            decimal => decimal.parse::<i32>().expect("invalid immediate"),
        };
        value = match op {
            "+" => value.wrapping_add(rhs),
            "-" => value.wrapping_sub(rhs),
            "^" => value ^ rhs,
            _ => panic!("invalid operation"),
        };
    }
"#;
pub fn emit(b: &BinaryInfo) -> Option<String> {
    if !b.raw || b.truncated || !matches!(b.arch.as_str(), "arm64" | "aarch64") {
        return None;
    }
    let body = b.data.strip_suffix(&RET.to_le_bytes())?;
    if body.len() < 64 || body.len() % 4 != 0 {
        return None;
    }
    let steps = body.len() / 4;
    let compact = steps > FLAT_LIMIT;
    let mut ops = String::new();
    let mut used = 1u8;
    for (i, word) in body.chunks_exact(4).enumerate() {
        let (op, arg) = decode(u32::from_le_bytes(word.try_into().ok()?))?;
        let rhs = match arg {
            Operand::Imm(v) => v.to_string(),
            Operand::Reg(k) => {
                used |= 1 << k;
                if !compact && k == 0 {
                    "value".into()
                } else {
                    ((b'a' + k as u8) as char).to_string()
                }
            }
        };
        if compact {
            if i % 16 == 0 {
                ops.push('\n')
            } else {
                ops.push(' ')
            }
            write!(ops, "{op}{rhs}").unwrap();
        } else {
            match op {
                '+' => writeln!(ops, "    value = value.wrapping_add({rhs});"),
                '-' => writeln!(ops, "    value = value.wrapping_sub({rhs});"),
                _ => writeln!(ops, "    value ^= {rhs};"),
            }
            .unwrap()
        }
    }
    let n = 8 - used.leading_zeros() as usize;
    let params = (0..n)
        .map(|k| {
            format!(
                "{}{}: i32",
                if used & (1 << k) == 0 { "_" } else { "" },
                (b'a' + k as u8) as char
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut out=format!("{MARKER}\n// {steps} operations followed by RET. Arithmetic wraps at 32 bits.\n// The CLI below is a generated test harness. Pass {n} signed integers or omit them for zeros.\npub fn raw_entry({params}) -> i32 {{\n    let mut value = a;\n");
    if compact {
        out.push_str(LOOP);
        for k in 1..n {
            if used & (1 << k) != 0 {
                let c = (b'a' + k as u8) as char;
                writeln!(out, "            \"{c}\" => {c},").unwrap();
            }
        }
        out.push_str(END);
    } else {
        out.push_str(&ops)
    }
    out.push_str("    value\n}\n\n");
    let args = (0..n)
        .map(|k| format!("inputs[{k}]"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        out,
        r#"pub fn main() {{
    let mut inputs = [0i32; {n}];
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some() {{
        for input in &mut inputs {{
            *input = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| {{
                eprintln!("Expected {n} signed 32-bit integers");
                std::process::exit(2)
            }});
        }}
        if args.next().is_some() {{
            eprintln!("Too many arguments");
            std::process::exit(2)
        }}
    }}
    println!("{{}}", raw_entry({args}));
}}"#
    )
    .unwrap();
    if compact {
        writeln!(out, "\nconst OPERATIONS: &str = \"{ops}\n\";").unwrap()
    }
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(n: usize) -> BinaryInfo {
        let mut bytes = 0x11000400u32.to_le_bytes().repeat(n);
        bytes.extend(RET.to_le_bytes());
        crate::machine::input(
            std::path::Path::new("x.raw"),
            Some("aarch64"),
            0,
            Some(&bytes),
        )
        .unwrap()
    }
    #[test]
    fn long_stream() {
        let b = sample(2048);
        let (s, n) = b.generated_source();
        assert_eq!(n, 1);
        assert_eq!(s.matches("+1").count(), 2048);
        assert!(s.contains("pub fn main()"))
    }
    #[test]
    fn short_stream() {
        let s = emit(&sample(299)).unwrap();
        assert_eq!(s.matches("wrapping_add(1)").count(), 299);
        assert!(!s.contains("OPERATIONS"))
    }
    #[test]
    fn reject_partial() {
        let mut b = sample(3000);
        b.data[6000] = 1;
        assert!(emit(&b).is_none());
        assert_eq!(b.generated_source().1, 0);
        let mut b = sample(100);
        b.data.pop();
        assert!(emit(&b).is_none());
        let mut b = sample(100);
        b.truncated = true;
        assert!(emit(&b).is_none())
    }
    #[test]
    fn reject_wrong_modes() {
        for w in [
            0x91000400, 0x11400400, 0x11000401, 0x4a080000, 0x0b010400, 0x0b010020, RET,
        ] {
            assert!(decode(w).is_none())
        }
    }
}
