// Epoxite v0.5: source-shaped lifting for a conservative single-loop AArch64 CFG.
//
// This child module reuses the *validated* v0.4 decoder/CFG. It never guesses
// instructions and refuses loops with register state carried across segments.
// All other control flow goes through v0.4's machine-state fallback.
use super::*;

const MAX_PRETTY_EXPR: usize = 4096;

#[derive(Clone)]
struct Value {
    code: String,
    deps: u128,
    constant: Option<u64>,
    zext32: bool,
}
impl Value {
    fn literal(n: u64) -> Self {
        let code = if n > 4096 { format!("0x{n:x}_u64") } else { format!("{n}_u64") };
        Self { code, deps: 0, constant: Some(n), zext32: n <= u32::MAX as u64 }
    }
    fn from(code: String, deps: u128) -> Option<Self> {
        (code.len() < MAX_PRETTY_EXPR).then_some(Self { code, deps, constant: None, zext32: false })
    }
    fn zext32(mut self) -> Self {
        // ARM64 W-register loads already zero-extend to x64.
        self.zext32 = true;
        self
    }
    fn narrow(mut self, bits: u8) -> Self {
        if bits == 32 {
            self.constant = self.constant.map(|v| v as u32 as u64);
            if let Some(v) = self.constant { self.code = Self::literal(v).code; }
            else if !self.zext32 { self.code = format!("({} as u32 as u64)", self.code); }
            self.zext32 = true;
        }
        self
    }
}

fn symbol_valid(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(c) = chars.next() else { return false; };
    if !(c.is_ascii_alphabetic() || c == '_') { return false; }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') { return false; }
    !matches!(s,
        "_" | "as" | "async" | "await" | "break" | "const" | "continue" | "crate" |
        "dyn" | "else" | "enum" | "extern" | "false" | "fn" | "for" | "if" |
        "impl" | "in" | "let" | "loop" | "match" | "mod" | "move" | "mut" |
        "pub" | "ref" | "return" | "self" | "Self" | "static" | "struct" |
        "super" | "trait" | "true" | "type" | "unsafe" | "use" | "where" |
        "while" | "yield" | "try" | "abstract" | "become" | "box" |
        "do" | "final" | "macro" | "override" | "priv" | "typeof" |
        "unsized" | "virtual")
}

// Handle simple Rust v0 module paths and legacy symbols. Generic,
// escaped, closure and back-reference forms retain their original names.
fn rust_path(s:&str)->Option<String>{
    let mut parts=Vec::new();
    let mut path=if let Some(mut p)=s.strip_prefix("_R"){
        let mut depth=1;
        while let Some(q)=p.strip_prefix("Nv"){depth+=1;p=q;if depth>32{return None}}
        p=p.strip_prefix('C')?;
        if let Some(q)=p.strip_prefix('s'){p=q.split_once('_')?.1}
        for _ in 0..depth{
            let n=p.bytes().take_while(u8::is_ascii_digit).count();
            let size=p.get(..n)?.parse::<usize>().ok()?;
            p=p.get(n..)?;
            p=p.strip_prefix('_').unwrap_or(p);
            let name=p.get(..size)?;
            if name.is_empty(){return None}
            parts.push(name);
            p=p.get(size..)?;
        }
        if !p.is_empty(){return None}
        ""
    }else{s.strip_prefix("_ZN")?.strip_suffix('E')?};
    let legacy=!path.is_empty();
    while !path.is_empty(){
        let n=path.bytes().take_while(u8::is_ascii_digit).count();
        let size=path.get(..n)?.parse::<usize>().ok()?;
        if size==0||parts.len()>32{return None}
        path=path.get(n..)?;
        parts.push(path.get(..size)?);
        path=path.get(size..)?;
    }
    if legacy{
        let hash=parts.pop()?.strip_prefix('h')?;
        if hash.len()!=16||!hash.bytes().all(|b|b.is_ascii_hexdigit()){return None}
    }
    if parts.is_empty()||parts.iter().any(|p|!p.bytes().all(|b|b==b'_'||b.is_ascii_alphanumeric())){return None}
    Some(parts.join("_"))
}

/// Keep user-visible names when they are known ELF symbol identifiers.
/// Stripped addresses and non-Rust symbols retain their address-based names.
pub fn source_name(symbol: &str, address: u64) -> String {
    if let Some(path)=rust_path(symbol){return format!("rust_{path}_{address:x}")}
    if symbol.starts_with("sub_") || symbol.starts_with('.') || !symbol_valid(symbol)
        || symbol.starts_with("recovered_") {
        format!("recovered_{address:x}")
    } else { symbol.to_string() }
}

fn local_id(cfg: &Cfg, pc: usize, rn: usize, offset: i64, bits: u8) -> Option<usize> {
    let addr = cfg.frames.get(&pc)?.slot(rn, offset)?;
    cfg.slots.get(&(addr, bits)).copied()
}

fn loop_counter(cfg: &Cfg, body: usize, cond: usize) -> Option<usize> {
    for pc in (body..cond.saturating_sub(8)).step_by(4) {
        let (Some(Op::Mem { load: true, rt: r0, rn: b0, bits: width0, offset: off0 }),
             Some(Op::Arith { rd, rn, rm: None, imm: 1, bits: width1, subtract: false, flags: false }),
             Some(Op::Mem { load: false, rt: r2, rn: b2, bits: width2, offset: off2 })) =
            (cfg.ops.get(&pc).copied(), cfg.ops.get(&(pc + 4)).copied(),
             cfg.ops.get(&(pc + 8)).copied()) else { continue };
        if r0 == rd && rd == rn && rd == r2 && width0 == width1 && width1 == width2 {
            let x = local_id(cfg, pc, b0, off0, width0)?;
            if Some(x) == local_id(cfg, pc + 8, b2, off2, width2) { return Some(x); }
        }
    }
    None
}

fn names(cfg: &Cfg, first_jump: usize, body: usize, cond: usize) -> Vec<String> {
    let mut result: Vec<String> = (0..cfg.slots.len()).map(|i| format!("local_{i}")).collect();
    if let Some(index) = loop_counter(cfg, body, cond) {
        result[index] = "index".into();
    }
    for pc in (0..first_jump).step_by(4) {
        if let Some(Op::Mem { load: false, rt: 0, rn, bits: 64, offset }) = cfg.ops.get(&pc) {
            if let Some(idx) = local_id(cfg, pc, *rn, *offset, 64) {
                if result[idx] != "index" { result[idx] = "input".into(); break; }
            }
        }
    }
    result
}

fn binary_expr(lhs: Value, rhs: Value, bits: u8, op: &str) -> Option<Value> {
    let mask = if bits == 32 { u32::MAX as u64 } else { u64::MAX };
    let constant = match (lhs.constant, rhs.constant) {
        (Some(a), Some(b)) => Some(match op {
            "add" => a.wrapping_add(b), "sub" => a.wrapping_sub(b),
            "mul" => a.wrapping_mul(b), "and" => a & b,
            "or" => a | b, "xor" => a ^ b, _ => return None,
        } & mask), _ => None,
    };
    if let Some(c) = constant { return Some(Value::literal(c)); }
    // Preserve known zero-extended values across identity operations.
    match (op, lhs.constant, rhs.constant) {
        ("or" | "xor" | "add", Some(0), _) => return Some(rhs.narrow(bits)),
        ("or" | "xor" | "add" | "sub", _, Some(0)) => return Some(lhs.narrow(bits)),
        _ => (),
    }
    // Keep 64-bit expressions in their native Rust type. 32-bit operations
    // still require explicit truncation to preserve AArch64 W-register rules.
    let expr = match (bits, op) {
        (_, "or" | "xor" | "add") if lhs.constant == Some(0) => rhs.code.clone(),
        (_, "or" | "xor" | "add" | "sub") if rhs.constant == Some(0) => lhs.code.clone(),
        (64, "add" | "sub" | "mul") =>
            format!("({}).wrapping_{op}({})", lhs.code, rhs.code),
        (64, "and" | "or" | "xor") =>
            format!("({}) {} ({})", lhs.code, match op { "and" => "&", "or" => "|", _ => "^" }, rhs.code),
        (32, "add" | "sub" | "mul") =>
            format!("(({} as u32).wrapping_{op}({} as u32)) as u64", lhs.code, rhs.code),
        (32, "and" | "or" | "xor") =>
            format!("(({} as u32) {} ({} as u32)) as u64", lhs.code, match op { "and" => "&", "or" => "|", _ => "^" }, rhs.code),
        _ => return None,
    };
    Value::from(expr, lhs.deps | rhs.deps)
}

fn condition(left: Value, right: Value, bits: u8, code: u8) -> Option<String> {
    let ty = match (bits, code) {
        (32, 0..=9) => "u32", (64, 0..=9) => "u64",
        (32, 10..=13) => "i32", (64, 10..=13) => "i64", _ => return None,
    };
    let op = match code { 0 => "==", 1 => "!=", 2 => ">=", 3 => "<",
        8 => ">", 9 => "<=", 10 => ">=", 11 => "<", 12 => ">", 13 => "<=", _ => return None };
    Some(if bits == 64 && ty == "u64" {
        format!("({}) {op} ({})", left.code, right.code)
    } else {
        format!("(({}) as {ty}) {op} (({}) as {ty})", left.code, right.code)
    })
}

struct Stage<'a> {
    cfg: &'a Cfg,
    vars: &'a [String],
    regs: [Option<Value>; 31],
    flags: Option<(Value, Value, u8)>,
    lines: Vec<String>,
    limit: usize,
}
impl<'a> Stage<'a> {
    fn new(cfg: &'a Cfg, vars: &'a [String], args: bool, limit: usize) -> Self {
        let mut regs: [Option<Value>; 31] = std::array::from_fn(|_| None);
        if args {
            for i in 0..cfg.args {
                regs[i] = Value::from(["a", "b", "c", "d", "e", "f", "g", "h"][i].into(), 0);
            }
        }
        Self { cfg, vars, regs, flags: None, lines: Vec::new(), limit }
    }
    fn get(&self, r: usize, bits: u8) -> Option<Value> {
        if r == 31 { return Some(Value::literal(0)); }
        self.regs.get(r)?.clone().map(|v| v.narrow(bits))
    }
    fn set(&mut self, r: usize, bits: u8, v: Value) -> Option<()> {
        if r == 31 { return Some(()); }
        let v = v.narrow(bits);
        if v.code.len() >= MAX_PRETTY_EXPR { return None; }
        *self.regs.get_mut(r)? = Some(v);
        Some(())
    }
    fn future_reads(&self, r: usize, after: usize) -> bool {
        for pc in ((after + 4)..self.limit).step_by(4) {
            let Some(op) = self.cfg.ops.get(&pc).copied() else { return false; };
            let (reads, writes): (Vec<usize>, Option<usize>) = match op {
                Op::Mem { load, rt, rn, .. } =>
                    (if rn == 31 || rn == 29 { if load { vec![] } else { vec![rt] } }
                     else if load { vec![rn] } else { vec![rn, rt] }, if load { Some(rt) } else { None }),
                Op::Arith { rd, rn, rm, .. } => {
                    let mut v = vec![rn]; if let Some(x) = rm { v.push(x); }
                    (v, Some(rd))
                }
                Op::Logic { rd, rn, rm, .. } | Op::Mul { rd, rn, rm, .. } => (vec![rn, rm], Some(rd)),
                Op::Wide { rd, kind, .. } => (if kind == 2 { vec![rd] } else { vec![] }, Some(rd)),
                Op::Shift { rd, rn, .. } => (vec![rn], Some(rd)),
                Op::Cb { rn, .. } => (vec![rn], None),
                Op::Ret => (vec![0], None),
                _ => (vec![], None),
            };
            if reads.contains(&r) { return true; }
            if writes == Some(r) { return false; }
        }
        false
    }
    fn change_slot(&mut self, slot: usize, pc: usize) -> Option<()> {
        let flag_dep = self.flags.as_ref().map(|(a, b, _)| a.deps | b.deps).unwrap_or(0);
        if (flag_dep & (1_u128 << slot)) != 0 { return None; }
        for r in 0..31 {
            if self.regs[r].as_ref().is_some_and(|v| v.deps & (1_u128 << slot) != 0) {
                if self.future_reads(r, pc) {
                    let v = self.regs[r].clone()?;
                    let name = format!("held_{pc}_{r}");
                    self.lines.push(format!("let {name} = {};", v.code));
                    self.regs[r] = Value::from(name, 0);
                } else { self.regs[r] = None; }
            }
        }
        Some(())
    }
    fn emit(&mut self, pc: usize) -> Option<()> {
        let op = *self.cfg.ops.get(&pc)?;
        match op {
            Op::Nop | Op::Sp(_) | Op::Fp(_) => (),
            Op::Mem { load, rt, rn, bits, offset } => {
                let size = if bits == 32 { "u32" } else { "u64" };
                if rn == 31 || rn == 29 {
                    let slot = local_id(self.cfg, pc, rn, offset, bits)?;
                    if load {
                        self.set(rt, bits, Value::from(self.vars[slot].clone(), 1_u128 << slot)?)?;
                    } else {
                        let v = self.get(rt, bits)?;
                        self.change_slot(slot, pc)?;
                        self.lines.push(if bits == 64 {
                            format!("{} = {};", self.vars[slot], v.code)
                        } else {
                            format!("{} = ({}) as {size};", self.vars[slot], v.code)
                        });
                    }
                } else {
                    let base = self.get(rn, 64)?;
                    let addr = if offset == 0 { base.code }
                        else { format!("({}).wrapping_add({offset}_i64 as u64)", base.code) };
                    if load {
                        let var = format!("loaded_{pc}");
                        self.lines.push(format!("let {var} = unsafe {{ ({addr} as usize as *const {size}).read_unaligned() }} as u64;"));
                        let loaded = Value::from(var, 0)?;
                        self.set(rt, bits, if bits == 32 { loaded.zext32() } else { loaded })?;
                    } else {
                        let v = self.get(rt, bits)?;
                        self.lines.push(format!("unsafe {{ ({addr} as usize as *mut {size}).write_unaligned(({}) as {size}); }}", v.code));
                    }
                }
            }
            Op::Arith { rd, rn, rm, imm, bits, subtract, flags } => {
                let a = self.get(rn, bits)?;
                let b = if let Some(r) = rm { self.get(r, bits)? } else { Value::literal(imm) };
                if flags { self.flags = Some((a.clone(), b.clone(), bits)); }
                if rd != 31 {
                    self.set(rd, bits, binary_expr(a, b, bits, if subtract { "sub" } else { "add" })?)?;
                }
            }
            Op::Logic { rd, rn, rm, bits, op } => {
                let a = self.get(rn, bits)?; let b = self.get(rm, bits)?;
                self.set(rd, bits, binary_expr(a, b, bits, match op { 0 => "and", 1 => "or", 2 => "xor", _ => return None })?)?;
            }
            Op::Mul { rd, rn, rm, bits } => {
                let a = self.get(rn, bits)?; let b = self.get(rm, bits)?;
                self.set(rd, bits, binary_expr(a, b, bits, "mul")?)?;
            }
            Op::Wide { rd, bits, kind, shift, imm } => {
                let mask = if bits == 32 { u32::MAX as u64 } else { u64::MAX };
                let val = match kind {
                    0 => Value::literal((imm << shift) & mask),
                    1 => Value::literal(!(imm << shift) & mask),
                    2 => {
                        let old = self.get(rd, bits)?;
                        if let Some(n) = old.constant {
                            Value::literal((n & !(0xffff_u64 << shift) | (imm << shift)) & mask)
                        } else {
                            Value::from(format!("(({}) & !(0xffff_u64 << {shift}) | (0x{imm:x}_u64 << {shift})) & 0x{mask:x}_u64", old.code), old.deps)?
                        }
                    }
                    _ => return None,
                };
                self.set(rd, bits, val)?;
            }
            Op::Shift { rd, rn, bits, shift, kind } => {
                let old = self.get(rn, bits)?;
                let ty = if bits == 32 { "u32" } else { "u64" };
                let expr = match kind {
                    0 if bits == 64 => format!("({}).wrapping_shl({shift})", old.code),
                    1 if bits == 64 => format!("({}).wrapping_shr({shift})", old.code),
                    0 => format!("(({} as {ty}).wrapping_shl({shift})) as u64", old.code),
                    1 => format!("(({} as {ty}).wrapping_shr({shift})) as u64", old.code),
                    2 => format!("((({}) as {}) >> {shift}) as u64", old.code,
                        if bits == 32 { "i32" } else { "i64" }),
                    _ => return None,
                };
                self.set(rd, bits, Value::from(expr, old.deps)?)?;
            }
            Op::Ret | Op::Jump(_) | Op::Branch { .. } | Op::Cb { .. } => return None,
        }
        (self.lines.len() < 500).then_some(())
    }
    fn run(&mut self, start: usize, end: usize) -> Option<()> {
        for pc in (start..end).step_by(4) { self.emit(pc)?; }
        Some(())
    }
}

/// Pretty path: single top-tested natural loop, no carried register state.
/// If any condition fails, returns None and v0.4 CFG lifting is retained.
pub fn recover_pretty(bytes: &[u8], name: &str, legacy_name: &str) -> Option<String> {
    let cfg = gather(bytes)?;
    let jumps: Vec<(usize, usize)> = cfg.ops.iter().filter_map(|(&pc, op)| {
        if let Op::Jump(t) = op { Some((pc, *t)) } else { None }
    }).collect();
    let branches: Vec<(usize, usize, u8)> = cfg.ops.iter().filter_map(|(&pc, op)| {
        if let Op::Branch { target, cond } = op { Some((pc, *target, *cond)) }
        else { None }
    }).collect();
    if jumps.len() != 1 || branches.len() != 1 || cfg.ops.values().any(|op| matches!(op, Op::Cb { .. })) { return None; }
    let (entry_jump, cond_start) = jumps[0];
    let (cond_branch, body_start, cond_code) = branches[0];
    let exit_start = cond_branch.checked_add(4)?;
    let exit_ret = cfg.ops.iter().find_map(|(&pc, op)| matches!(op, Op::Ret).then_some(pc))?;
    if !(entry_jump < body_start && body_start == entry_jump + 4 && body_start < cond_start
        && cond_start < cond_branch && cond_branch < exit_ret) { return None; }
    if exit_start >= exit_ret || cfg.ops.values().filter(|op| matches!(op, Op::Ret)).count() != 1 { return None; }
    // Entire function must follow this exact linear layout: no hidden extra branch targets.
    if cfg.ops.len() != (exit_ret + 4) / 4 { return None; }
    for pc in (0..entry_jump).chain(body_start..cond_start).chain(cond_start..cond_branch).chain(exit_start..exit_ret) {
        if pc % 4 == 0 && !cfg.ops.contains_key(&pc) { return None; }
    }
    let vars = names(&cfg, entry_jump, body_start, cond_start);
    let mut setup = Stage::new(&cfg, &vars, true, entry_jump);
    setup.run(0, entry_jump)?;
    let mut check = Stage::new(&cfg, &vars, false, cond_branch);
    check.run(cond_start, cond_branch)?;
    let (lhs, rhs, width) = check.flags.clone()?;
    let condition = condition(lhs, rhs, width, cond_code)?;
    let mut body = Stage::new(&cfg, &vars, false, cond_start);
    body.run(body_start, cond_start)?;
    let mut end = Stage::new(&cfg, &vars, false, exit_ret);
    end.run(exit_start, exit_ret)?;
    let result = end.get(0, 64)?.code;
    let params = (0..cfg.args).map(|i| format!("{}: u64", ["a", "b", "c", "d", "e", "f", "g", "h"][i]))
        .collect::<Vec<_>>().join(", ");
    let args = (0..cfg.args).map(|i| ["a", "b", "c", "d", "e", "f", "g", "h"][i])
        .collect::<Vec<_>>().join(", ");
    let visibility = if cfg.unsafe_memory { "unsafe " } else { "" };
    let mut out = "// Structured single-loop lift; inferred locals, not original source.\n".to_string();
    if cfg.unsafe_memory {
        out.push_str("// SAFETY: all pointer arguments must be valid for the memory accesses below.\n");
    }
    out.push_str(&format!("pub {visibility}fn {name}({params}) -> u64 {{\n"));
    for (index, ((_, bits), _)) in cfg.slots.iter().enumerate() {
        out.push_str(&format!("    let mut {}: {} = 0;\n", vars[index], if *bits == 32 { "u32" } else { "u64" }));
    }
    for s in &setup.lines { out.push_str(&format!("    {s}\n")); }
    out.push_str("    loop {\n");
    for s in &check.lines { out.push_str(&format!("        {s}\n")); }
    out.push_str(&format!("        if !({condition}) {{ break; }}\n"));
    for s in &body.lines { out.push_str(&format!("        {s}\n")); }
    out.push_str("    }\n");
    for s in &end.lines { out.push_str(&format!("    {s}\n")); }
    out.push_str(&format!("    {result}\n}}\n"));
    if name != legacy_name {
        out.push_str(&format!("\n#[doc(hidden)]\npub {visibility}fn {legacy_name}({params}) -> u64 {{ {name}({args}) }}\n"));
    }
    (out.len() < 128 * 1024).then_some(out)
}

/// Preserve v0.4's faithful CFG path while giving named symbols readable entry points.
pub fn recover_cfg_named(bytes: &[u8], preferred: &str, legacy: &str) -> Option<String> {
    let cfg = gather(bytes)?;
    let mut src = super::recover_cfg(bytes, preferred)?;
    if preferred != legacy {
        let params = (0..cfg.args).map(|i| format!("{}: u64", ["a", "b", "c", "d", "e", "f", "g", "h"][i]))
            .collect::<Vec<_>>().join(", ");
        let args = (0..cfg.args).map(|i| ["a", "b", "c", "d", "e", "f", "g", "h"][i])
            .collect::<Vec<_>>().join(", ");
        let visibility = if cfg.unsafe_memory { "unsafe " } else { "" };
        src.push_str(&format!("\n#[doc(hidden)]\npub {visibility}fn {legacy}({params}) -> u64 {{ {preferred}({args}) }}\n"));
    }
    Some(src)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn name_rules() {
        assert_eq!(source_name("fibonacci", 0xae0), "fibonacci");
        assert_eq!(source_name("std::foo", 0xae0), "recovered_ae0");
        assert_eq!(source_name("sub_8a0_unwind", 0x8a0), "recovered_8a0");
        assert_eq!(source_name("fn", 1), "recovered_1");
    }
    #[test]
    fn unsupported_control_flow_falls_back() {
        // Two branches => not a simple natural loop. Do not invent code.
        let mut ops = Vec::new();
        for w in [0x9400_0000u32, 0xd65f_03c0] { ops.extend_from_slice(&w.to_le_bytes()); }
        assert!(recover_pretty(&ops, "bad", "recovered_0").is_none());
    }
}


mod readable {
    include!("decompile_aarch64_readable.rs");
}
pub use readable::recover_readable;
