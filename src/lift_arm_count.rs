// Verify NEON byte-count loops by carrying source positions through
// each widening and mask. Every source byte must contribute exactly once.
use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Bytes(u8, u8),
    Flags(u8, u8),
    Bits(u8),
    Sum(u32),
    Needle,
    Ones,
}
use Lane::*;
fn combine(x: u32, y: u32) -> Option<u32> {
    (x & y == 0).then_some(x | y)
}
fn immediate(w: u32) -> u32 {
    ((w >> 5) & 31) | ((w >> 11) & 224)
}

fn block(ops: &[u32], reduce: &[u32], small: bool) -> Option<()> {
    let mut reg = [None; 32];
    let init: &[usize] = if small {
        &[0, 1, 3, 4]
    } else {
        &[0, 1, 2, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 22, 23, 24]
    };
    for &d in init {
        reg[d] = Some(Sum(0))
    }
    if small {
        reg[2] = Some(Needle);
        reg[5] = Some(Ones);
        reg[6] = Some(Bytes(0, 8))
    } else {
        reg[3] = Some(Needle);
        reg[25] = Some(Ones);
        reg[26] = Some(Bytes(0, 16));
        reg[27] = Some(Bytes(16, 16))
    }
    for &w in ops {
        let d = wreg(w, 0) as usize;
        let x = wreg(w, 5) as usize;
        let y = wreg(w, 16) as usize;
        if (11..=15).contains(&d) || matches!(reg[d], Some(Needle | Ones)) {
            return None;
        }
        let value = match w & 0xffe0fc00 {
            0x6e208c00 | 0x2e208c00 if reg[y] == Some(Needle) => {
                let Bytes(i, len) = reg[x]? else { return None };
                if len != if w & 0x40000000 != 0 { 16 } else { 8 } {
                    return None;
                }
                Flags(i, len)
            }
            0x2f00a400 | 0x6f00a400 | 0x2f20a400 | 0x6f20a400 => {
                let Flags(i, len) = reg[x]? else { return None };
                let size = (w >> 16) & 63;
                if !matches!(size, 8 | 16 | 32) {
                    return None;
                }
                let half = (64 / size) as u8;
                let top = w & 0x40000000 != 0;
                if len < half || (top && len != 2 * half) {
                    return None;
                }
                Flags(if top { i + half } else { i }, half)
            }
            0x4e201c00 if reg[y] == Some(Ones) => {
                let Flags(i, 2) = reg[x]? else { return None };
                Bits(i)
            }
            0x4ee08400 if x == d && reg[d] == Some(Sum(0)) => {
                let Bits(i) = reg[y]? else { return None };
                Sum(3u32.checked_shl(i.into())?)
            }
            _ => return None,
        };
        if init.contains(&d) && !matches!(value, Sum(_)) {
            return None;
        }
        reg[d] = Some(value)
    }
    for (j, &w) in reduce.iter().enumerate() {
        if j == 2 {
            if w != 0xeb09003f {
                return None;
            }
            continue;
        }
        if w & 0xffe0fc00 != 0x4ee08400 {
            return None;
        }
        let d = wreg(w, 0) as usize;
        if (8..=15).contains(&d) {
            return None;
        }
        let Sum(x) = reg[wreg(w, 5) as usize]? else {
            return None;
        };
        let Sum(y) = reg[wreg(w, 16) as usize]? else {
            return None;
        };
        reg[d] = Some(Sum(combine(x, y)?))
    }
    (reg[0] == Some(Sum(if small { 255 } else { u32::MAX }))).then_some(())
}
pub(super) fn count(a: &[u32]) -> Option<String> {
    // Check both loop headers, branch destinations, initial sums and final
    // scalar pass. The three comparison immediates must denote the same byte.
    if a.len() != 174
        || a[..17]
            != [
                0xb4000101, 0xfc1e0fea, 0x6d0123e9, 0xf100203f, 0x540000e2, 0xaa1f03e9, 0xaa1f03e8,
                0x1400009c, 0xaa1f03e8, 0x2a0803e0, 0xd65f03c0, 0xf100803f, 0x54000082, 0xaa1f03e9,
                0xaa1f03e8, 0x1400006e, 0x6f00e400,
            ]
        || a[17] & !0x703e0 != 0x4f00e403
        || a[128] & !0x703e0 != 0x0f00e402
    {
        return None;
    }
    let k = immediate(a[17]);
    if k != immediate(a[128]) || a[166] != 0x7100017f | (k << 10) {
        return None;
    }
    if a[18..42]
        != [
            0x52800028, 0x6f00e402, 0x6f00e407, 0x927d042a, 0x6f00e401, 0x6f00e412, 0x927be429,
            0x6f00e405, 0x6f00e406, 0x927be42b, 0x6f00e404, 0x6f00e416, 0x6f00e411, 0x6f00e410,
            0x6f00e417, 0x6f00e414, 0x6f00e415, 0x6f00e413, 0x6f00e418, 0x4e080d19, 0x91004008,
            0xad7fed1a, 0xf100816b, 0x91008108,
        ]
        || a[104] != 0x54fff7e1
        || a[121..128]
            != [
                0x5ef1b800, 0x9e660008, 0x540005e0, 0xb40004ea, 0x6f00e400, 0x6f00e401, 0xaa0903ea,
            ]
        || a[129..139]
            != [
                0x6f00e403, 0x927dec29, 0x6f00e404, 0x4e081d00, 0x52800028, 0x4e080d05, 0xcb090148,
                0x8b0a000a, 0xfc408546, 0xb1002108,
            ]
        || a[155] != 0x54fffdc1
        || a[160..166]
            != [
                0x5ef1b800, 0x9e660008, 0x54000100, 0xcb09002a, 0x8b090009, 0x3840152b,
            ]
        || a[167..]
            != [
                0x9a881508, 0xf100054a, 0x54ffff81, 0x6d4123e9, 0xfc4207ea, 0x2a0803e0, 0xd65f03c0,
            ]
    {
        return None;
    }
    block(&a[42..104], &a[105..121], false)?;
    block(&a[139..155], &a[156..160], true)?;
    Some(scalar(
        "data: &[u8]",
        "u32",
        format!("data.iter().filter(|&&byte| byte == {k}).count() as u32"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(name: &str) -> Vec<u32> {
        let row = include_str!("../examples/arm64-v12d.tsv")
            .lines()
            .find(|line| line.starts_with(&format!("{name}\t")))
            .unwrap();
        let data = crate::machine::parse(row.split_once('\t').unwrap().1, false).unwrap();
        data.chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect()
    }
    #[test]
    fn scalar_and_vector_needles_must_agree() {
        let mut w = words("tab_width");
        assert!(count(&w).unwrap().contains("== 9"));
        w[166] += 1 << 10;
        assert!(count(&w).is_none());
        w[17] += 1 << 5;
        assert!(count(&w).is_none());
        w[128] += 1 << 5;
        assert!(count(&w).unwrap().contains("== 10"));
    }
    #[test]
    fn lost_or_duplicate_lanes_fall_back() {
        let mut w = words("tab_width");
        w[44] ^= 1 << 30;
        assert!(count(&w).is_none());
        let mut w = words("byte_total");
        assert!(reductions::wide_bytes(&w).is_some());
        w[33] ^= 1 << 30;
        assert!(reductions::wide_bytes(&w).is_none());
    }
}
