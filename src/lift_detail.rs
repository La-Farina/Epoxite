// Complete leaf functions that need a wider intermediate than their public
// signature, or instructions outside the register-level backend. Never use
// symbol names, fixed addresses or a reference binary to select an operation.
use super::*;
#[path = "lift_collections.rs"]
mod collections;
#[path = "lift_composed.rs"]
mod composed;
#[path = "lift_composite.rs"]
mod composite;
#[path = "lift_arm_count.rs"]
mod count;
#[path = "lift_dispatch.rs"]
mod dispatch;
#[path = "lift_cases.rs"]
mod cases;
#[path = "lift_modulo.rs"]
mod modulo;
#[path = "lift_guards.rs"]
mod guards;
#[path = "lift_byte_count.rs"]
mod byte_count;
#[path = "lift_lane_fold.rs"]
mod lane_fold;
#[path = "lift_float.rs"]
mod float;
#[path = "lift_arm_library.rs"]
mod library;
#[path = "lift_reductions.rs"]
mod reductions;
#[path = "lift_arm_select.rs"]
pub(super) mod select;
#[path = "lift_sse.rs"]
mod sse;
#[path = "lift_transform.rs"]
mod transform;

#[derive(Clone, Copy)]
struct Code<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Code<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let dst = self.at.checked_add(n)?;
        let b = self.bytes.get(self.at..dst)?;
        self.at = dst;
        Some(b)
    }
    fn matches(&mut self, b: &[u8]) -> bool {
        if self.bytes[self.at..].starts_with(b) {
            self.at += b.len();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, b: &[u8]) -> Option<()> {
        self.matches(b).then_some(())
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn rel(&mut self, wide: bool) -> Option<usize> {
        let disp = if wide {
            self.u32()? as i32 as isize
        } else {
            self.u8()? as i8 as isize
        };
        let t = self.at.checked_add_signed(disp)?;
        (t < self.bytes.len()).then_some(t)
    }
    fn jump(&mut self, op: u8) -> Option<usize> {
        if self.matches(&[op]) {
            return self.rel(false);
        }
        if op == 0xeb {
            self.expect(&[0xe9])?
        } else {
            self.expect(&[0x0f, op + 16])?
        }
        self.rel(true)
    }
    fn pad(&mut self) {
        // Consume only documented, side-effect-free NOP encodings.
        while self.at < self.bytes.len() {
            let mut probe = *self;
            while probe.matches(&[0x66]) {}
            probe.matches(&[0x2e]);
            let ok = if probe.matches(&[0x90]) || probe.matches(&[0x0f, 0x1f, 0]) {
                true
            } else if probe.matches(&[0x0f, 0x1f, 0x40]) {
                probe.take(1).is_some()
            } else if probe.matches(&[0x0f, 0x1f, 0x44, 0]) {
                probe.take(1).is_some()
            } else if probe.matches(&[0x0f, 0x1f, 0x80]) || probe.matches(&[0x0f, 0x1f, 0x84, 0]) {
                probe.take(4).is_some()
            } else {
                false
            };
            if !ok || probe.at - self.at > 15 {
                break;
            }
            *self = probe;
        }
    }
    fn check(&self, target: usize) -> Option<()> {
        (self.at == target).then_some(())
    }
    fn imm32(&mut self, reg: u8) -> Option<u32> {
        if self.matches(&[0x31, 0xc0 + reg * 9]) {
            return Some(0);
        }
        self.expect(&[0xb8 + reg])?;
        self.u32()
    }
    fn finish(mut self) -> Option<()> {
        self.pad();
        (self.at == self.bytes.len()).then_some(())
    }
}
fn scalar(args: &str, result: &str, expr: impl AsRef<str>) -> String {
    format!("({args}) -> {result} {{\n    {}\n}}\n", expr.as_ref())
}
fn word(expr: impl AsRef<str>) -> String {
    scalar("x: u32", "u32", expr)
}
fn pair(expr: impl AsRef<str>) -> String {
    scalar("x: u32, y: u32", "u32", expr)
}
fn cmp_sign(same: bool) -> String {
    scalar(
        "x: i32, y: i32",
        "bool",
        if same { "(x ^ y) >= 0" } else { "(x ^ y) < 0" },
    )
}
fn power() -> String {
    scalar("x: u32", "bool", "x.is_power_of_two()")
}
fn checked_product() -> String {
    scalar("x: u32", "Option<u32>", "x.checked_mul(x)")
}

// Prove floor(x*m / 2^s) == floor(x/d) on the full u32 domain.
// The excess x*(m*d-2^s) must be smaller than one unit of the numerator
// even when x%d == d-1. Reject the correction-term forms of division.
fn reciprocal(m: u32, s: u8) -> Option<u32> {
    if m == 0 || !(32..=63).contains(&s) {
        return None;
    }
    let scale = 1u128 << s;
    let d = scale.div_ceil(m as u128);
    if d < 2 || d > u32::MAX as u128 || (d * m as u128 - scale) * u32::MAX as u128 >= scale {
        return None;
    }
    Some(d as u32)
}
fn wide_arithmetic(mut c: Code) -> Option<String> {
    // A copy to a 32-bit register clears the high half before widening.
    let remainder = c.matches(&[0x89, 0xf8]);
    c.expect(&[0x89, 0xf9])?;
    if !remainder && c.matches(&[0x89, 0xf0, 0x48, 0x01, 0xc8, 0x48, 0xd1, 0xe8, 0xc3]) {
        c.finish()?;
        return Some(pair("(x & y) + ((x ^ y) >> 1)"));
    }
    let reg = if remainder { 2 } else { 0 };
    let multiplier = c.imm32(reg)?;
    c.expect(&[0x48, 0x0f, 0xaf, 0xc1 + 8 * reg, 0x48, 0xc1, 0xe8 + reg])?;
    let d = reciprocal(multiplier, c.u8()?)?;
    if remainder {
        let mul = if c.matches(&[0x6b, 0xca]) {
            c.u8()? as i8 as u32
        } else {
            c.expect(&[0x69, 0xca])?;
            c.u32()?
        };
        if d != mul {
            return None;
        }
        c.expect(&[0x29, 0xc8])?;
    }
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(word(format!("x {} {d}", if remainder { "%" } else { "/" })))
}

// Unsigned threshold ladders. Prove the join of every arm, including the
// SBB which subtracts the borrow from the final constant.
fn intervals(mut c: Code) -> Option<String> {
    let mut arms = Vec::new();
    let mut join = None;
    let mut lower = 0;
    for _ in 0..16 {
        let value = c.imm32(0)?;
        let bound = threshold(&mut c)?;
        if bound <= lower {
            return None;
        }
        if c.bytes.get(c.at).is_some_and(|b| matches!(*b, 0x72 | 0x0f)) {
            let target = c.jump(0x72)?;
            if *join.get_or_insert(target) != target {
                return None;
            }
        } else {
            return None;
        }
        arms.push((bound, value));
        lower = bound;
        if c.bytes[c.at..].starts_with(&[0x83, 0xff]) || c.bytes[c.at..].starts_with(&[0x81, 0xff])
        {
            break;
        }
    }
    let bound = threshold(&mut c)?;
    if bound <= lower {
        return None;
    }
    c.expect(&[0xb8])?;
    let base = c.u32()?;
    c.expect(&[0x83, 0xd8])?;
    let otherwise = base.wrapping_sub(c.u8()? as i8 as u32);
    c.check(join?)?;
    c.expect(&[0xc3])?;
    c.finish()?;
    arms.push((bound, otherwise.wrapping_sub(1)));
    Some(ranges(&arms, otherwise))
}
fn threshold(c: &mut Code) -> Option<u32> {
    if c.matches(&[0x83, 0xff]) {
        Some(c.u8()? as i8 as u32)
    } else {
        c.expect(&[0x81, 0xff])?;
        c.u32()
    }
}
fn ranges(arms: &[(u32, u32)], otherwise: u32) -> String {
    let mut code = String::from("match x {\n");
    let mut start = 0;
    for &(limit, v) in arms {
        let end = limit - 1;
        if start == end {
            writeln!(code, "        {start} => {v},").ok();
        } else {
            writeln!(code, "        {start}..={end} => {v},").ok();
        }
        start = limit;
    }
    write!(code, "        _ => {otherwise},\n    }}").ok();
    word(code)
}
fn scalar_x86(mut c: Code) -> Option<String> {
    if c.matches(&[0x39, 0xf7, 0x0f, 0x95, 0xc0, 0xc3])
        || c.matches(&[0x39, 0xfe, 0x0f, 0x95, 0xc0, 0xc3])
    {
        c.finish()?;
        return Some(scalar("x: i32, y: i32", "bool", "x != y"));
    }
    let out = if c.matches(&[0x40, 0x0f, 0xb6, 0xc7]) || c.matches(&[0x0f, 0xb7, 0xc7]) {
        let mask = if c.at == 4 { 255 } else { 65535 };
        let k = if c.matches(&[0x69, 0xc0]) {
            c.u32()?
        } else {
            c.expect(&[0x6b, 0xc0])?;
            c.u8()? as i8 as u32
        };
        word(format!("(x & {mask:#x}).wrapping_mul({k})"))
    } else if c.matches(&[0xc1, 0xe7]) {
        let shift = c.u8()? & 31;
        let mask = if c.matches(&[0x0f, 0xb7, 0xc6]) {
            65535
        } else {
            c.expect(&[0x40, 0x0f, 0xb6, 0xc6])?;
            255
        };
        c.expect(&[9, 0xf8])?;
        pair(format!("(x << {shift}) | (y & {mask:#x})"))
    } else if c.matches(&[0x89, 0xf0, 0xf7, 0xd0, 0x21, 0xf8]) {
        pair("x & !y")
    } else if c.matches(&[0x8d, 0x47]) {
        let k = c.u8()? as i8 as u32;
        if k == u32::MAX && c.matches(&[0x31, 0xc7, 0x39, 0xc7, 0x0f, 0x97, 0xc0]) {
            power()
        } else {
            c.expect(&[0x83, 0xe0])?;
            let mask = c.u8()? as i8 as u32;
            if k == 0 || !k.checked_add(1)?.is_power_of_two() || mask != !k {
                return None;
            }
            word(format!("x.wrapping_add({k}) & !{k}"))
        }
    } else if c.matches(&[0x31, 0xf7, 0x0f, 0x99, 0xc0]) {
        cmp_sign(true)
    } else if c.matches(&[0x89, 0xf8, 0x31, 0xf0, 0xc1, 0xe8, 31]) {
        cmp_sign(false)
    } else if c.matches(&[
        0x89, 0xf8, 0x31, 0xc9, 0xf7, 0xe0, 0x89, 0xc2, 0x0f, 0x91, 0xc1, 0x89, 0xc8,
    ]) {
        checked_product()
    } else if c.matches(&[0x85, 0xf6]) {
        let empty = c.jump(0x74)?;
        c.expect(&[0x89, 0xf8, 0x31, 0xd2, 0xf7, 0xf6, 0x89, 0xd0, 0xc3])?;
        c.check(empty)?;
        let value = c.imm32(0)?;
        pair(format!("x.checked_rem(y).unwrap_or({value})"))
    } else if c.matches(&[0x85, 0xff, 0xb9]) {
        let hi = c.u32()?;
        c.expect(&[0x0f, 0x44, 0xcf, 0xb8])?;
        let lo = c.u32()?;
        c.expect(&[0x0f, 0x49, 0xc1])?;
        word(format!(
            "if x >= 0x8000_0000 {{ {lo} }} else if x == 0 {{ 0 }} else {{ {hi} }}"
        ))
    } else {
        return None;
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(out)
}
fn wreg(i: u32, at: u8) -> u32 {
    (i >> at) & 31
}
fn imm12(i: u32) -> u32 {
    (i >> 10) & 4095
}
fn imm16(i: u32) -> u32 {
    (i >> 5) & 65535
}
fn scalar_arm(code: &[u32]) -> Option<String> {
    let (&0xd65f03c0, ops) = code.split_last()? else {
        return None;
    };
    match *ops {
        [0x2a0103e8, 0x8b204108, 0xd341fd00] => Some(pair("(x & y) + ((x ^ y) >> 1)")),
        [0x1e270000, 0x0e205800, 0x2e303800, 0x1e260000] => Some(word("x.count_ones()")),
        // UBFX encodes the low bit and inclusive high bit in UBFM.
        [op] if op & 0xffc003ff == 0x53000000 => {
            let start = (op >> 16) & 31;
            let last = (op >> 10) & 31;
            if start == 0 || last <= start || last >= 31 {
                return None;
            }
            let mask = (1u32 << (last - start + 1)) - 1;
            Some(word(format!("(x >> {start}) & {mask:#x}")))
        }
        [0x0a210000] => Some(pair("x & !y")),
        [0x33103c01, 0x2a0103e0] => Some(pair("(x << 16) | (y & 0xffff)")),
        [xor, shift]
            if (xor & !0x20001f) == 0x4a000020
                && (2..=17).contains(&wreg(xor, 0))
                && shift == 0x531f7c00 | (wreg(xor, 0) << 5) =>
        {
            Some(cmp_sign(xor & 0x200000 != 0))
        }
        [sub, xor, cmp, 0x1a9f97e0] if sub & !31 == 0x51000400 => {
            let r = wreg(sub, 0);
            let q = wreg(xor, 0);
            if !(1..=17).contains(&r)
                || !(1..=17).contains(&q)
                || r == q
                || xor != 0x4a000000 | (r << 16) | q
                || cmp != 0x6b00001f | (r << 16) | (q << 5)
            {
                return None;
            }
            Some(power())
        }
        [0x9ba07c01, 0xf2607c3f, 0x1a9f17e0] => Some(checked_product()),
        [lo, hi, mul, shr] if lo & 0xffe00000 == 0x52800000 && hi & 0xffe00000 == 0x72a00000 => {
            let r = wreg(lo, 0);
            if !(1..=17).contains(&r)
                || wreg(hi, 0) != r
                || mul != 0x9ba07c00 | (r << 16) | r
                || shr & !0x3f0000 != 0xd340fc00 | (r << 5)
            {
                return None;
            }
            let d = reciprocal(imm16(lo) | imm16(hi) << 16, ((shr >> 16) & 63) as u8)?;
            Some(word(format!("x / {d}")))
        }
        [lo, div, hi, mul, shr, rem]
            if lo & 0xffe00000 == 0x52800000
                && div & 0xffe00000 == 0x52800000
                && hi & 0xffe00000 == 0x72a00000 =>
        {
            let r = wreg(lo, 0);
            let q = wreg(div, 0);
            if !(1..=17).contains(&r)
                || !(1..=17).contains(&q)
                || r == q
                || wreg(hi, 0) != r
                || mul != 0x9ba07c00 | (r << 16) | r
                || shr & !0x3f0000 != 0xd340fc00 | (r << 5) | r
                || rem != 0x1b008000 | (q << 16) | (r << 5)
            {
                return None;
            }
            let d = reciprocal(imm16(lo) | imm16(hi) << 16, ((shr >> 16) & 63) as u8)?;
            (d == imm16(div)).then(|| word(format!("x % {d}")))
        }
        _ => None,
    }
}

// 32-bit cdecl. Stack offsets are relative to the unchanged entry ESP.
fn cdecl(mut c: Code) -> Option<String> {
    let x = [0x8b, 0x44, 0x24, 4];
    let out = if c.matches(&x) {
        if c.matches(&[0x83, 0xc0]) {
            let add = c.u8()? as i8 as u32;
            c.expect(&[0x83, 0xe0])?;
            if !add.checked_add(1)?.is_power_of_two() || add == 0 || c.u8()? as i8 as u32 != !add {
                return None;
            }
            word(format!("x.wrapping_add({add}) & !{add}"))
        } else {
            let saved = c.matches(&[0x31, 0xd2]);
            c.expect(&[0x85, 0xc0])?;
            let zero = c.jump(0x74)?;
            c.expect(&[0x8d, 0x50, 0xff, 0x85, 0xc2, 0x0f, 0x94])?;
            let reg = if saved { 0xc2 } else { 0xc0 };
            c.expect(&[reg, 0x0f, 0xb6, if saved { 0xd2 } else { 0xc0 }])?;
            c.check(zero)?;
            if saved {
                c.expect(&[0x89, 0xd0])?
            }
            scalar("x: u32", "u32", "u32::from(x.is_power_of_two())")
        }
    } else if c.matches(&[0x8b, 0x44, 0x24, 8]) {
        if c.matches(&[0xf7, 0xd0, 0x23, 0x44, 0x24, 4]) {
            pair("x & !y")
        } else if c.matches(&[0x33, 0x44, 0x24, 4]) {
            let same = c.matches(&[0xf7, 0xd0]);
            c.expect(&[0xc1, 0xe8, 31])?;
            scalar(
                "x: i32, y: i32",
                "u32",
                if same {
                    "u32::from((x ^ y) >= 0)"
                } else {
                    "u32::from((x ^ y) < 0)"
                },
            )
        } else {
            c.expect(&[0x85, 0xc0])?;
            let end = c.jump(0x74)?;
            c.expect(&[0x8b, 0x54, 0x24, 4, 0xd1, 0xe8, 0x8b, 4, 0x82])?;
            c.check(end)?;
            scalar(
                "data: &[u32]",
                "u32",
                "data.get(data.len() / 2).copied().unwrap_or(0)",
            )
        }
    } else if c.matches(&[0x0f, 0xb6, 0x44, 0x24, 4]) {
        let k = if c.matches(&[0x6b, 0xc0]) {
            c.u8()? as i8 as u32
        } else {
            c.expect(&[0x69, 0xc0])?;
            c.u32()?
        };
        word(format!("(x & 0xff).wrapping_mul({k})"))
    } else {
        c.expect(&[0x8b, 0x54, 0x24, 8])?;
        if c.matches(&[0x8b, 0x4c, 0x24, 4, 0x31, 0xc0, 0x85, 0xd2]) {
            let empty = c.jump(0x74)?;
            c.pad();
            let head = c.at;
            c.expect(&[0x83, 0xea, 1, 0xc1, 0xc0])?;
            let k = c.u8()? & 31;
            c.expect(&[0x33, 4, 0x91, 0x85, 0xd2])?;
            if c.jump(0x75)? != head {
                return None;
            }
            if c.at != empty {
                c.expect(&[0xc3])?;
                c.pad();
            }
            c.check(empty)?;
            scalar(
                "data: &[u32]",
                "u32",
                format!("data.iter().rev().fold(0u32, |acc, &item| acc.rotate_left({k}) ^ item)"),
            )
        } else {
            let first = c.matches(&x);
            c.expect(&[0x85, 0xd2])?;
            let empty = c.jump(0x74)?;
            if !first {
                c.expect(&x)?
            }
            c.expect(&[0x89, 0xd1, 0x31, 0xd2, 0xf7, 0xf1])?;
            c.check(empty)?;
            c.expect(&[0x89, 0xd0])?;
            pair("x.checked_rem(y).unwrap_or(0)")
        }
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(out)
}

pub(super) fn infer(im: &Image, f: &Function, g: &Graph) -> Option<Model> {
    if f.size > 1024 || im.b.truncated || g.start != f.address {
        return None;
    }
    let data = im.b.data.get(f.offset..f.offset.checked_add(f.size)?)?;
    if !im.unlinked.is_empty()
        && im
            .unlinked
            .range(f.offset..f.offset.checked_add(f.size)?)
            .next()
            .is_some()
    {
        return None;
    }
    let code = Code { bytes: data, at: 0 };
    if im.abi == 1 {
        if let Some(sig) = guards::intel(f.address, code) {return Some(Model::new(sig,"guarded scalar or tagged record comparison"));}
        if let Some(sig) = byte_count::intel(im, f.address, code) {
            return Some(Model::new(sig, "checked byte count and scalar exit"));
        }
        if let Some((sig, proof)) = lane_fold::x86_fold(im, f.address, code) {
            return Some(Model::new(sig, proof));
        }
    }
    if let Some(sig) = modulo::infer(g, im.abi, code) {
        return Some(Model::new(sig, "full residue-domain dispatch"));
    }
    if let Some(sig) = composite::nested(g, im.abi) {
        return Some(Model::new(
            sig,
            "nested immutable record with checked field offsets",
        ));
    }
    let res = match im.abi {
        0 if data.len() % 4 == 0 => {
            let a: Vec<_> = data
                .chunks_exact(4)
                .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
                .collect();
            if let Some(sig) = guards::arm(f.address,&a) {return Some(Model::new(sig,"guarded scalar or tagged record comparison"));}
            if let Some(sig) = byte_count::arm(&a) {
                return Some(Model::new(sig, "checked byte count and scalar exit"));
            }
            if let Some(sig) = lane_fold::infer(im, f.address, &a) {
                return Some(Model::new(sig, "seeded NEON and scalar fold with matching lane updates"));
            }
            if let Some(sig) = cases::arm(im, f.address, &a) {
                return Some(Model::new(sig, "bounded read-only value table"));
            }
            if let Some(sig) = library::table_query(im, f.address, &a) {
                return Some(Model::new(
                    sig,
                    "inferred Rust collection from layout, iterator and linked helpers",
                ));
            }
            if let Some(sig) = composed::arm(&a) {
                return Some(Model::new(
                    sig,
                    "unsigned 32-bit composition with checked constants",
                ));
            }
            if let Some(sig) = composite::arm_data(f.address, &a) {
                return Some(Model::new(sig, "inferred tag or vector layout"));
            }
            if let Some(sig) = float::arm(im, f.address, &a) {
                return Some(Model::new(sig, "scalar floating-point data flow"));
            }
            if let Some(m) = owned::arm_constants(im, f.address, &a) {
                return Some(m);
            }
            if let Some(leaf) = select::leaf(im, f.address, &a) {
                return Some(Model::new(
                    leaf,
                    "checked ARM64 leaf frame and return paths",
                ));
            }
            select::recover(im, f.address, &a)
                .or_else(|| count::count(&a))
                .or_else(|| library::recover(im, f.address, &a))
                .or_else(|| scalar_arm(&a))
                .or_else(|| dispatch::arm(&a))
                .or_else(|| dispatch::recur_arm(&a))
                .or_else(|| collections::arm(&a))
                .or_else(|| reductions::arm(&a))
                .or_else(|| reductions::wide_arm(im, f.address, &a))
                .or_else(|| transform::arm(im, f.address, &a))
        }
        1 => composed::intel(code)
            .or_else(|| composite::intel_data(f.address, code))
            .or_else(|| sse::owned(code, im, f.address))
            .or_else(|| sse::fold(code, im, f.address))
            .or_else(|| float::sse(im, f.address, code))
            .or_else(|| scalar_x86(code))
            .or_else(|| wide_arithmetic(code))
            .or_else(|| intervals(code))
            .or_else(|| cases::x86(code, im, f.address))
            .or_else(|| dispatch::table(code, im, f.address))
            .or_else(|| dispatch::recur_x86(code))
            .or_else(|| collections::x86(code))
            .or_else(|| reductions::x86(code, im, f.address)),
        2 => float::x87(code).or_else(|| cdecl(code)),
        _ => None,
    }?;
    Some(Model::new(
        res,
        "validated scalar, slice or reduction pattern",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(arch: &str, name: &str) -> Vec<u8> {
        let text = include_str!("../examples/v12c.tsv")
            .lines()
            .find_map(|s| s.strip_prefix(&format!("{arch}\t{name}\t")))
            .unwrap();
        crate::machine::parse(text, false).unwrap()
    }
    fn detailed(arch: &str, data: &[u8]) -> Option<String> {
        let b = crate::machine::input(std::path::Path::new("test.raw"), Some(arch), 0, Some(data))
            .ok()?;
        let im = Image::new(&b, abi(&b)?);
        let f = b.funcs.first()?;
        let g = decode(&im, f).ok()?;
        Some(infer(&im, f, &g)?.signature)
    }
    #[test]
    fn reject_unsafe_near_matches() {
        for (arch, name, old, new) in [
            ("x86_64", "row_squares", "660f62d4", "660f62d3"),
            ("x86_64", "row_squares", "0fafd2", "0fafd1"),
            ("x86_64", "row_squares", "4883c008", "4883c004"),
            ("x86_64", "byte_total", "660f60d9", "660f60da"),
            ("x86_64", "first_six", "03470c", "034710"),
            ("x86_64", "chop", "803c10c0", "803c10bf"),
            ("x86_64", "pop_text", "b800001100", "b801001100"),
            ("x86_64", "take32", "48894f10", "48894f08"),
            ("x86_64", "grade", "7215", "7214"),
            ("x86_64", "clock_minute", "6bca3c", "6bca3b"),
            ("aarch64", "high_bytes", "08114b0b", "080d4b0b"),
            ("aarch64", "row_cost", "080d0011", "08110011"),
            ("aarch64", "take", "0a0800f9", "0a0400f9"),
            ("aarch64", "pop_text", "090800f9", "090400f9"),
            ("aarch64", "unit_width", "2d010054", "2dffff54"),
            ("x86", "rev", "330491", "330411"),
            ("x86", "middle", "7409", "7407"),
        ] {
            let mut b = bytes(arch, name);
            let parse = |s: &str| crate::machine::parse(s, false).unwrap();
            let (before, after) = (parse(old), parse(new));
            let original = detailed(arch, &b).unwrap_or_else(|| panic!("{name} {arch}"));
            let at = b
                .windows(before.len())
                .position(|x| x == before)
                .unwrap_or_else(|| panic!("{name} {arch} {old}"));
            b[at..at + before.len()].copy_from_slice(&after);
            assert_ne!(
                detailed(arch, &b).as_ref(),
                Some(&original),
                "{name} {arch} {old}"
            );
        }
    }
    #[test]
    fn both_parts_of_a_reduction_must_change_together() {
        let mut b = bytes("aarch64", "row_cost");
        for (i, v) in [
            (10usize, 0x4f000401u32 | (7 << 5)),
            (33, 0x11000108 | (7 << 10)),
        ] {
            b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert!(detailed("aarch64", &b)
            .unwrap()
            .contains("item.wrapping_add(7)"));
    }
    #[test]
    fn complete_quotient_proof() {
        assert_eq!(reciprocal(0xaaaaaaab, 33), Some(3));
        assert_eq!(reciprocal(0xcccccccd, 35), Some(10));
        assert_eq!(reciprocal(0xaaaaaaac, 33), None);
        assert_eq!(reciprocal(0, 63), None);
        assert_eq!(reciprocal(1, 64), None);
    }
    #[test]
    fn no_recovery_from_truncated_instructions() {
        for (arch, name) in [
            ("aarch64", "row_squares"),
            ("aarch64", "pop_text"),
            ("x86_64", "row_squares"),
            ("x86_64", "first_six"),
            ("x86", "middle"),
        ] {
            let b = bytes(arch, name);
            for end in 1..b.len() {
                assert!(
                    detailed(arch, &b[..end]).is_none(),
                    "{name} truncated at {end}"
                );
            }
        }
    }
    #[test]
    fn retargeted_thresholds_and_mixed_signed_paths() {
        let b = bytes("aarch64", "grade");
        let mut a = b
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect::<Vec<_>>();
        a[1] = 0x7100001f | (123 << 10);
        let src = dispatch::arm(&a).unwrap();
        assert!(src.contains("21..=122 => 3"));
        a[7] = 0x1a88b3e0; // signed less-than, with negative inputs in the first arm
        let src = dispatch::arm(&a).unwrap();
        assert!(src.contains("123..=2147483647 => 4"));
    }
}
