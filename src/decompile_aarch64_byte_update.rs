// Complete compiler shape for the C debug byte updater. Match reachable effects,
// not the symbol or VA. Stack slots and hash immediates are recovered below.
const SHAPE: [u32; 67] = [
    0xd10083ff, 0xf90007e0, 0xb90007e1, 0xb94007e0, 0x53057c00, 0xb9001be0,
    0xf94007e0, 0xb9401be1, 0x91001021, 0xf8617800, 0x91000402, 0xf94007e0,
    0xb9401be1, 0x91001021, 0xf8217802, 0xf94007e0, 0xb9406400, 0xb94007e1,
    0x6b00003f, 0x540000e1, 0xf94007e0, 0xf9400c00, 0x91000401, 0xf94007e0,
    0xf9000c01, 0x14000009, 0xf94007e0, 0xf9400400, 0x91000401, 0xf94007e0,
    0xf9000401, 0xf94007e0, 0xd2800021, 0xf9000c01, 0xf94007e0, 0xf9400c01,
    0xf94007e0, 0xf9400800, 0xeb00003f, 0x540000a9, 0xf94007e0, 0xf9400c01,
    0xf94007e0, 0xf9000801, 0xf94007e0, 0xb94007e1, 0xb9006401, 0xf94007e0,
    0xf9400000, 0x91000401, 0xf94007e0, 0xf9000001, 0xf94007e0, 0xb9406000,
    0xb94007e1, 0x4a000020, 0xb9001fe0, 0xb9401fe0, 0x13806c01, 0x528f3720,
    0x72b3c6e0, 0x0b000021, 0xf94007e0, 0xb9006001, 0xd503201f, 0x910083ff,
    0xd65f03c0,
];
const IMM12: u32 = 0xfff << 10;
const IMM16: u32 = 0xffff << 5;

fn parameters(code: &[u8]) -> Option<(u32,u32)> {
    if code.len()!=SHAPE.len()*4 { return None; }
    let mut slots: [Option<(u32,u32)>;4] = [None;4];
    let mut rotation=0;
    let mut increment=0;
    for (i,(chunk,expected)) in code.chunks_exact(4).zip(SHAPE).enumerate() {
        let w=u32::from_le_bytes(chunk.try_into().ok()?);
        let mask = if matches!(expected & 0xffc003e0, 0xf90003e0|0xf94003e0|0xb90003e0|0xb94003e0) {
            let width=if expected>>30==3 {8} else {4};
            let slot=match ((expected>>10)&4095)*width {
                8=>0, 4=>1, 24=>2, 28=>3, _=>return None,
            };
            let lo=((w>>10)&4095)*width;
            let hi=lo+width;
            if hi>32 { return None; }
            match slots[slot] {
                Some(range) if range!=(lo,hi)=>return None,
                Some(_)=>(),
                None=>{
                    if slots.iter().flatten().any(|&(a,b)| lo<b && a<hi) { return None; }
                    slots[slot]=Some((lo,hi));
                }
            }
            IMM12
        } else {
            match i {
                58=>{ rotation=(32-((w>>10)&31))%32; 31<<10 }
                59=>{ increment=(w>>5)&0xffff; IMM16 }
                60=>{ increment|=((w>>5)&0xffff)<<16; IMM16 }
                _=>0,
            }
        };
        if (w ^ expected) & !mask != 0 { return None; }
    }
    Some((rotation,increment))
}

pub(crate) fn render(code: &[u8], address: u64) -> Option<String> {
    let (rotation,increment)=parameters(code)?;
    Some(format!(r#"
/// Byte-input specialization of the state update at 0x{address:x}.
pub mod epoxite_update_{address:x} {{
    #[repr(C)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Summary {{
        pub count: u64,
        pub runs: u64,
        pub longest: u64,
        pub current: u64,
        pub bins: [u64; 8],
        pub hash: u32,
        pub previous: u32,
    }}

    pub fn update(state: &mut Summary, byte: u8) {{
        let lane = usize::from(byte >> 5);
        state.bins[lane] = state.bins[lane].wrapping_add(1);

        if state.previous == u32::from(byte) {{
            state.current = state.current.wrapping_add(1);
        }} else {{
            state.runs = state.runs.wrapping_add(1);
            state.current = 1;
        }}
        state.longest = state.longest.max(state.current);
        state.previous = u32::from(byte);
        state.count = state.count.wrapping_add(1);
        state.hash = (state.hash ^ u32::from(byte))
            .rotate_left({rotation})
            .wrapping_add(0x{increment:08x});
    }}
}}
"#))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(w: [u32;67])->Vec<u8> { w.iter().flat_map(|x| x.to_le_bytes()).collect() }
    #[test] fn extracts_hash_operands() {
        assert_eq!(parameters(&bytes(SHAPE)),Some((5,0x9e3779b9)));
        let mut w=SHAPE;
        w[58]=(w[58]&!(31<<10))|(19<<10);
        w[59]=(w[59]&!IMM16)|(0x1234<<5);
        assert_eq!(parameters(&bytes(w)),Some((13,0x9e371234)));
    }
    #[test] fn relocating_complete_spill_slot_is_allowed() {
        let mut w=SHAPE;
        for i in [2,3,17,45,54] { w[i]&=!IMM12; }
        assert!(parameters(&bytes(w)).is_some());
    }
    #[test] fn rejects_partial_spill_moves_aliases_and_semantic_changes() {
        for (i,word) in [(3,SHAPE[3]&!IMM12),(2,(SHAPE[2]&!IMM12)|(2<<10)),
                         (19,SHAPE[19]^1),(39,SHAPE[39]^1),(14,SHAPE[14]^0x00400000),
                         (63,SHAPE[63]^0x40000000)] {
            let mut w=SHAPE; w[i]=word;
            assert!(parameters(&bytes(w)).is_none());
        }
    }
}
