//! Streaming lift for straight-line AArch64 W0 arithmetic.
//! Validate every instruction. Never treat a recovered prefix as the entire function.
use crate::binary::BinaryInfo;
use std::fmt::Write;

pub const MARKER: &str = "// Epoxite • AArch64 arithmetic stream";
const RET: u32 = 0xd65f03c0;
#[derive(Clone, Copy)]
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
// Within a run of additions and subtractions, W0 is affine over Z/(2^32).
// The mask selects invariant inputs to XOR *after* that run. Never move an
// addition through a nonzero XOR mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stage {
    coeff: [i32; 8],
    bias: i32,
    xor: u8,
}
const ID: Stage = Stage {
    coeff: [1, 0, 0, 0, 0, 0, 0, 0],
    bias: 0,
    xor: 0,
};
const ZERO: Stage = Stage {
    coeff: [0; 8],
    ..ID
};
struct Program {
    stages: Vec<Stage>,
    n: usize,
    steps: usize,
}
impl Program {
    fn lift(b: &BinaryInfo) -> Option<Self> {
        if !b.raw || b.truncated || !matches!(b.arch.as_str(), "arm64" | "aarch64") {
            return None;
        }
        let body = b.data.strip_suffix(&RET.to_le_bytes())?;
        if body.is_empty() || body.len() % 4 != 0 {
            return None;
        }
        let mut stages = Vec::<Stage>::new();
        let mut n = 1;
        for bytes in body.chunks_exact(4) {
            let (op, arg) = decode(u32::from_le_bytes(bytes.try_into().ok()?))?;
            if let Operand::Reg(k) = arg {
                n = n.max(k + 1)
            }
            if matches!(arg, Operand::Reg(0)) && op != '+' {
                stages.clear();
                stages.push(ZERO);
                continue;
            }
            if stages.is_empty() || (op != '^' && stages.last()?.xor != 0) {
                stages.push(ID)
            }
            let s = stages.last_mut()?;
            let sign: i32 = if op == '-' { -1 } else { 1 };
            match arg {
                Operand::Reg(0) => {
                    for c in &mut s.coeff {
                        *c = c.wrapping_mul(2)
                    }
                    s.bias = s.bias.wrapping_mul(2);
                    if s.coeff[0] == 0 && stages.len() > 1 {
                        let v = stages.pop()?;
                        stages.clear();
                        stages.push(v);
                    }
                }
                Operand::Reg(k) if op == '^' => stages.last_mut()?.xor ^= 1 << (k - 1),
                Operand::Reg(k) => s.coeff[k] = s.coeff[k].wrapping_add(sign),
                Operand::Imm(v) => s.bias = s.bias.wrapping_add(sign * (v as i32)),
            }
            if stages.last() == Some(&ID) {
                stages.pop();
            }
        }
        Some(Self {
            stages,
            n,
            steps: body.len() / 4,
        })
    }
}
fn letter(k: usize) -> char {
    (b'a' + k as u8) as char
}
fn expression(s: &Stage) -> String {
    let mut e = match s.coeff[0] {
        0 => "0i32".into(),
        1 => "value".into(),
        k => format!("value.wrapping_mul({k})"),
    };
    for k in 1..=8 {
        let c = if k == 8 { s.bias } else { s.coeff[k] };
        if c == 0 {
            continue;
        }
        let v = if k == 8 {
            c.unsigned_abs().to_string()
        } else if c.unsigned_abs() == 1 {
            letter(k).to_string()
        } else {
            format!("{}.wrapping_mul({})", letter(k), c.wrapping_abs())
        };
        if k == 8 && c == i32::MIN {
            e.push_str(".wrapping_add(i32::MIN)")
        } else {
            write!(e, ".wrapping_{}({v})", if c < 0 { "sub" } else { "add" }).unwrap()
        }
    }
    for k in 1..8 {
        if s.xor & (1 << (k - 1)) != 0 {
            write!(e, " ^ {}", letter(k)).unwrap()
        }
    }
    e
}
// Greedy exact tandem repeats. Cap the period and stop looking once the
// default native code budget is exceeded.
fn groups(s: &[Stage], budget: usize) -> Option<Vec<(usize, usize, usize)>> {
    let mut at = 0;
    let mut cost = 0;
    let mut out = vec![];
    while at < s.len() {
        let (mut width, mut times) = (1, 1);
        for w in 1..=32.min((s.len() - at) / 2) {
            if s[at] != s[at + w] || s[at..at + w] != s[at + w..at + 2 * w] {
                continue;
            }
            width = w;
            times = 2;
            while at + (times + 1) * w <= s.len()
                && s[at..at + w] == s[at + times * w..at + (times + 1) * w]
            {
                times += 1
            }
            break;
        }
        cost += width;
        if cost > budget {
            return None;
        }
        out.push((at, width, times));
        at += width * times;
    }
    Some(out)
}
fn header(p: &Program, mode: &str) -> String {
    format!("{MARKER}\n// {} operations + RET, {} reduced stages. {mode}.\n// Generated harness, {} signed inputs. Arithmetic wraps at 32 bits.\n",p.steps,p.stages.len(),p.n)
}
fn signature(n: usize) -> String {
    (0..n)
        .map(|k| format!("{}: i32", letter(k)))
        .collect::<Vec<_>>()
        .join(", ")
}
fn native(p: &Program, blocks: &[(usize, usize, usize)]) -> String {
    let mut out = header(p, "Native Rust");
    let params = signature(p.n);
    let args = (1..p.n)
        .map(|k| format!(", {}", letter(k)))
        .collect::<String>();
    let extra = (1..p.n)
        .map(|k| format!(", {}: i32", letter(k)))
        .collect::<String>();
    writeln!(out,"#[allow(unused_variables, unused_assignments, unused_mut)]\npub fn raw_entry({params}) -> i32 {{\n    let mut value = a;").unwrap();
    let split = blocks.len() > 96;
    if split {
        writeln!(
            out,
            "    for part in PARTS {{\n        value = part(value{args});\n    }}\n    value\n}}"
        )
        .unwrap();
    }
    for (i, chunk) in blocks.chunks(96).enumerate() {
        if split {
            writeln!(out,"\n#[inline(never)]\n#[allow(unused_variables, unused_assignments)]\nfn part_{i}(mut value: i32{extra}) -> i32 {{").unwrap()
        }
        for &(at, w, n) in chunk {
            if n > 1 {
                writeln!(out, "    for _ in 0..{n} {{").unwrap()
            }
            for s in &p.stages[at..at + w] {
                writeln!(
                    out,
                    "{}    value = {};",
                    if n > 1 { "    " } else { "" },
                    expression(s)
                )
                .unwrap()
            }
            if n > 1 {
                out.push_str("    }\n")
            }
        }
        if split {
            out.push_str("    value\n}\n")
        }
    }
    if !split {
        out.push_str("    value\n}\n")
    }
    if split {
        let types = vec!["i32"; p.n].join(", ");
        writeln!(out, "\nconst PARTS: &[fn({types}) -> i32] = &[").unwrap();
        for i in 0..blocks.len().div_ceil(96) {
            writeln!(out, "    part_{i},").unwrap();
        }
        out.push_str("];\n");
    }
    cli(out, p.n)
}
struct Packed {
    shapes: Vec<u8>,
    steps: Vec<u8>,
}
fn pack(p: &Program) -> Packed {
    use std::collections::HashMap;
    let mut index = HashMap::new();
    let mut shapes = Vec::new();
    let mut steps = Vec::new();
    for s in &p.stages {
        let id = *index.entry(s.coeff).or_insert_with(|| {
            let id = (shapes.len() / 32) as u32;
            for c in s.coeff {
                shapes.extend(c.to_le_bytes())
            }
            id
        });
        // At most 2^23 input words. Seven low bits select the XOR subset.
        steps.extend(((id << 7) | u32::from(s.xor)).to_le_bytes());
        steps.extend(s.bias.to_le_bytes());
    }
    Packed { shapes, steps }
}
fn constant(out: &mut String, name: &str, data: &[u8], external: bool) {
    write!(out, "\nconst {name}: &[u8] = ").unwrap();
    if external {
        writeln!(
            out,
            "include_bytes!(\"{}.bin\");",
            name.to_ascii_lowercase()
        )
        .unwrap();
        return;
    }
    out.push_str("b\"");
    for (i, b) in data.iter().enumerate() {
        if i % 32 == 0 {
            out.push_str("\\\n    ")
        }
        if *b == 0 {
            out.push_str("\\0")
        } else {
            write!(out, "\\x{b:02x}").unwrap()
        }
    }
    out.push_str("\";\n");
}
fn compact(p: &Program, data: &Packed, external: bool) -> String {
    let mut out = header(p, "Precomputed linear combinations and XOR masks");
    let inputs = (0..8)
        .map(|i| {
            if i < p.n {
                letter(i).to_string()
            } else {
                "0".into()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        out,
        "pub fn raw_entry({}) -> i32 {{\n    let inputs = [{inputs}];",
        signature(p.n)
    )
    .unwrap();
    out.push_str(
        r#"    let mut masks = [0i32; 128];
    for i in 1..128usize {
        masks[i] = masks[i & (i - 1)] ^ inputs[1 + i.trailing_zeros() as usize];
    }
    // Compute each distinct combination of unchanged input registers once.
    let terms: Vec<_> = SHAPES.chunks_exact(32).map(|row| {
        let c = |i: usize| i32::from_le_bytes(row[4*i..4*i+4].try_into().unwrap());
        let delta = (1..8).fold(0i32, |v, i| v.wrapping_add(inputs[i].wrapping_mul(c(i))));
        (c(0), delta)
    }).collect();
    let mut value = a;
    for block in STAGES.chunks_exact(8) {
        let key = u32::from_le_bytes(block[..4].try_into().unwrap()) as usize;
        let bias = i32::from_le_bytes(block[4..].try_into().unwrap());
        let (scale, delta) = terms[key >> 7];
        value = value.wrapping_mul(scale).wrapping_add(delta).wrapping_add(bias) ^ masks[key & 127];
    }
    value
}
"#,
    );
    out = cli(out, p.n);
    constant(&mut out, "SHAPES", &data.shapes, external);
    constant(&mut out, "STAGES", &data.steps, external);
    out
}
pub fn emit(b: &BinaryInfo) -> Option<String> {
    if b.data.len() < 68 {
        return None;
    }
    let p = Program::lift(b)?;
    Some(if let Some(g) = groups(&p.stages, 1024) {
        native(&p, &g)
    } else {
        compact(&p, &pack(&p), false)
    })
}
// Build independent expected results from the validated machine words.
// Never invoke the input or the output program during recovery.
fn reference(words: &[u8], args: [i32; 8]) -> i32 {
    let mut value = args[0] as u32;
    for b in words.chunks_exact(4) {
        let w = u32::from_le_bytes(b.try_into().unwrap());
        let rhs = if matches!(w >> 24, 0x11 | 0x51) {
            (w >> 10) & 4095
        } else {
            let register = (w >> 16 & 7) as usize;
            if register == 0 {
                value
            } else {
                args[register] as u32
            }
        };
        value = match w >> 24 {
            0x11 | 0x0b => value.wrapping_add(rhs),
            0x51 | 0x4b => value.wrapping_sub(rhs),
            0x4a => value ^ rhs,
            _ => unreachable!("validated before reference evaluation"),
        };
    }
    value as i32
}
fn regression(b: &BinaryInfo, n: usize) -> String {
    let mut out=String::from("\n// Expected results evaluated from the input words by Epoxite.\n#[test]\nfn matches_input_words() {\n");
    let mut seed = 0x9e3779b9u32;
    for i in 0..16 {
        let args = match i {
            0 => [0; 8],
            1 => [1; 8],
            2 => [-1; 8],
            3 => [i32::MIN; 8],
            4 => [i32::MAX; 8],
            5 => [i32::MIN, i32::MAX, 0, -1, 1, 2, 3, 4],
            6 => [1, 2, 3, 4, 5, 6, 7, 8],
            _ => std::array::from_fn(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as i32
            }),
        };
        let result = reference(&b.data[..b.data.len() - 4], args);
        let list = args[..n]
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "    assert_eq!(raw_entry({list}), {result});").unwrap();
    }
    out.push_str("}\n");
    out
}

pub(crate) fn project(
    b: &BinaryInfo,
    dir: &std::path::Path,
    expand: bool,
) -> std::io::Result<bool> {
    let Some(p) = Program::lift(b) else {
        return Ok(false);
    };
    let checks = regression(b, p.n);
    let (mut out, mode) = if let Some(g) = groups(&p.stages, 1024) {
        let code = native(&p, &g);
        if expand {
            std::fs::write(dir.join("analysis/expanded.rs"), format!("{code}{checks}"))?;
        }
        (code, "native")
    } else {
        let data = pack(&p);
        std::fs::write(dir.join("src/shapes.bin"), &data.shapes)?;
        std::fs::write(dir.join("src/stages.bin"), &data.steps)?;
        if expand {
            let blocks = groups(&p.stages, usize::MAX).unwrap();
            std::fs::write(
                dir.join("analysis/expanded.rs"),
                native(&p, &blocks) + &checks,
            )?;
        }
        (compact(&p, &data, true), "packed")
    };
    out.push_str(&checks);
    std::fs::write(dir.join("src/main.rs"), &out)?;
    let result = std::process::Command::new("rustc")
        .args([
            "--edition=2021",
            "--emit=metadata=-",
            "--crate-name",
            "stream_check",
        ])
        .arg(dir.join("src/main.rs"))
        .stdout(std::process::Stdio::null())
        .output()?;
    if !result.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&result.stderr).to_string(),
        ));
    }
    std::fs::write(
        dir.join("analysis/optimizer.tsv"),
        format!(
            "operations\tstages\tmode\targuments\n{}\t{}\t{}\t{}\n",
            p.steps,
            p.stages.len(),
            mode,
            p.n
        ),
    )?;
    println!(
        "Arithmetic optimizer  {} instructions → {} stages ({mode})",
        p.steps,
        p.stages.len()
    );
    Ok(true)
}
fn cli(mut out: String, n: usize) -> String {
    out.push('\n');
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
    out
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
        assert!(s.contains("wrapping_add(2048)"));
        assert!(s.contains("pub fn main()"))
    }
    #[test]
    fn short_stream() {
        let s = emit(&sample(299)).unwrap();
        assert!(s.contains("wrapping_add(299)"));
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
#[cfg(test)]
mod reductions {
    use super::*;
    fn input(words: &[u32]) -> BinaryInfo {
        let bytes = words
            .iter()
            .copied()
            .chain([RET])
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        crate::machine::input(
            std::path::Path::new("x.bin"),
            Some("aarch64"),
            0,
            Some(&bytes),
        )
        .unwrap()
    }
    #[test]
    fn example() {
        let p = Program::lift(&input(&[
            0x0b010000,
            0x11000000 | (2255 << 10),
            0x51000000 | (3787 << 10),
            0x11000000 | (3306 << 10),
            0x0b020000,
            0x51000000 | (2819 << 10),
            0x4b030000,
            0x4a020000,
        ]))
        .unwrap();
        assert_eq!(p.stages.len(), 1);
        assert_eq!(
            expression(&p.stages[0]),
            "value.wrapping_add(b).wrapping_add(c).wrapping_sub(d).wrapping_sub(1045) ^ c"
        );
    }
    #[test]
    fn erase_but_preserve_arity() {
        let p = Program::lift(&input(&[0x0b070000, 0x4a000000, 0x11000400])).unwrap();
        assert_eq!(p.n, 8);
        assert_eq!(p.stages, [Stage { bias: 1, ..ZERO }]);
        assert!(Program::lift(&input(&[0xffffffff, 0x4b000000])).is_none());
    }
    #[test]
    fn cancelling_masks() {
        let p = Program::lift(&input(&[
            0x0b010000, 0x4a010000, 0x4a020000, 0x4a010000, 0x4a020000, 0x4b010000,
        ]))
        .unwrap();
        assert!(p.stages.is_empty());
    }
    #[test]
    fn repeated_blocks() {
        let b = input(&[0x11000400, 0x4a030000, 0x51000c00, 0x4a020000].repeat(4000));
        let code = emit(&b).unwrap();
        assert!(code.contains("for _ in 0..4000"));
        assert!(!code.contains("STAGES"));
    }
    #[test]
    fn self_doubling() {
        let mut w = vec![0x4a010000];
        w.extend([0x0b000000; 32]);
        let p = Program::lift(&input(&w)).unwrap();
        assert_eq!(p.stages, [ZERO]);
    }
    #[test]
    fn compare_reductions() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        for _ in 0..300 {
            let words = (0..200)
                .map(|_| {
                    let w = next();
                    match w % 5 {
                        0 => 0x11000000 | (w & 0x3ffc00),
                        1 => 0x51000000 | (w & 0x3ffc00),
                        k => [0x0b000000, 0x4b000000, 0x4a000000][k as usize - 2] | (w & 0x70000),
                    }
                })
                .collect::<Vec<_>>();
            let b = input(&words);
            let p = Program::lift(&b).unwrap();
            for _ in 0..16 {
                let args = std::array::from_fn(|_| next() as i32);
                let mut v = args[0];
                for s in &p.stages {
                    v = v.wrapping_mul(s.coeff[0]).wrapping_add(s.bias);
                    for k in 1..8 {
                        v = v.wrapping_add(args[k].wrapping_mul(s.coeff[k]))
                    }
                    for k in 1..8 {
                        if s.xor & (1 << (k - 1)) != 0 {
                            v ^= args[k]
                        }
                    }
                }
                assert_eq!(v, reference(&b.data[..b.data.len() - 4], args));
            }
        }
    }
}
