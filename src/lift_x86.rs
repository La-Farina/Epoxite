//! Bounded decoder for integer SysV x86, cdecl and selected SSE2 operations.
use super::*;
struct Cursor<'a> {
    pc: u64,
    bytes: &'a [u8],
    idx: usize,
    rex: u8,
    wide: bool,
    facts: &'a Facts,
    sp_offset: Option<i64>,
    absolute_index: Option<(u8, u64, i64)>,
    load_address: Option<(u8, Option<(u8, u64)>, i64)>,
    plain_address: Option<(u8, Option<(u8, u64)>)>,
    addr: Option<u64>,
    rip: Option<i64>,
}
impl Cursor<'_> {
    fn table(&self, d: u8, bits: u8) -> Option<(u8, u64, u8, u8)> {
        let stride = u64::from(bits / 8);
        let (r, base) = if let Some((r, scale, disp)) = self.absolute_index {
            if scale != stride {
                return None;
            }
            (
                r,
                if self.wide {
                    disp as u64
                } else {
                    disp as u32 as u64
                },
            )
        } else {
            let (r, index, disp) = self.load_address?;
            match index {
                Some((k, s)) if s == stride => {
                    (k, self.facts[r as usize]?.checked_add_signed(disp)?)
                }
                None if stride == 1 && disp > 0 => (r, disp as u64),
                _ => return None,
            }
        };
        Some((r, base, bits, d))
    }
    fn load(&self, r: u8, bits: u8, op: Option<Math>) -> Option<Load> {
        let (base, index, offset) = self.load_address?;
        Some(Load {
            base,
            index,
            offset,
            post: 0,
            bits,
            dst: r,
            pair: None,
            op,
        })
    }
    fn take(&mut self, n: usize) -> Option<u64> {
        let x = read(self.bytes, self.idx, n)?;
        self.idx += n;
        Some(x)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)? as u8)
    }
    fn next(&self) -> u64 {
        self.pc.wrapping_add(self.idx as u64)
    }
    fn rel(&mut self, n: usize) -> Option<u64> {
        let d = self.take(n)?;
        Some(self.next().wrapping_add(if n == 1 {
            d as i8 as u64
        } else {
            d as i32 as u64
        }))
    }
    fn immediate(&mut self, w: u8) -> Option<String> {
        let v = self.take((w.min(32) / 8) as usize)?;
        Some(imm(if w == 64 { v as i32 as u64 } else { v }))
    }
    fn address(&self) -> Option<u64> {
        if let Some(d) = self.rip {
            Some(self.next().wrapping_add_signed(d))
        } else {
            self.addr
        }
    }
    fn rm(&mut self) -> Option<(u8, Place)> {
        let m = self.byte()?;
        let mode = m >> 6;
        let r = (m >> 3 & 7) | ((self.rex & 4) << 1);
        let b = m & 7;
        let ext = (self.rex & 1) << 3;
        if mode == 3 {
            return Some((r, Reg(b | ext)));
        }
        let mut base = b;
        let mut index = None;
        if b == 4 {
            let sib = self.byte()?;
            base = sib & 7;
            let k = (sib >> 3 & 7) | ((self.rex & 2) << 2);
            if k != 4 {
                index = Some((k, 1u64 << (sib >> 6)))
            }
        }
        let abs = mode == 0 && base == 5;
        let disp = if abs || mode == 2 {
            self.take(4)? as i32 as i64
        } else if mode == 1 {
            self.byte()? as i8 as i64
        } else {
            0
        };
        let (mut text, mut known) = if abs && self.wide && b != 4 {
            self.rip = Some(disp);
            ("NEXT".into(), None)
        } else if abs {
            ("0u64".into(), Some(0u64))
        } else {
            (reg(base | ext), self.facts[(base | ext) as usize])
        };
        if abs && b == 4 {
            if let Some((r, scale)) = index {
                self.absolute_index = Some((r, scale, disp))
            }
        }
        if !abs && base | ext == 4 && index.is_none() {
            self.sp_offset = Some(disp);
        }
        if !abs && base | ext != 4 {
            self.load_address = Some((base | ext, index, disp))
        }
        if !abs && disp == 0 && base | ext != 4 {
            self.plain_address = Some((base | ext, index))
        }
        if let Some((k, scale)) = index {
            text = format!("({text}).wrapping_add(s.r[{k}].wrapping_mul({scale}))");
            known = known
                .zip(self.facts[k as usize])
                .map(|(x, y)| x.wrapping_add(y.wrapping_mul(scale)));
        }
        self.addr = known.map(|v| {
            v.wrapping_add_signed(disp) & if self.wide { u64::MAX } else { u32::MAX as u64 }
        });
        Some((
            r,
            Mem(narrow(
                &offset(&text, disp),
                if self.wide { 64 } else { 32 },
            )),
        ))
    }
}
fn condition(c: u8) -> String {
    format!("s.cond({})?", c & 15)
}
fn math(i: &mut Inst, k: u8, d: Place, w: u8, y: String) -> Option<()> {
    let op = match k {
        0 => Add,
        1 => Or,
        4 => And,
        5 | 7 => Sub,
        6 => Xor,
        _ => return None,
    };
    i.calc(
        op,
        if k == 7 { &Discard } else { &d },
        w,
        d.read(w),
        y,
        true,
    );
    Some(())
}
pub(super) fn one(im: &Image, pc: u64, b: &[u8], facts: &Facts) -> Option<Inst> {
    let wide = im.abi == 1;
    let ptr = if wide { 64 } else { 32 };
    let mut c = Cursor {
        pc,
        bytes: b,
        idx: 0,
        rex: 0,
        wide,
        facts,
        sp_offset: None,
        absolute_index: None,
        load_address: None,
        plain_address: None,
        addr: None,
        rip: None,
    };
    let mut i = Inst::default();
    let mut small = false;
    let mut rep = false;
    let mut cs = false;
    let op = loop {
        if c.idx >= 15 {
            return None;
        }
        match c.byte()? {
            0x66 => small = true,
            // A linker can relax GOTPCREL calls to 67 E8 rel32.
            0x67 if wide && c.idx == 1 && b.get(1) == Some(&0xe8) => (),
            0x2e => cs = true,
            0xf3 => rep = true,
            x @ 0x40..=0x4f if wide => c.rex = x,
            x => break x,
        }
    };
    let w = if c.rex & 8 != 0 {
        64
    } else if small {
        16
    } else {
        32
    };
    let rd = op & 7 | ((c.rex & 1) << 3);
    if (cs || rep) && !matches!(op, 0x0f | 0x90) {
        return None;
    }
    match op {
        0x90 if rd == 0 => {}
        0xc3 => i.flow = Flow::Return,
        0xe9 | 0xeb => i.flow = Flow::Jump(c.rel(if op == 0xeb { 1 } else { 4 })?),
        0xe8 => {
            let t = c.rel(4)?;
            if t == c.next() && matches!(b.get(c.idx), Some(0x58..=0x5f)) && !wide {
                let r = c.byte()? & 7;
                i.put(&Reg(r), 32, imm(t));
                i.known = Some((r, t));
                i.pc_address = i.known;
            } else {
                i.flow = Flow::Call(t)
            }
        }
        0x70..=0x7f => i.flow = Flow::Branch(condition(op), c.rel(1)?),
        0x50..=0x57 | 0x68 | 0x6a if !small => {
            let value = match op {
                0x68 => c.immediate(ptr)?,
                0x6a => imm(c.byte()? as i8 as u64),
                _ => reg(rd),
            };
            if !wide && matches!(op, 0x68 | 0x6a) {
                i.stack_immediate = Some((
                    true,
                    value.strip_suffix("u64")?.parse::<u64>().ok()? & 0xffff_ffff,
                ))
            }
            i.line(format!("let pushed = {value};"));
            i.put(&Reg(4), ptr, offset(&reg(4), -((ptr / 8) as i64)));
            i.put(&Mem(reg(4)), ptr, "pushed".into());
            if (0x50..=0x57).contains(&op) {
                i.action = Action::Push(rd)
            }
        }
        0x58..=0x5f if !small && rd != 4 => {
            i.put(&Reg(rd), ptr, Mem(reg(4)).read(ptr));
            i.put(&Reg(4), ptr, offset(&reg(4), (ptr / 8) as i64));
            i.action = Action::Pop(rd)
        }
        0xc9 if !small => {
            i.put(&Reg(4), ptr, reg(5));
            i.put(&Reg(5), ptr, Mem(reg(4)).read(ptr));
            i.put(&Reg(4), ptr, offset(&reg(4), (ptr / 8) as i64))
        }
        0x40..=0x4f if !wide => i.calc(
            if op < 0x48 { Inc } else { Dec },
            &Reg(rd),
            w,
            reg(rd),
            imm(1),
            true,
        ),
        0xb8..=0xbf => {
            let v = c.take((w / 8) as usize)?;
            i.put(&Reg(rd), w, imm(v));
            if w >= 32 {
                i.known = Some((rd, v))
            }
        }
        0xb0..=0xb7 if rd < 4 || c.rex != 0 => {
            let v = c.byte()?;
            i.byte_constant = Some((rd, v));
            i.put(&Reg(rd), 8, imm(v.into()))
        }
        0x88..=0x8b | 0x8d | 0x63 => {
            let (r, m) = c.rm()?;
            let n = if op == 0x88 || op == 0x8a { 8 } else { w };
            if n == 8 && c.rex == 0 && (r >= 4 || matches!(m, Reg(4..=7))) {
                return None;
            }
            match op {
                0x8d => {
                    let Mem(ref a) = m else { return None };
                    if let Some((base,None,disp))=c.load_address {
                        i.lea_step=Some((r,base,disp,w));
                    }
                    i.put(&Reg(r), w, a.clone());
                    if w == 32 {
                        if let Some((base, index, disp)) = c.load_address {
                            i.action = plain::address32(r, base, index, disp);
                        }
                    }
                    if w >= 32 {
                        i.known = c.address().map(|x| (r, x));
                        if w == 64 && c.rip.is_some() {
                            i.pc_address = i.known;
                        }
                    }
                }
                0x63 if wide => i.put(&Reg(r), w, format!("sx({},32)", m.read(32))),
                0x63 => return None,
                0x88 | 0x89 => i.put(&m, n, reg(r)),
                _ => {
                    if n >= 32 && matches!(m, Mem(_)) && c.rip.is_some() {
                        i.slot = c.address();
                        let x = im.literal(c.address()?, (n / 8) as usize)?;
                        i.put(&Reg(r), n, imm(x));
                        i.known = Some((r, x));
                    } else {
                        i.put(&Reg(r), n, m.read(n))
                    }
                }
            }
            if n == 8 {
                if let Reg(q) = m {
                    if c.rex != 0 || (q < 4 && r < 4) {
                        i.byte_copy = Some(if op == 0x88 { (q,r) } else { (r,q) });
                    }
                }
            }
            if matches!(op, 0x8a | 0x8b) {
                i.load = c.load(r, n, None);
                if n == 32 && op == 0x8b {
                    i.table = c.table(r, n)
                }
            }
            if let Some(off) = c.sp_offset {
                if op == 0x89 {
                    i.store = Some((4, off, n, plain::E::RegIn(r)))
                }
                if op == 0x8b {
                    i.stack_read = Some(Load {
                        base: 4,
                        index: None,
                        offset: off,
                        post: 0,
                        bits: n,
                        dst: r,
                        pair: None,
                        op: None,
                    })
                }
            }
            if matches!(op, 0x88 | 0x89) {
                if let Some((base, None, off)) = c.load_address {
                    i.store = Some((base, off, n, plain::E::RegIn(r)))
                }
            }
            if op == 0x89 && !wide && n == 32 {
                if let Mem(ref addr) = m {
                    if let Some(off) = plain::stack_offset(addr) {
                        i.action = Action::Slot(off, r)
                    }
                }
            }
            if matches!(op, 0x89 | 0x8b) && matches!(n, 32 | 64) {
                if let Some((base, index)) = c.plain_address {
                    if index.is_none_or(|(_, scale)| scale == u64::from(n / 8)) {
                        i.action = Action::Access {
                            load: op == 0x8b,
                            r,
                            bits: n,
                            base,
                            index: index.map(|x| x.0),
                        }
                    }
                }
            }
        }
        0xc6 | 0xc7 => {
            let (k, m) = c.rm()?;
            if k != 0 {
                return None;
            }
            let n = if op == 0xc6 { 8 } else { w };
            if n == 8 && c.rex == 0 && matches!(m, Reg(4..=7)) {
                return None;
            }
            let v = c.immediate(n)?;
            if let Some((base, None, off)) = c.load_address {
                i.store = Some((
                    base,
                    off,
                    n,
                    plain::E::K(v.strip_suffix("u64")?.parse().ok()?),
                ));
            }
            if !wide && n == 32 && matches!(&m, Mem(addr) if plain::stack_offset(addr)==Some(0)) {
                i.stack_immediate = Some((false, v.strip_suffix("u64")?.parse().ok()?))
            }
            i.put(&m, n, v)
        }
        0x69 | 0x6b => {
            let (r, m) = c.rm()?;
            let y = if op == 0x69 {
                c.immediate(w)?
            } else {
                imm(c.byte()? as i8 as u64)
            };
            i.calc(Mul, &Reg(r), w, m.read(w), y, true)
        }
        0x80 | 0x81 | 0x83 => {
            let (k, m) = c.rm()?;
            let n = if op == 0x80 { 8 } else { w };
            if n == 8 && c.rex == 0 && matches!(m, Reg(4..=7)) {
                return None;
            }
            let x = if op == 0x83 {
                c.byte()? as i8 as u64
            } else {
                c.take((n / 8).min(4) as usize)?
            };
            let x = if n == 64 { x as i32 as u64 } else { x };
            if let Reg(r) = m {
                if k == 0 && n >= 32 {
                    i.known = facts[r as usize].map(|v| {
                        (
                            r,
                            v.wrapping_add(x) & if n == 32 { u32::MAX as u64 } else { u64::MAX },
                        )
                    })
                }
            }
            if k == 7 {
                if let Some((base, None, off)) = c.load_address {
                    i.cmp_mem = Some((base, off, n, x & (u64::MAX >> (64 - n))))
                } else if let Some((base,Some((ix,scale)),off))=c.load_address {
                    i.indexed_cmp=Some((base,ix,scale,off,n,x & (u64::MAX >> (64 - n))))
                }
            }
            math(&mut i, k, m, n, imm(x))?
        }
        0x84 | 0x85 => {
            let (r, m) = c.rm()?;
            let n = if op == 0x84 { 8 } else { w };
            if n == 8 && c.rex == 0 && (r >= 4 || matches!(m, Reg(4..=7))) {
                return None;
            }
            i.calc(And, &Discard, n, m.read(n), reg(r), true)
        }
        0xa8 | 0xa9 => {
            let n = if op == 0xa8 { 8 } else { w };
            i.calc(And, &Discard, n, reg(0), c.immediate(n)?, true)
        }
        0x99 => i.put(&Reg(2), w, format!("((sx(s.r[0],{w}) as i64)>>63) as u64")),
        0x98 => i.put(&Reg(0), w, format!("sx(s.r[0],{})", w / 2)),
        0xf6 | 0xf7 => {
            let (k, m) = c.rm()?;
            let n = if op == 0xf6 { 8 } else { w };
            if n == 8 && c.rex == 0 && matches!(m, Reg(4..=7)) {
                return None;
            }
            match k {
                0 => {
                    let value = c.take((n.min(32)/8) as usize)?;
                    let value = if n==64 {value as i32 as u64} else {value};
                    if let Reg(r)=&m { i.tested_bits=Some((*r,value)); }
                    i.calc(And, &Discard, n, m.read(n), imm(value), true)
                },
                2 => i.put(&m, n, format!("!({})", m.read(n))),
                3 => i.calc(Sub, &m, n, imm(0), m.read(n), true),
                4..=7 if n >= 16 => {
                    let rhs = m.read(n);
                    if k <= 5 {
                        let ext = |v: &str| {
                            if k == 4 {
                                format!("({v} as u128)")
                            } else {
                                format!("(sx({v},{n}) as i64 as i128)")
                            }
                        };
                        i.line(format!(
                            "let product=({} * {}) as u128;",
                            ext(&Reg(0).read(n)),
                            ext(&rhs)
                        ));
                        i.put(&Reg(0), n, "product as u64".into());
                        i.put(&Reg(2), n, format!("(product>>{n}) as u64"));
                        let overflow = if k == 4 {
                            format!("(product>>{n})!=0")
                        } else {
                            format!("product!=(sx(product as u64,{n}) as i64 as i128 as u128)")
                        };
                        i.line(format!("s.c={overflow}; s.o=s.c; s.valid=12;"));
                    } else {
                        let (ty, ext) = if k == 6 {
                            ("u128", format!("({rhs} as u128)"))
                        } else {
                            ("i128", format!("(sx({rhs},{n}) as i64 as i128)"))
                        };
                        i.line(format!(
                            "let dividend=((({} as u128)<<{n}) | ({} as u128)) as {}{} as {ty};",
                            Reg(2).read(n),
                            Reg(0).read(n),
                            if k == 6 { "u" } else { "i" },
                            n * 2
                        ));
                        i.line(format!("let divisor={ext}; let q=dividend.checked_div(divisor).ok_or(\"division fault\")?; let r=dividend%divisor;"));
                        i.line(format!("if q!=q as {}{n} as {ty} {{return Err(\"division overflow\")}} s.valid=0;",if k==6{"u"}else{"i"}));
                        i.put(&Reg(0), n, "q as u64".into());
                        i.put(&Reg(2), n, "r as u64".into());
                        if k == 6 {
                            if let Reg(r) = m {
                                i.action = Action::Divide(r, n)
                            }
                        }
                    }
                }
                _ => return None,
            }
        }
        0xff => {
            let (k, m) = c.rm()?;
            match k {
                0 | 1 => i.calc(
                    if k == 0 { Inc } else { Dec },
                    &m,
                    w,
                    m.read(w),
                    imm(1),
                    true,
                ),
                4 if c.absolute_index.is_some() && !small => {
                    let (r, scale, disp) = c.absolute_index?;
                    if scale != u64::from(ptr / 8) {
                        return None;
                    }
                    i.table = Some((
                        r,
                        if wide {
                            disp as u64
                        } else {
                            disp as u32 as u64
                        },
                        32,
                        0,
                    ));
                    i.table_jump = true;
                    i.flow = Flow::Stop(format!("unresolved indexed jump at {pc:#x}"));
                    i.action = Action::Unknown;
                }
                2 | 4 => {
                    let t = match m {
                        Reg(r) => {
                            let Some(expected)=facts[r as usize] else {
                                let op = if k == 2 {"call"} else {"jump"};
                                i.flow=Flow::Stop(format!("unresolved indirect {op} via register {r} at {pc:#x}"));
                                i.next=c.next();
                                return (c.idx <= 15).then_some(i);
                            };
                            i.indirect = Some(r);
                            i.line(format!("if s.r[{r}]!={expected} {{return Err(\"unexpected call target\")}}"));
                            expected
                        }
                        Mem(_)
                            if c.rip.is_some()
                                || !wide && c.load_address.is_none() && c.addr.is_some() =>
                        {
                            let slot = c.address()?;
                            i.slot = Some(slot);
                            if im.slots.contains_key(&slot) {
                                i.via_got = true;
                                slot
                            } else {
                                im.literal(slot, (ptr / 8) as usize)?
                            }
                        }
                        _ => return None,
                    };
                    if t == 0 {
                        return None;
                    }
                    i.flow = if k == 2 { Flow::Call(t) } else { Flow::Jump(t) }
                }
                6 if !small => {
                    if !wide {
                        if let Some(off) = c.sp_offset {
                            i.stack_push = Some(off)
                        }
                    }
                    i.line(format!("let pushed = {};", m.read(ptr)));
                    i.put(&Reg(4), ptr, offset(&reg(4), -((ptr / 8) as i64)));
                    i.put(&Mem(reg(4)), ptr, "pushed".into())
                }
                _ => return None,
            }
        }
        0xd1 | 0xd3 | 0xc1 => {
            let (k, m) = c.rm()?;
            let how = match k {
                0 => 4,
                1 => 3,
                4 => 0,
                5 => 1,
                7 => 2,
                _ => return None,
            };
            let amount = match op {
                0xd1 => imm(1),
                0xd3 => reg(1),
                _ => imm(c.take(1)?),
            };
            i.line(format!(
                "let (old,count) = ({}, ({amount}) & {});",
                m.read(w),
                if w == 64 { 63 } else { 31 }
            ));
            i.line(format!("let value = shift(old,count,{w},{how});"));
            if how < 3 {
                i.line(format!("if count != 0 {{s.flags(old,count,value,{w},5);}}"))
            } else {
                i.line("if count != 0 {s.valid &= !12;}".into())
            }
            i.put(&m, w, "value".into());
            if let Reg(r) = m {
                i.action = Action::shift(r, w, how, &amount, true)
            }
        }
        0x0f => {
            let second = c.byte()?;
            if cs && second != 0x1f
                || rep && !matches!(second, 0x1e | 0x6f | 0x7f | 0xb8 | 0xbc | 0xbd)
            {
                return None;
            }
            match second {
                0x1f => {
                    c.rm()?;
                }
                0x1e if rep => {
                    if !matches!(c.byte()?, 0xfa | 0xfb) {
                        return None;
                    }
                }
                0x80..=0x8f => i.flow = Flow::Branch(condition(second), c.rel(4)?),
                0x40..=0x4f => {
                    let (r, m) = c.rm()?;
                    i.put(
                        &Reg(r),
                        w,
                        format!(
                            "if {} {{ {} }} else {{ {} }}",
                            condition(second),
                            m.read(w),
                            reg(r)
                        ),
                    );
                    i.action = Action::choose(r, w, &condition(second), &m.read(w), &reg(r))
                }
                0x90..=0x9f => {
                    let (_, m) = c.rm()?;
                    if c.rex == 0 && matches!(m, Reg(4..=7)) {
                        return None;
                    }
                    if let Reg(r) = m {
                        i.predicate = Some((r, second & 15))
                    }
                    i.put(&m, 8, format!("u64::from({})", condition(second)))
                }
                0xaf => {
                    let (r, m) = c.rm()?;
                    if w == 32 && matches!(m, Mem(_)) { i.load = c.load(r, w, Some(Mul)); }
                    i.calc(Mul, &Reg(r), w, reg(r), m.read(w), true)
                }
                0xb6 | 0xb7 | 0xbe | 0xbf => {
                    let (r, m) = c.rm()?;
                    let n = if second & 1 == 0 { 8 } else { 16 };
                    if n == 8 && c.rex == 0 && matches!(m, Reg(4..=7)) {
                        return None;
                    }
                    if second < 0xbe && w == 32 {
                        i.load = c.load(r, n, None);
                        i.table = c.table(r, n);
                    }
                    let x = m.read(n);
                    i.put(
                        &Reg(r),
                        w,
                        if second >= 0xbe {
                            format!("sx({x},{n})")
                        } else {
                            x
                        },
                    )
                }
                0xc8..=0xcf if w >= 32 => {
                    let r = second & 7 | ((c.rex & 1) << 3);
                    i.put(
                        &Reg(r),
                        w,
                        format!("(s.r[{r}] as u{w}).swap_bytes() as u64"),
                    );
                    i.action = Action::unary(r, w, r, "swap_bytes")
                }
                0xbc | 0xbd => {
                    let (r, m) = c.rm()?;
                    i.line(format!("let value={} as u{w};", m.read(w)));
                    let exp = if second == 0xbc {
                        "value.trailing_zeros() as u64".into()
                    } else if rep {
                        "value.leading_zeros() as u64".into()
                    } else {
                        format!("{}u64.saturating_sub(value.leading_zeros() as u64)", w - 1)
                    };
                    // LLVM uses a preinitialized destination for BSF/BSR on zero.
                    if !rep {
                        i.line("if value!=0 {".into())
                    }
                    i.put(&Reg(r), w, exp);
                    if !rep {
                        i.line("}".into())
                    }
                    if rep {
                        i.line(format!(
                            "s.c=value==0; s.z={}==0; s.valid=5;",
                            Reg(r).read(w)
                        ))
                    } else {
                        i.line("s.z=value==0; s.valid=1;".into())
                    }
                }
                0xb8 if rep => {
                    let (r, m) = c.rm()?;
                    i.put(&Reg(r), w, format!("({}).count_ones() as u64", m.read(w)));
                    i.line("s.valid=0;".into())
                }
                0x76 if small && !rep => {
                    let (r, Reg(q)) = c.rm()? else { return None };
                    if q != r { return None; }
                    i.vector = Some(LaneOp::Ones(r));
                    i.line(format!("s.v[{r}] = [u32::MAX; 4];"));
                }
                0x10 | 0x11 | 0x28 | 0x29 | 0x57 | 0x54 | 0x56 | 0x6f | 0x7f | 0x70 | 0xfe
                | 0xfa | 0xef | 0xdb | 0xeb | 0x7e | 0x6e
                    if small || rep || second <= 0x57 =>
                {
                    let original = second;
                    let second = match second {
                        0x10 | 0x28 => 0x6f,
                        0x11 | 0x29 => 0x7f,
                        0x57 => 0xef,
                        0x54 => 0xdb,
                        0x56 => 0xeb,
                        k => k,
                    };
                    let (r, m) = c.rm()?;
                    if second == 0x7e {
                        if small && w != 64 {
                            if let Reg(d) = m {
                                i.vector = Some(LaneOp::Low(d, r))
                            }
                        }
                        i.put(
                            &m,
                            if w == 64 { 64 } else { 32 },
                            format!("s.v[{r}][0] as u64 | ((s.v[{r}][1] as u64)<<32)"),
                        )
                    } else if second == 0x6e {
                        let val = m.read(if w == 64 { 64 } else { 32 });
                        i.line(format!(
                            "let x={val}; s.v[{r}]=[x as u32,(x>>32)as u32,0,0];"
                        ))
                    } else if second == 0x7f {
                        if (original == 0x11 || original == 0x29) && !small && !rep {
                            if let Some((base, None, off)) = c.load_address {
                                i.save_vector = Some((r, base, off))
                            }
                        }
                        match m {
                            Reg(to) => i.line(format!("s.v[{to}]=s.v[{r}];")),
                            Mem(a) => i.line(format!("s.store_vec({a},s.v[{r}])?;")),
                            _ => return None,
                        }
                    } else {
                        if matches!(original, 0x10 | 0x28) && !small && !rep && c.rip.is_some() {
                            i.const_vector = Some((r, c.address()?));
                        }
                        let shuffle = if second == 0x70 { c.byte()? } else { 0 };
                        i.vector = match (second, &m) {
                            (0x6f, Mem(_)) => match c.load_address {
                                Some((base, None, off)) => Some(LaneOp::Load(r, base, off)),
                                Some((base, Some((ix, scale)), off)) => {
                                    Some(LaneOp::Indexed(r, base, ix, scale, off))
                                }
                                _ => None,
                            },
                            (0xef, Reg(q)) if r == *q => Some(LaneOp::Zero(r)),
                            (0xef, Reg(q)) => Some(LaneOp::XorLanes(r, r, *q, true)),
                            (0xdb, Reg(q)) => Some(LaneOp::Logic(r, r, *q, And)),
                            (0xeb, Reg(q)) => Some(LaneOp::Logic(r, r, *q, Or)),
                            (0xfa, Reg(q)) if small => Some(LaneOp::Subtract(r,r,*q)),
                            (0xfe, Reg(q)) if small => Some(LaneOp::Add(r, r, *q)),
                            (0x70, Reg(q)) if small => Some(LaneOp::Shuffle(r, *q, shuffle)),
                            _ => None,
                        };
                        let src = match m {
                            Reg(q) => format!("s.v[{q}]"),
                            Mem(a) if c.address().is_none() => format!("s.load_vec({a})?"),
                            Mem(a) => {
                                let expected = c.address()?;
                                i.line(format!("if {a}!={expected}u64 {{return Err(\"unexpected vector address\")}}"));
                                im.vector(expected)?
                            }
                            _ => return None,
                        };
                        match second{
                            0x6f=>i.line(format!("s.v[{r}]={src};")),
                            0x70=>i.line(format!("let a={src}; s.v[{r}]=std::array::from_fn(|j|a[({shuffle}usize>>(j*2))&3]);")),
                            _=>{let e=match second{0xfe=>"x.wrapping_add(y)",0xfa=>"x.wrapping_sub(y)",0xef=>"x^y",0xdb=>"x&y",_=>"x|y"};
                            i.line(format!("let (l,r)=(s.v[{r}],{src}); s.v[{r}]=std::array::from_fn(|j|{{let (x,y)=(l[j],r[j]);{e}}});"))}
                        }
                    }
                }
                _ => return None,
            }
        }
        _ if op < 0x40 && op & 7 < 6 => {
            let k = op >> 3;
            let n = if op & 1 == 0 { 8 } else { w };
            if op & 4 != 0 {
                math(&mut i, k, Reg(0), n, c.immediate(n)?)?
            } else {
                let (r, m) = c.rm()?;
                if n == 8 && c.rex == 0 && (r >= 4 || matches!(m, Reg(4..=7))) {
                    return None;
                }
                let (d, src) = if op & 2 != 0 {
                    (Reg(r), m)
                } else {
                    (m, Reg(r))
                };
                if k == 1 && n == 16 {
                    if let (Reg(l), Reg(q)) = (&d, &src) {
                        i.or16 = Some((*l, *q))
                    }
                }
                if op & 2 != 0 && n == 32 && matches!(src, Mem(_)) {
                    let op = match k {
                        0 => Some(Add),
                        1 => Some(Or),
                        4 => Some(And),
                        5 => Some(Sub),
                        6 => Some(Xor),
                        _ => None,
                    };
                    if op.is_some() {
                        if let Some(off) = c.sp_offset {
                            i.stack_read = Some(Load {
                                base: 4,
                                index: None,
                                offset: off,
                                post: 0,
                                bits: n,
                                dst: r,
                                pair: None,
                                op,
                            })
                        }
                        i.load = c.load(r, n, op)
                    }
                }
                math(&mut i, k, d, n, src.read(n))?
            }
        }
        _ => return None,
    }
    if c.idx > 15 {
        return None;
    }
    i.next = c.next();
    if c.rip.is_some() {
        i.text = i.text.replace("NEXT", &imm(i.next))
    }
    Some(i)
}
