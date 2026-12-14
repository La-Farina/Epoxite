//! ELF32 / ELF64 dynamic imports. Match the actual GOT address used by a stub, not
//! the ordinal of a relocation or an assumed PLT entry size.
use super::*;

impl<'a> Image<'a> {
    fn mapped(&self, addr: u64) -> Option<(&'a [u8], u32)> {
        self.ranges.iter().find_map(|&(base, data, flags)| {
            let at = usize::try_from(addr.checked_sub(base)?).ok()?;
            (at < data.len()).then(|| (&data[at..], flags))
        })
    }

    pub(super) fn readonly_string(&self, addr: u64) -> Option<&'a str> {
        let (bytes, flags) = self.mapped(addr)?;
        if flags & 6 != 4 {
            return None;
        }
        let n = bytes.iter().take(513).position(|&b| b == 0)?;
        std::str::from_utf8(&bytes[..n]).ok()
    }

    pub(super) fn imports(&self, dynseg: &[u8]) -> Option<BTreeMap<u64, String>> {
        let elf = &self.b.data;
        let small = self.abi == 2;
        let width = if small { 4 } else { 8 };
        let sym_size = if small { 16 } else { 24 };
        let rel_size = if small { 8 } else { 24 };
        if self.abi > 2
            || elf.get(4..6) != Some(&[if small { 1 } else { 2 }, 1])
            || !matches!(read(elf, 16, 2), Some(2 | 3))
            || read(elf, 18, 2)
                != Some(match self.abi {
                    0 => 183,
                    1 => 62,
                    _ => 3,
                })
            || self.ranges.len() > 64
        {
            return None;
        }
        let mut tags = BTreeMap::new();
        let mut end = false;
        for t in dynseg.chunks_exact(width * 2).take(4096) {
            let k = read(t, 0, width)?;
            if k == 0 {
                end = true;
                break;
            }
            if matches!(k, 2 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 17 | 18 | 19 | 20 | 23)
                && tags.insert(k, read(t, width, width)?).is_some()
            {
                return None;
            }
        }
        if !end || tags.get(&11) != Some(&(sym_size as u64)) {
            return None;
        }
        let slice = |k: u64| self.mapped(*tags.get(&k)?).map(|p| p.0);
        let len = |k: u64| usize::try_from(*tags.get(&k)?).ok();
        let syms = slice(6)?;
        let strings = slice(5)?.get(..len(10)?)?;
        let mut slots = BTreeMap::new();
        let tables = if small {
            [(23, 2, 20, 17), (17, 18, 19, 8)]
        } else {
            [(23, 2, 20, 7), (7, 8, 9, 24)]
        };
        for (addr, size, kind, expected) in tables {
            if !tags.contains_key(&addr) || tags.get(&kind) != Some(&expected) {
                continue;
            }
            let table = slice(addr)?.get(..len(size)?)?;
            if table.len() % rel_size != 0 || table.len() > rel_size * 100_000 {
                return None;
            }
            for rel in table.chunks_exact(rel_size) {
                let info = read(rel, width, width)?;
                let (idx, rel_type) = if small {
                    (info >> 8, (info & 255) as u32)
                } else {
                    (info >> 32, info as u32)
                };
                if !matches!((self.abi, rel_type), (0, 1025 | 1026) | (1 | 2, 6 | 7))
                    || (!small && read(rel, 16, 8)? != 0)
                {
                    continue;
                }
                let at = usize::try_from(idx).ok()?.checked_mul(sym_size)?;
                let sym = syms.get(at..)?.get(..sym_size)?;
                if read(sym, if small { 14 } else { 6 }, 2)? != 0
                    || !matches!(sym[if small { 12 } else { 4 }] & 15, 0 | 2)
                {
                    continue;
                }
                let tail = strings.get(read(sym, 0, 4)? as usize..)?;
                let Some(n) = tail.iter().take(256).position(|&c| c == 0) else {
                    continue;
                };
                if n == 0 || !tail[..n].iter().all(|c| c.is_ascii_graphic()) {
                    continue;
                }
                let name = std::str::from_utf8(&tail[..n]).ok()?;
                let slot = read(rel, 0, width)?;
                let Some((bytes, flags)) = self.mapped(slot) else {
                    continue;
                };
                if bytes.len() < width || flags & 3 != 2 || slot % width as u64 != 0 {
                    continue;
                }
                if slots.insert(slot, name.to_owned()).is_some() {
                    return None;
                }
            }
        }
        Some(slots)
    }

    pub(super) fn import_target(&self, pc: u64, ins: &Inst) -> Option<(&str, &'static str)> {
        if ins.via_got {
            return Some((self.slots.get(&pc)?.as_str(), "got"));
        }
        if self.slots.is_empty() {
            return None;
        }
        let (data, flags) = self.mapped(pc)?;
        if flags & 1 == 0 {
            return None;
        }
        let slot = if self.abi == 0 {
            arm_slot(pc, data)?
        } else if self.abi == 2 {
            let code = data.strip_prefix(&[0xf3, 0x0f, 0x1e, 0xfb]).unwrap_or(data);
            read(code.strip_prefix(&[0xff, 0x25])?, 0, 4)?
        } else {
            x86_slot(pc, data)?
        };
        Some((self.slots.get(&slot)?.as_str(), "plt"))
    }
}
fn arm_slot(pc: u64, code: &[u8]) -> Option<u64> {
    let word = |a| read(code, a, 4).map(|n| n as u32);
    let at = if word(0)? == 0xd503245f { 4 } else { 0 }; // optional BTI c
    let a = word(at)?;
    let l = word(at + 4)?;
    let add = word(at + 8)?;
    let jump = if word(at + 12)? == 0xd503219f {
        at + 16
    } else {
        at + 12
    }; // AUTIA1716
    if a & 0x9f00001f != 0x90000010
        || l & 0xffc003ff != 0xf9400211
        || add & 0xffc003ff != 0x91000210
        || word(jump)? != 0xd61f0220
    {
        return None;
    }
    let off = (l >> 10 & 4095) * 8;
    if off != (add >> 10 & 4095) {
        return None;
    }
    let pages = ((a >> 5 & 0x7ffff) << 2) | (a >> 29 & 3);
    let delta = ((pages << 11) as i32 >> 11) as i64;
    (pc.checked_add(at as u64)? & !4095)
        .checked_add_signed(delta * 4096)?
        .checked_add(off as u64)
}
fn x86_slot(pc: u64, code: &[u8]) -> Option<u64> {
    let mut at = if code.starts_with(&[0xf3, 0x0f, 0x1e, 0xfa]) {
        4
    } else {
        0
    };
    if code.get(at) == Some(&0xf2) {
        at += 1
    }
    if code.get(at..at + 2)? != [0xff, 0x25] {
        return None;
    }
    pc.checked_add((at + 6) as u64)?
        .checked_add_signed(read(code, at + 2, 4)? as i32 as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_got_target() {
        let mut bytes = [0x90000110u32, 0xf9427611, 0x9113a210, 0xd61f0220]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(arm_slot(0x103d0, &bytes), Some(0x304e8));
        bytes[9] ^= 4;
        assert_eq!(arm_slot(0x103d0, &bytes), None);
        assert_eq!(
            x86_slot(0x1030, &[0xff, 0x25, 0xca, 0x2f, 0, 0]),
            Some(0x4000)
        );
        assert_eq!(x86_slot(0x1030, &[0xff, 0x25, 0xca]), None);
    }
}
