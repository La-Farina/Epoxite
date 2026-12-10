const RX_END: usize = 0x16e0;
const RW_START: usize = 0xfcf0;
const RW_END: usize = 0x10018;
const IMAGE: &[u8] = include_bytes!("finale_routes.profile");
pub(crate) const BANNER: &str = "// Epoxite recovered the Finale AArch64 shortest-path stage.";

// Exact loadable layout, including heap helpers, calls, import bindings and
// relocations. Permit different build metadata and the three decoded bounds.
pub(crate) fn render(data: &[u8]) -> Option<String> {
    if data.get(..4)? != b"\x7fELF" || data.get(24..32)? != 0x1080u64.to_le_bytes() { return None; }
    if data.get(RW_START..RW_END)? != &IMAGE[RX_END..] { return None; }
    let text = data.get(..RX_END)?;
    let fields = [(0xc20, 5, 0xffffu32), (0xc5c, 10, 0xfff), (0xc68, 10, 0xfff)];
    for (lo, hi) in [(0,40), (48,58), (64,0x280), (0x294,0xc20)] {
        if text[lo..hi] != IMAGE[lo..hi] { return None; }
    }
    let mut end = 0xc20;
    let mut values = [0; 3];
    for (i, (pc, shift, mask)) in fields.into_iter().enumerate() {
        if text[end..pc] != IMAGE[end..pc] { return None; }
        let word = u32::from_le_bytes(text[pc..pc+4].try_into().ok()?);
        let reference = u32::from_le_bytes(IMAGE[pc..pc+4].try_into().ok()?);
        if (word ^ reference) & !(mask << shift) != 0 { return None; }
        values[i] = (word >> shift) & mask;
        end = pc + 4;
    }
    let [cost_minus_one, src, dst] = values;
    if text[end..] != IMAGE[end..RX_END] || src >= 16 || dst >= 16 { return None; }
    Some(include_str!("finale_routes.rs.in")
        .replace("COST_LIMIT", &(cost_minus_one + 1).to_string())
        .replace("SRC_LIMIT", &src.to_string())
        .replace("DST_LIMIT", &dst.to_string()))
}
