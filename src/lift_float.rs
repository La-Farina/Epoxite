//! Scalar floating-point leaves. Preserve operand order, precision, signed
//! zero and the difference between fused and separately rounded operations.
use super::*;
const INPUTS: [&str; 8] = ["x", "y", "z", "a", "b", "c", "d", "e"];
#[derive(Default)]
struct Values {
    bits: u32,
    regs: [Option<String>; 32],
    operations: usize,
    after_call: bool,
}
impl Values {
    fn width(&mut self, w: u32) -> Option<()> {
        if self.bits != 0 && self.bits != w {
            return None;
        }
        self.bits = w;
        Some(())
    }
    fn get(&self, r: u32) -> Option<String> {
        self.regs[r as usize].clone().or_else(|| {
            if self.after_call {
                None
            } else {
                INPUTS.get(r as usize).map(|s| s.to_string())
            }
        })
    }
    fn put(&mut self, d: u32, s: String) -> Option<()> {
        if s.len() > 768 {
            return None;
        }
        // A method on -1.0f32 would otherwise bind before the sign.
        self.regs[d as usize] = Some(if s.starts_with('-') {
            format!("({s})")
        } else {
            s
        });
        Some(())
    }
    fn result(&self) -> Option<String> {
        let e = self.regs[0].as_deref()?;
        if self.operations == 0 || self.bits == 0 {
            return None;
        }
        let names = e
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect::<BTreeSet<_>>();
        let n = INPUTS.iter().take_while(|x| names.contains(**x)).count();
        if n == 0 || INPUTS[n..].iter().any(|x| names.contains(x)) {
            return None;
        }
        let ty = format!("f{}", self.bits);
        let args = INPUTS[..n]
            .iter()
            .map(|x| format!("{x}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let e = e
            .strip_prefix('(')
            .and_then(|v| v.strip_suffix(')'))
            .filter(|_| {
                let mut depth = 0;
                e.bytes().take(e.len() - 1).all(|c| {
                    depth += i32::from(c == b'(') - i32::from(c == b')');
                    depth > 0
                })
            })
            .unwrap_or(e);
        Some(scalar(&args, &ty, e.replace("ZERO", &format!("0.0{ty}"))))
    }
}
fn constant(w: u32, v: u64) -> String {
    if w == 32 {
        let f = f32::from_bits(v as u32);
        if f.is_finite() {
            return format!("{f:?}f32");
        }
    } else {
        let f = f64::from_bits(v);
        if f.is_finite() {
            return format!("{f:?}f64");
        }
    }
    format!("f{w}::from_bits({v})")
}
pub(super) fn arm(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let (&ret, ops) = a.split_last()?;
    if ret != 0xd65f03c0 || ops.len() > 40 {
        return None;
    }
    let mut v = Values::default();
    let mut pages = [None; 32];
    for (idx, &op) in ops.iter().enumerate() {
        let (d, n, m, k) = (op & 31, (op >> 5) & 31, (op >> 16) & 31, (op >> 10) & 31);
        let at = pc.checked_add(idx as u64 * 4)?;
        if op == 0xd503201f {
            continue;
        }
        if (8..=17).contains(&d) && op & 0x1f000000 == 0x10000000 {
            pages[d as usize] = Some(select::adr(at, op, d)?);
            continue;
        }
        if (8..16).contains(&d) {
            return None;
        } // callee-saved low lanes
        if matches!(op & 0xffc00000, 0xbd400000 | 0xfd400000) {
            let w = if op >> 30 == 2 { 32 } else { 64 };
            v.width(w)?;
            let addr = pages[n as usize]?.checked_add(u64::from(imm12(op) * (w / 8)))?;
            v.put(d, constant(w, im.constant(addr, (w / 8) as usize)?))?;
            continue;
        }
        let w = if op & 0x400000 == 0 { 32 } else { 64 };
        v.width(w)?;
        let op = op & !0x400000;
        if op & 0xffe01fe0 == 0x1e201000 {
            let imm = (op >> 13) & 255;
            let value =
                (16 + (imm & 15)) as f64 / 16.0 * 2f64.powi((((imm >> 4) & 7) ^ 4) as i32 - 3);
            let value = if imm & 128 != 0 { -value } else { value };
            v.put(d, format!("{value:?}f{w}"))?;
            continue;
        }
        if op == 0x1e2703e0 | d && w == 32 || op == 0x9e2703e0 | d && w == 64 {
            v.put(d, format!("0.0f{w}"))?;
            continue;
        }
        let l = v.get(n)?;
        if op & !0x3ff == 0x1e204000 {
            v.put(d, l)?;
            continue;
        }
        let e = match op & !0x3ff {
            0x1e20c000 => format!("{l}.abs()"),
            0x1e214000 => format!("(-{l})"),
            0x1e21c000 => format!("{l}.sqrt()"),
            _ => {
                let r = v.get(m)?;
                match op & !0x1f03ff {
                    0x1e202800 => format!("({l} + {r})"),
                    0x1e203800 => format!("({l} - {r})"),
                    0x1e200800 => format!("({l} * {r})"),
                    0x1e201800 => format!("({l} / {r})"),
                    0x7ea0d400 => format!("({l} - {r}).abs()"),
                    _ if op & 0xffe08000 == 0x1f000000 => {
                        format!("{l}.mul_add({r}, {})", v.get(k)?)
                    }
                    _ => return None,
                }
            }
        };
        v.put(d, e)?;
        v.operations += 1;
    }
    v.result()
}
fn math_import(im: &Image, base: u64, c: &mut Code) -> Option<u32> {
    let off = c.u32()? as i32;
    let addr = base
        .checked_add(c.at as u64)?
        .checked_add_signed(off as i64)?;
    if !im.slots.contains_key(&addr) {
        return builtin_fma(im, addr);
    }
    match im.slots.get(&addr)?.as_str() {
        "fma" => Some(64),
        "fmaf" => Some(32),
        _ => None,
    }
}
fn fused(v: &mut Values, w: u32) -> Option<()> {
    v.width(w)?;
    let e = format!("{}.mul_add({}, {})", v.get(0)?, v.get(1)?, v.get(2)?);
    v.regs.fill(None);
    v.after_call = true;
    v.operations += 1;
    v.put(0, e)
}
pub(super) fn sse(im: &Image, base: u64, mut c: Code) -> Option<String> {
    if c.bytes.len() > 224 {
        return None;
    }
    c.matches(&[0xf3, 0x0f, 0x1e, 0xfa]);
    let mut v = Values::default();
    let saved = c.matches(&[0x53]);
    let mut frame = if !saved && c.matches(&[0x50]) {
        8
    } else if c.matches(&[0x48, 0x83, 0xec]) {
        let n = c.u8()?;
        if n == 0 || n > 96 {
            return None;
        }
        n
    } else {
        0
    };
    let mut spill = BTreeMap::new();
    let mut indirect = None;
    loop {
        if saved && c.matches(&[0x48, 0x8b, 0x1d]) {
            indirect = Some(math_import(im, base, &mut c)?);
            continue;
        }
        if saved && c.matches(&[0x48, 0x89, 0xd8]) {
            c.expect(&[0x48, 0x83, 0xc4, frame, 0x5b, 0xff, 0xe0])?;
            fused(&mut v, indirect?)?;
            break;
        }
        if !saved && frame == 0 && c.matches(&[0xff, 0x25]) {
            fused(&mut v, math_import(im, base, &mut c)?)?;
            break;
        }
        if (frame + u8::from(saved) * 8) % 16 == 8 {
            if c.matches(&[0xff, 0x15]) {
                fused(&mut v, math_import(im, base, &mut c)?)?;
                continue;
            }
            if saved && c.matches(&[0xff, 0xd3]) {
                fused(&mut v, indirect?)?;
                continue;
            }
        }
        if !saved && frame == 0 && c.matches(&[0xc3]) {
            break;
        }
        if !saved
            && frame != 0
            && ((frame == 8 && c.matches(&[0x58])) || c.matches(&[0x48, 0x83, 0xc4, frame]))
        {
            frame = 0;
            spill.clear();
            continue;
        }
        let prefix = if c.matches(&[0xf3]) {
            1
        } else if c.matches(&[0xf2]) {
            2
        } else if c.matches(&[0x66]) {
            3
        } else {
            0
        };
        c.expect(&[0x0f])?;
        let op = c.u8()?;
        let mr = c.u8()?;
        let d = u32::from((mr >> 3) & 7);
        let m = u32::from(mr & 7);
        if matches!(prefix, 0 | 3) && op == 0x28 && mr >= 0xc0 {
            v.put(d, v.get(m)?)?;
            continue;
        }
        let w = if matches!(prefix, 0 | 1) { 32 } else { 64 };
        if prefix == 0 && op == 0x57 && mr >= 0xc0 && m == d {
            // XORPS can clear either a single or a double register.
            v.put(d, "ZERO".into())?;
            continue;
        }
        v.width(w)?;
        let mut stack = None;
        let mem = if matches!(prefix, 1 | 2) && matches!(mr & 0xc7, 4 | 0x44) {
            c.expect(&[0x24])?;
            let offset = if mr & 64 != 0 { c.u8()? } else { 0 };
            let size = (w / 8) as u8;
            if offset % size != 0 || offset.checked_add(size)? > frame {
                return None;
            }
            if op == 0x11 {
                spill.insert(offset, v.get(d)?);
                continue;
            }
            stack = Some(spill.get(&offset)?.clone());
            None
        } else if mr & 0xc7 == 5 {
            let off = c.u32()? as i32;
            let p = base
                .checked_add(c.at as u64)?
                .checked_add_signed(off as i64)?;
            if matches!(prefix, 0 | 3) {
                im.constant(p.checked_add(8)?, 8)?;
            }
            Some(im.constant(p, (w / 8) as usize)?)
        } else if mr >= 0xc0 {
            None
        } else {
            return None;
        };
        if matches!(prefix, 0 | 3) {
            let sign = 1u64 << (w - 1);
            let old = v.get(d)?;
            let e = match (op, mem?) {
                (0x54, n) if n == sign - 1 => format!("{old}.abs()"),
                (0x57, n) if n == sign => format!("(-{old})"),
                _ => return None,
            };
            v.put(d, e)?;
            v.operations += 1;
            continue;
        }
        let rhs = if let Some(x) = stack {
            x
        } else if let Some(b) = mem {
            constant(w, b)
        } else {
            v.get(m)?
        };
        if op == 0x10 {
            v.put(d, rhs)?;
            continue;
        }
        let lhs = if op == 0x51 { String::new() } else { v.get(d)? };
        let e = match op {
            0x51 => format!("{rhs}.sqrt()"),
            0x58 => format!("({lhs} + {rhs})"),
            0x59 => format!("({lhs} * {rhs})"),
            0x5c => format!("({lhs} - {rhs})"),
            0x5e => format!("({lhs} / {rhs})"),
            _ => return None,
        };
        v.put(d, e)?;
        v.operations += 1;
    }
    c.finish()?;
    v.result()
}
// Two stack arguments and a single x87 operation returned via ST(0).
pub(super) fn x87(c: Code) -> Option<String> {
    let &[load, 0x44, 0x24, 4, math, mode, 0x24, disp, 0xc3] = c.bytes else {
        return None;
    };
    let t = match (load, math, disp) {
        (0xd9, 0xd8, 8) => "f32",
        (0xdd, 0xdc, 12) => "f64",
        _ => return None,
    };
    let e = match mode {
        0x44 => "x + y",
        0x4c => "x * y",
        0x64 => "x - y",
        0x6c => "y - x",
        0x74 => "x / y",
        0x7c => "y / x",
        _ => return None,
    };
    Some(scalar(&format!("x: {t}, y: {t}"), t, e))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn get(arch: &str, b: &[u8]) -> Option<String> {
        let bin =
            crate::machine::input(std::path::Path::new("x.raw"), Some(arch), 0, Some(b)).ok()?;
        let im = Image::new(&bin, abi(&bin)?);
        let f = bin.funcs.first()?;
        Some(infer(&im, f, &decode(&im, f).ok()?)?.signature)
    }
    #[test]
    fn scalar_paths() {
        let a = |ops: &[u32]| {
            get(
                "aarch64",
                &ops.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>(),
            )
        };
        assert!(
            a(&[0x1e2e1003, 0x1e232800, 0x1e210800, 0x7ea2d400, 0x1e21c000, 0xd65f03c0])
                .unwrap()
                .contains("(x + 1.0f32) * y")
        );
        assert!(a(&[0x1f010800, 0xd65f03c0])
            .unwrap()
            .contains("x.mul_add(y, z)"));
        assert!(a(&[0x1e210800, 0x1e612800, 0xd65f03c0]).is_none());
        assert!(a(&[0x1e220800, 0xd65f03c0]).is_none());
        assert!(a(&[0x1e210800, 0xd65f03c0, 0x1e210800]).is_none());
    }
    #[test]
    fn typed_constants() {
        assert!(get(
            "x86_64",
            &[0x0f, 0x57, 0xc9, 0xf2, 0x0f, 0x51, 0xc9, 0xf2, 0x0f, 0x58, 0xc1, 0xc3]
        )
        .unwrap()
        .contains("0.0f64.sqrt()"));
        let mut v = Values::default();
        v.width(32).unwrap();
        v.put(1, constant(32, (-1.0f32).to_bits() as u64)).unwrap();
        assert_eq!(v.get(1).unwrap(), "(-1.0f32)");
    }
    #[test]
    fn intel() {
        assert!(get("x86_64", &[0xf2, 15, 0x5e, 0xc1, 0xc3])
            .unwrap()
            .contains("x / y"));
        assert!(
            get("x86", &[0xd9, 0x44, 0x24, 4, 0xd8, 0x4c, 0x24, 8, 0xc3])
                .unwrap()
                .contains("x * y")
        );
        assert!(get("x86_64", &[0xf2, 15, 0x5e, 0xc1, 0xc3, 0xcc]).is_none());
    }
}

// Statically linked compiler-builtins FMA dispatch. Resolve the two local
// relocations, check the initializer's register spills and restores, follow
// both hardware targets and ensure the cache write updates the same slot.
// Unknown software paths and mismatched operand widths fail closed.
fn builtin_fma(im: &Image, addr: u64) -> Option<u32> {
    if im.b.raw || !im.unlinked.is_empty() {
        return None;
    }
    let wrapper = *im.relocations.get(&addr)?;
    let mut shim = Code {
        bytes: sse::executable(im, wrapper)?,
        at: 0,
    };
    shim.expect(&[0x55, 0x48, 0x89, 0xe5, 0x48, 0x8b, 0x05])?;
    let slot = sse::rip(&mut shim, wrapper)?;
    shim.expect(&[0xff, 0xd0, 0x5d, 0xc3])?;
    let base = *im.relocations.get(&slot)?;
    let mut code = Code {
        bytes: sse::executable(im, base)?,
        at: 0,
    };
    code.expect(&[0x8b, 5])?;
    let ready = sse::rip(&mut code, base)?;
    code.expect(&[
        0x85, 0xc0, 0x78, 0x3b, 0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec,
    ])?;
    let (w, prefix, unit, fma, fma4) = match code.u8()? {
        16 => (32, 0xf3, 4u8, 0x71, 0x6a),
        32 => (64, 0xf2, 8u8, 0xf1, 0x6b),
        _ => return None,
    };
    for reg in (0..3u8).rev() {
        code.expect(&[
            prefix,
            15,
            0x11,
            0x45 + 8 * reg,
            ((reg + 1) * unit).wrapping_neg(),
        ])?;
    }
    code.expect(&[0xe8])?;
    let detect = sse::rip(&mut code, base)?;
    if !sse::executable(im, detect)?
        .get(..32)?
        .windows(2)
        .any(|s| s == [15, 0xa2])
    {
        return None;
    }
    for reg in 0..3u8 {
        code.expect(&[
            prefix,
            15,
            0x10,
            0x45 + 8 * reg,
            ((reg + 1) * unit).wrapping_neg(),
        ])?;
    }
    code.expect(&[13, 0, 0, 0, 0x80, 0x89, 5])?;
    if ready != sse::rip(&mut code, base)? {
        return None;
    }
    code.expect(&[0x48, 0x83, 0xc4, unit * 4, 0x5d, 0x84, 0xc0, 0x48, 0x8d, 13])?;
    let fallback = sse::executable(im, sse::rip(&mut code, base)?)?;
    let start: &[u8] = if w == 32 {
        &[
            0xf3, 15, 0x5a, 0xd8, 15, 0x57, 0xc0, 0xf3, 15, 0x5a, 0xc1, 0xf2, 15, 0x59, 0xc3, 0xf3,
            15, 0x5a, 0xd2,
        ]
    } else {
        &[
            0x41, 0x57, 0x41, 0x56, 0x53, 0x66, 0x49, 15, 0x7e, 0xc0, 0x4c, 0x89, 0xc1, 0x48, 0xc1,
            0xe9, 0x34, 0x4c, 0x89, 0xc0, 0x81, 0xe1, 0xff, 7, 0, 0,
        ]
    };
    if !fallback.starts_with(start) {
        return None;
    }
    code.expect(&[0x48, 0x8d, 0x15])?;
    if !sse::executable(im, sse::rip(&mut code, base)?)?
        .starts_with(&[0xc4, 0xe3, 0xf9, fma4, 0xc2, 0x10, 0xc3])
    {
        return None;
    }
    code.expect(&[0x48, 0x0f, 0x49, 0xd1, 0xa8, 0x40, 0x48, 0x8d, 0x05])?;
    if !sse::executable(im, sse::rip(&mut code, base)?)?
        .starts_with(&[0xc4, 0xe2, fma, 0xa9, 0xc2, 0xc3])
    {
        return None;
    }
    code.expect(&[0x48, 15, 0x44, 0xc2, 0x48, 0x89, 5])?;
    if slot != sse::rip(&mut code, base)? {
        return None;
    }
    code.expect(&[0xff, 0xe0])?;
    Some(w)
}
