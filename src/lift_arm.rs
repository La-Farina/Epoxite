//! Little-endian AArch64 scalar and selected four-lane Advanced SIMD instructions.
use super::*;
fn zr(r: u8) -> Place {
    if r == 31 {
        Discard
    } else {
        Reg(r)
    }
}
fn cond(c: u32) -> String {
    let code = [4, 5, 3, 2, 8, 9, 0, 1, 7, 6, 13, 12, 15, 14, 0, 0][c as usize & 15];
    if c & 15 >= 14 {
        "true".into()
    } else {
        format!("s.cond({code})?")
    }
}
fn signed(x: u32, n: u32) -> i64 {
    ((x << (32 - n)) as i32 >> (32 - n)) as i64
}
fn shift(x: String, k: u32, n: u32, w: u8) -> Option<String> {
    if n >= w as u32 {
        return None;
    }
    Some(if n == 0 {
        x
    } else {
        format!("shift({x},{n},{w},{k})")
    })
}
fn vec_op(i: &mut Inst, d: u8, n: u8, m: u8, e: &str) {
    i.line(format!("let (l,r)=(s.v[{n}],s.v[{m}]); s.v[{d}]=std::array::from_fn(|j|{{let (x,y)=(l[j],r[j]);{e}}});"))
}
pub(super) fn one(im: &Image, pc: u64, b: &[u8], facts: &Facts) -> Option<Inst> {
    if pc & 3 != 0 {
        return None;
    }
    let t = read(b, 0, 4)? as u32;
    let d = (t & 31) as u8;
    let n = ((t >> 5) & 31) as u8;
    let m = ((t >> 16) & 31) as u8;
    let a = ((t >> 10) & 31) as u8;
    let w = if t >> 31 != 0 { 64u8 } else { 32u8 };
    let mut i = Inst {
        next: pc.checked_add(4)?,
        ..Inst::default()
    };
    let left = zr(n).read(w);
    let right = zr(m).read(w);
    let flag = t >> 29 & 1 != 0;
    let sub = t >> 30 & 1 != 0;
    let rel = |x: u32, k: u32| pc.wrapping_add_signed(4 * signed(x, k));
    if t == 0xd65f03c0 {
        i.flow = Flow::Return
    } else if matches!(t, 0xd503201f | 0xd503245f | 0xd503249f | 0xd50324df) {
    } else if t & 0x7c000000 == 0x14000000 {
        let target = rel(t, 26);
        i.flow = if t >> 31 != 0 {
            Flow::Call(target)
        } else {
            Flow::Jump(target)
        };
    } else if matches!(t & 0xfffffc1f, 0xd63f0000 | 0xd61f0000) {
        let Some(target) = facts[n as usize].filter(|&v| v != 0) else {
            let op = if t & 0x200000 != 0 { "blr" } else { "br" };
            i.flow = Flow::Stop(format!("unresolved indirect {op} x{n} at {pc:#x}"));
            return Some(i);
        };
        i.indirect = Some(n);
        i.line(format!(
            "if s.r[{n}]!={target} {{return Err(\"unexpected call target\")}}"
        ));
        i.flow = if t & 0x200000 != 0 {
            Flow::Call(target)
        } else {
            Flow::Jump(target)
        };
    } else if t & 0xff000010 == 0x54000000 {
        i.flow = Flow::Branch(cond(t), rel(t >> 5, 19))
    } else if t & 0x7e000000 == 0x34000000 {
        let op = if t >> 24 & 1 == 0 { "==" } else { "!=" };
        if d != 31 {
            i.action = Action::Zero(d, w, t >> 24 & 1 == 0);
        }
        i.flow = Flow::Branch(format!("{} {op} 0", zr(d).read(w)), rel(t >> 5, 19));
    } else if t & 0x7e000000 == 0x36000000 {
        let op = if t >> 24 & 1 == 0 { "==" } else { "!=" };
        let bit = (t >> 31) * 32 + ((t >> 19) & 31);
        i.flow = Flow::Branch(
            format!("({} & (1u64<<{bit})) {op} 0", zr(d).read(w)),
            rel(t >> 5, 14),
        );
    } else if t & 0x1f000000 == 0x10000000 {
        let delta = signed(((t >> 5 & 0x7ffff) << 2) | (t >> 29 & 3), 21);
        let addr = if w == 64 {
            (pc & !4095).wrapping_add_signed(delta * 4096)
        } else {
            pc.wrapping_add_signed(delta)
        };
        i.put(&zr(d), 64, imm(addr));
        if d != 31 {
            i.known = Some((d, addr))
        }
    } else if t & 0x1f800000 == 0x12800000 {
        let shift = (t >> 21 & 3) * 16;
        if shift >= w as u32 {
            return None;
        }
        let v = ((t >> 5 & 65535) as u64) << shift;
        let x = match t >> 29 & 3 {
            0 => imm(!v),
            2 => imm(v),
            3 => format!("({} & !({}u64)) | {v}u64", zr(d).read(w), 65535u64 << shift),
            _ => return None,
        };
        i.put(&zr(d), w, x);
        if d != 31 && t >> 29 & 3 == 3 {
            i.action = Action::field(d, w, shift, v)
        }
    } else if t & 0x1f800000 == 0x11000000 || t & 0x1f200000 == 0x0b000000 {
        let immediate = t >> 24 & 31 == 17;
        let k = t >> 22 & 3;
        let (x, y) = if immediate {
            let value = ((t >> 10 & 4095) as u64) << ((k & 1) * 12);
            if let Some(base) = facts[n as usize] {
                if w == 64 && d != 31 {
                    i.known = Some((
                        d,
                        if sub {
                            base.wrapping_sub(value)
                        } else {
                            base.wrapping_add(value)
                        },
                    ))
                }
            }
            (Reg(n).read(w), imm(value))
        } else {
            if k == 3 {
                return None;
            }
            (left, shift(right, k, t >> 10 & 63, w)?)
        };
        let dst = if immediate && !flag { Reg(d) } else { zr(d) };
        i.calc(if sub { Sub } else { Add }, &dst, w, x, y, flag);
        if flag && !sub {
            i.text.push_str("                s.c = !s.c;\n")
        }
    } else if t & 0x1f000000 == 0x0a000000 || t & 0x1f800000 == 0x12000000 {
        let k = t >> 29 & 3;
        let y = if t >> 24 & 31 == 10 {
            let text = shift(right, t >> 22 & 3, t >> 10 & 63, w)?;
            if t >> 21 & 1 == 1 {
                format!("!({text})")
            } else {
                text
            }
        } else {
            imm(crate::decompile_aarch64_ir::decode_mask(
                t >> 22 & 1,
                t >> 16 & 63,
                t >> 10 & 63,
                w,
            )?)
        };
        let dst = if t >> 24 & 31 == 18 && k != 3 {
            Reg(d)
        } else {
            zr(d)
        };
        i.calc([And, Or, Xor, And][k as usize], &dst, w, left, y, k == 3);
        if k == 3 {
            i.text.push_str("                s.c = true;\n")
        }
    } else if t & 0x1f800000 == 0x13000000 {
        if (t >> 22 & 1) != t >> 31 {
            return None;
        }
        let r = t >> 16 & 63;
        let s = t >> 10 & 63;
        if r >= w as u32 || s >= w as u32 {
            return None;
        }
        let (lsb, size, raw) = if s >= r {
            (0, s - r + 1, format!("({left}>>{r})"))
        } else {
            (w as u32 - r, s + 1, left)
        };
        let base = format!("({raw}& mask({size}))");
        let v = match t >> 29 & 3 {
            0 => format!("sx({base},{size}) << {lsb}"),
            1 => format!(
                "({} & !(mask({size})<<{lsb})) | ({base}<<{lsb})",
                zr(d).read(w)
            ),
            2 => format!("{base}<<{lsb}"),
            _ => return None,
        };
        i.put(&zr(d), w, v);
        if d != 31 && n != 31 && t >> 29 & 3 == 2 {
            if s + 1 == w as u32 {
                i.action = Action::bitshift(d, w, n, 1, r)
            } else if s + 1 == r {
                i.action = Action::bitshift(d, w, n, 0, w as u32 - r)
            }
        }
    } else if t & 0x3fe00410 == 0x3a400000 {
        if t & 0x7fe0_fc1f == 0x7a40_0000 && n != 31 && m != 31 {
            i.compare_if_equal = Some((n, m, w));
        }
        // Conditional compare either updates flags or selects a literal NZCV.
        let y = if t & 0x800 != 0 { imm(m as u64) } else { right };
        let method = if sub { "wrapping_sub" } else { "wrapping_add" };
        i.line(format!("if {} {{ let (a,b)=({left},{y}); s.flags(a,b,a.{method}(b),{w},{}); {} }} else {{ s.n={}; s.z={}; s.c={}; s.o={}; s.valid=15; }}",cond(t>>12),sub as u8,if sub{""}else{"s.c = !s.c;"},d&8!=0,d&4!=0,d&2==0,d&1!=0))
    } else if t & 0x7fff0000 == 0x5ac00000 {
        let op = t >> 10 & 63;
        let x = format!("({left} as u{w})");
        let v = match op {
            0 => format!("{x}.reverse_bits() as u64"),
            1 => format!("(({left} & 0x00ff00ff00ff00ff)<<8) | (({left} & 0xff00ff00ff00ff00)>>8)"),
            2 if w == 64 => format!("{x}.swap_bytes().rotate_left(32)"),
            2 | 3 if op == 2 || w == 64 => format!("{x}.swap_bytes() as u64"),
            4 => format!("{x}.leading_zeros() as u64"),
            5 => format!("({x}.leading_zeros().max({x}.leading_ones()) - 1) as u64"),
            _ => return None,
        };
        i.put(&zr(d), w, v);
        if d != 31 && n != 31 {
            match op {
                0 => i.action = Action::unary(d, w, n, "reverse_bits"),
                2 if w == 32 => i.action = Action::unary(d, w, n, "swap_bytes"),
                3 if w == 64 => i.action = Action::unary(d, w, n, "swap_bytes"),
                4 => i.action = Action::unary(d, w, n, "leading_zeros"),
                _ => {}
            }
        }
    } else if t & 0xff600000 == 0x9b200000 {
        let ext = |v: &str| {
            if t & 0x00800000 == 0 {
                format!("sx({v},32)")
            } else {
                narrow(v, 32)
            }
        };
        let product = format!("({}).wrapping_mul({})", ext(&left), ext(&right));
        i.calc(
            if t >> 15 & 1 == 0 { Add } else { Sub },
            &zr(d),
            64,
            zr(a).read(64),
            product,
            false,
        )
    } else if t & 0xff60fc00 == 0x9b407c00 {
        let ty = if t & 0x00800000 == 0 {
            "as i64 as i128"
        } else {
            "as u128"
        };
        i.put(
            &zr(d),
            64,
            format!("((({left} {ty})*({right} {ty}))>>64) as u64"),
        )
    } else if t & 0x3fe00000 == 0x1a800000 && t & 0x800 == 0 {
        let y = match (t >> 29 & 2) | (t >> 10 & 1) {
            0 => right,
            1 => format!("({right}).wrapping_add(1)"),
            2 => format!("!({right})"),
            _ => format!("({right}).wrapping_neg()"),
        };
        i.put(
            &zr(d),
            w,
            format!("if {} {{ {left} }} else {{ {y} }}", cond(t >> 12)),
        );
        if d != 31 {
            i.action = Action::choose(d, w, &cond(t >> 12), &left, &y);
            if m == 31 && (t >> 29 & 2) == 0 && (t >> 10 & 1) == 1 {
                i.action = Action::choose(d, w, &cond(t >> 12), &left, &imm(1));
            }
            if n == 31 && m == 31 && t >> 29 & 2 == 0 && t >> 10 & 1 == 1 && t >> 12 & 15 < 14 {
                i.predicate = plain::condition(&cond((t >> 12) ^ 1)).map(|k| (d, k));
            }
        }
    } else if t & 0x7fe00000 == 0x1b000000 {
        let mul = format!("({left}).wrapping_mul({right})");
        i.calc(
            if t >> 15 & 1 == 0 { Add } else { Sub },
            &zr(d),
            w,
            zr(a).read(w),
            mul,
            false,
        )
    } else if t & 0x7fe00000 == 0x1ac00000 {
        let v=match t>>10&63{
            2=>format!("({left}).checked_div({right}).unwrap_or(0)"),
            3=>format!("if {right}==0 {{0}}else{{(sx({left},{w})as i64).wrapping_div(sx({right},{w})as i64)as u64}}"),
            k@8..=11=>format!("shift({left},{right},{w},{})",k-8),
            _=>return None};
        i.put(&zr(d), w, v);
        if t >> 10 & 63 == 2 && d != 31 && m != 31 && n != 31 {
            i.action = Action::Quotient(d, w, n, m)
        }
    } else if t & 0x7fa00000 == 0x13800000 && n == m && t >> 22 & 1 == t >> 31 {
        i.put(&zr(d), w, shift(left, 3, t >> 10 & 63, w)?)
    } else if t & 0x3e000000 == 0x28000000 {
        let bits = match t >> 30 {
            0 => 32,
            2 => 64,
            _ => return None,
        };
        let step = bits / 8;
        let delta = signed(t >> 15, 7) * step;
        let mode = t >> 23 & 3;
        if mode == 0 || n != 31 && (n == d || n == a) && mode != 2 {
            return None;
        }
        let addr = offset(&reg(n), if mode == 1 { 0 } else { delta });
        i.line(format!("let addr={addr};"));
        for (r, off) in [(d, 0), (a, step)] {
            let place = Mem(offset("addr", off));
            if t >> 22 & 1 == 1 {
                i.put(&zr(r), bits as u8, place.read(bits as u8))
            } else {
                i.put(&place, bits as u8, zr(r).read(bits as u8))
            }
        }
        if mode != 2 {
            i.put(&Reg(n), 64, offset(&reg(n), delta))
        }
        if n != 31 && bits == 64 && mode == 2 && t >> 22 & 1 == 0 {
            i.pair_write = Some((n, delta, d, a))
        }
        if n != 31 && bits == 32 && mode == 2 && t >> 22 & 1 == 1 && d != a && d != 31 && a != 31 {
            i.load = Some(Load {
                base: n,
                index: None,
                offset: delta,
                post: 0,
                bits: 32,
                dst: d,
                pair: Some(a),
                op: None,
            });
        }
        if n == 31 && bits == 64 && d != a && d != 31 && a != 31 {
            i.action = Action::Save {
                load: t >> 22 & 1 == 1,
                offset: if mode == 1 { 0 } else { delta },
                adjust: if mode == 2 { 0 } else { delta },
                regs: vec![d, a],
            };
        }
    } else if t & 0x3e000000 == 0x38000000 {
        let bits = 8u8 << (t >> 30);
        let k = t >> 22 & 3;
        let mut delta = 0i64;
        let mut wb = false;
        let addr = if t >> 24 & 1 != 0 {
            offset(&reg(n), (t >> 10 & 4095) as i64 * (bits / 8) as i64)
        } else if t >> 21 & 1 != 0 {
            if t >> 10 & 3 != 2 {
                return None;
            }
            let x = match t >> 13 & 7 {
                2 => zr(m).read(32),
                3 | 7 => zr(m).read(64),
                6 => format!("sx({},32)", zr(m).read(32)),
                _ => return None,
            };
            format!(
                "s.r[{n}].wrapping_add(({x})<<{})",
                if t >> 12 & 1 != 0 { t >> 30 } else { 0 }
            )
        } else {
            delta = signed(t >> 12, 9);
            let mode = t >> 10 & 3;
            wb = mode == 1 || mode == 3;
            if mode == 2 || wb && n == d && n != 31 {
                return None;
            }
            offset(&reg(n), if mode == 1 { 0 } else { delta })
        };
        if k == 1 && bits == 64 && t & 0x01000000 != 0 && d != 31 {
            if let Some(base) = facts[n as usize] {
                let slot = base.wrapping_add((t >> 10 & 4095) as u64 * 8);
                i.slot = Some(slot);
                let target = im.literal(slot, 8)?;
                i.line(format!(
                    "if s.r[{n}]!={base} {{return Err(\"unexpected image address\")}}"
                ));
                i.put(&Reg(d), 64, imm(target));
                i.known = Some((d, target));
                return Some(i);
            }
        }
        if k == 1
            && t >> 24 & 1 == 0
            && t >> 21 & 1 == 1
            && t >> 13 & 7 == 2
            && (bits == 8 || t >> 12 & 1 == 1)
            && bits <= 32
            && n != 31
            && m != 31
            && d != 31
        {
            if let Some(base) = facts[n as usize] {
                i.table = Some((m, base, bits, d));
            }
        }
        let p = Mem(addr);
        match k {
            0 => i.put(&p, bits, zr(d).read(bits)),
            1 => i.put(&zr(d), if bits == 64 { 64 } else { 32 }, p.read(bits)),
            2 | 3 if bits < 64 => i.put(
                &zr(d),
                if k == 2 { 64 } else { 32 },
                format!("sx({},{bits})", p.read(bits)),
            ),
            _ => return None,
        }
        if !wb && k == 0 && t >> 24 & 1 == 1 {
            i.store = Some((
                n,
                (t >> 10 & 4095) as i64 * i64::from(bits / 8),
                bits,
                if d == 31 {
                    plain::E::K(0)
                } else {
                    plain::E::RegIn(d)
                },
            ));
        }
        if k == 1 && d != 31 {
            let mode = t >> 10 & 3;
            let position = if t >> 24 & 1 == 1 {
                Some((None, (t >> 10 & 4095) as i64 * i64::from(bits / 8), 0))
            } else if t >> 21 & 1 == 1 && t >> 13 & 7 == 3 && m != 31 {
                Some((
                    Some((
                        m,
                        if t >> 12 & 1 == 1 {
                            u64::from(bits / 8)
                        } else {
                            1
                        },
                    )),
                    0,
                    0,
                ))
            } else if t >> 21 & 1 == 0 && mode == 0 {
                Some((None, delta, 0))
            } else if t >> 21 & 1 == 0 && mode == 1 {
                Some((None, 0, delta))
            } else {
                None
            };
            if let Some((index, offset, post)) = position {
                i.load = Some(Load {
                    base: n,
                    index,
                    offset,
                    post,
                    bits,
                    dst: d,
                    pair: None,
                    op: None,
                });
            }
        }
        if !wb && k <= 1 && n != 31 && d != 31 {
            let index = if t >> 24 & 1 == 1 && t >> 10 & 4095 == 0 {
                Some(None)
            } else if t >> 24 & 1 == 0
                && t >> 21 & 1 == 1
                && t >> 13 & 7 == 3
                && (t >> 12 & 1 == 1 || bits == 8)
                && m != 31
            {
                Some(Some(m))
            } else {
                None
            };
            if let Some(index) = index {
                i.action = Action::Access {
                    load: k == 1,
                    r: d,
                    bits,
                    base: n,
                    index,
                }
            }
        }
        if wb {
            i.put(&Reg(n), 64, offset(&reg(n), delta))
        }
        if n == 31 && bits == 64 && d != 31 && k <= 1 && t >> 24 & 1 == 1 {
            i.action = Action::Save {
                load: k == 1,
                offset: (t >> 10 & 4095) as i64 * 8,
                adjust: 0,
                regs: vec![d],
            };
        }
    } else if matches!(t & 0xffc00000, 0xad400000 | 0xacc00000 | 0xadc00000) && d != a {
        // Paired 128-bit loads with signed offsets and optional writeback.
        let mode = t >> 23 & 3;
        let delta = signed(t >> 15, 7) * 16;
        let addr = offset(&reg(n), if mode == 1 { 0 } else { delta });
        i.vector = Some(LaneOp::Pair(
            d,
            a,
            n,
            if mode == 1 { 0 } else { delta },
            if mode != 2 { delta } else { 0 },
        ));
        i.line(format!("let base={addr}; s.v[{d}]=s.load_vec(base)?; s.v[{a}]=s.load_vec(base.wrapping_add(16))?;"));
        if mode != 2 {
            i.put(&Reg(n), 64, offset(&reg(n), delta))
        }
    } else if t & 0xffe00c00 == 0x3cc00400 {
        let delta = signed(t >> 12, 9);
        i.vector = Some(LaneOp::Advance(d, n, delta));
        i.line(format!("s.v[{d}]=s.load_vec(s.r[{n}])?;"));
        i.put(&Reg(n), 64, offset(&reg(n), delta))
    } else if t & 0xffc00000 == 0x3d800000 {
        i.save_vector = Some((d, n, ((t >> 10 & 4095) * 16) as i64));
        i.line(format!(
            "s.store_vec(s.r[{n}].wrapping_add({}),s.v[{d}])?;",
            (t >> 10 & 4095) * 16
        ))
    } else if t & 0xffc00000 == 0x3dc00000 && facts[n as usize].is_none() {
        i.vector = Some(LaneOp::Load(d, n, ((t >> 10 & 4095) * 16) as i64));
        i.line(format!(
            "s.v[{d}]=s.load_vec(s.r[{n}].wrapping_add({}))?;",
            (t >> 10 & 4095) * 16
        ))
    } else if t & 0xffc00000 == 0x3dc00000 {
        let address = facts[n as usize]?.wrapping_add((t >> 10 & 4095) as u64 * 16);
        i.const_vector = Some((d, address));
        let value = im.vector(address)?;
        i.line(format!(
            "if s.r[{n}]!={} {{return Err(\"unexpected constant base\")}}",
            facts[n as usize]?
        ));
        i.line(format!("s.v[{d}]={value};"))
    } else if matches!(t & 0xfffffc00, 0x1e270000 | 0x9e670000) {
        if w == 32 {
            i.vector = Some(LaneOp::FromWord(d, n))
        }
        i.line(format!(
            "let x={left}; s.v[{d}]=[x as u32,(x>>32)as u32,0,0];"
        ))
    } else if t & 0xbffffc00 == 0x0e205800 {
        if !sub {
            i.vector = Some(LaneOp::CountBytes(d, n))
        }
        let lanes = if sub { 4 } else { 2 };
        i.line(format!("let x=s.v[{n}]; s.v[{d}]=std::array::from_fn(|j| if j<{lanes} {{u32::from_le_bytes(x[j].to_le_bytes().map(|b|b.count_ones() as u8))}}else{{0}});"))
    } else if t & 0xbffffc00 == 0x0e31b800 {
        if !sub {
            i.vector = Some(LaneOp::SumBytes(d, n))
        }
        let lanes = if sub { 4 } else { 2 };
        i.line(format!("let v=s.v[{n}][..{lanes}].iter().flat_map(|x|x.to_le_bytes()).fold(0u8,u8::wrapping_add); s.v[{d}]=[v as u32,0,0,0];"))
    } else if t & 0xffe0fc00 == 0x4ea08400 {
        i.vector = Some(LaneOp::Add(d, n, m));
        vec_op(&mut i, d, n, m, "x.wrapping_add(y)")
    } else if t & 0xffe0fc00 == 0x6ea08400 {
        i.vector = Some(LaneOp::Subtract(d, n, m));
        vec_op(&mut i, d, n, m, "x.wrapping_sub(y)")
    } else if t & 0xfffffc00 == 0x6e205800 {
        i.vector = Some(LaneOp::Invert(d, n));
        i.line(format!("s.v[{d}]=s.v[{n}].map(|x| !x);"))
    } else if t & 0xffe0fc00 == 0x6e004000 && n == m {
        // EXT of a register with itself by 8 bytes swaps its 64-bit halves.
        i.vector = Some(LaneOp::Shuffle(d, n, 0x4e));
        i.line(format!("let v=s.v[{n}]; s.v[{d}]=[v[2],v[3],v[0],v[1]];"))
    } else if t & 0xfffffc00 == 0x5e180400 {
        i.vector = Some(LaneOp::HighPair(d, n));
        i.line(format!("s.v[{d}]=[s.v[{n}][2],s.v[{n}][3],0,0];"))
    } else if t & 0xfffffc00 == 0x9e660000 && d != 31 {
        i.vector = Some(LaneOp::ToPair(d, n));
        i.put(
            &Reg(d),
            64,
            format!("(s.v[{n}][0] as u64)|((s.v[{n}][1] as u64)<<32)"),
        )
    } else if t & 0xbfe0fc00 == 0x2e201c00 {
        i.vector = Some(LaneOp::XorLanes(d, n, m, sub));
        vec_op(&mut i, d, n, m, "x ^ y");
        if !sub {
            i.line(format!("s.v[{d}][2]=0;s.v[{d}][3]=0;"))
        }
    } else if matches!(t & 0xffe0fc00,0x0ea01c00 | 0x0e201c00) {
        let op=if t & 0x00800000 != 0 {Or} else {And};
        i.vector=Some(LaneOp::LogicPair(d,n,m,op));
        vec_op(&mut i,d,n,m,if op==Or {"x | y"} else {"x & y"});
        i.line(format!("s.v[{d}][2]=0;s.v[{d}][3]=0;"))
    } else if t & 0xffe0fc00 == 0x4ea01c00 {
        i.vector = Some(LaneOp::Logic(d, n, m, Or));
        vec_op(&mut i, d, n, m, "x | y")
    } else if t & 0xffe0fc00 == 0x4e201c00 {
        i.vector = Some(LaneOp::Logic(d, n, m, And));
        vec_op(&mut i, d, n, m, "x & y")
    } else if t & 0xfffffc00 == 0x4eb1b800 {
        i.vector = Some(LaneOp::Horizontal(d, n));
        i.line(format!(
            "s.v[{d}]=[s.v[{n}].iter().copied().fold(0u32,u32::wrapping_add),0,0,0];"
        ))
    } else if t & 0xfffffc00 == 0x1e260000 {
        i.vector = Some(LaneOp::Low(d, n));
        i.put(&zr(d), 32, format!("s.v[{n}][0] as u64"))
    } else if t & 0xfffffc00 == 0x4e040c00 {
        i.line(format!("s.v[{d}]=[{} as u32;4];", zr(n).read(32)))
    } else if t & 0xffe7fc00 == 0x4e041c00 {
        if (t >> 19 & 3) == 0 {
            i.vector = Some(LaneOp::Insert(d, n))
        }
        i.line(format!(
            "s.v[{d}][{}]={} as u32;",
            t >> 19 & 3,
            zr(n).read(32)
        ))
    } else if t & 0xffffffe0 == 0x6f07e7e0 {
        i.vector = Some(LaneOp::Ones(d));
        i.line(format!("s.v[{d}]=[u32::MAX;4];"))
    } else if t & 0xffffffe0 == 0x6f00e400 {
        i.vector = Some(LaneOp::Zero(d));
        i.line(format!("s.v[{d}]=[0;4];"))
    } else if t & 0xfff8fc00 == 0x4f000400 {
        i.line(format!(
            "s.v[{d}]=[{};4];",
            ((t >> 16 & 7) << 5) | (t >> 5 & 31)
        ))
    } else {
        return None;
    }
    Some(i)
}
