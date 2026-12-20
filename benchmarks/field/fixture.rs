// Standalone workload. Symbols are retained only in the scoring copy.
fn main() {}

#[no_mangle]
#[inline(never)]
pub fn frame_ticks(x: u32) -> u32 {
    x.wrapping_mul(60)
}

#[no_mangle]
#[inline(never)]
pub fn pixel_row(x: u32) -> u32 {
    x >> 11
}

#[no_mangle]
#[inline(never)]
pub fn align_row(x: u32) -> u32 {
    x.wrapping_add(15) & !15
}

#[no_mangle]
#[inline(never)]
pub fn expand_channel(x: u32) -> u32 {
    (x & 255) * 0x010101
}

#[no_mangle]
#[inline(never)]
pub fn flip_alpha(x: u32) -> u32 {
    x ^ 0xff000000
}

#[no_mangle]
#[inline(never)]
pub fn show_cost(x: u32) -> u32 {
    x.saturating_add(99)
}

#[no_mangle]
#[inline(never)]
pub fn offset_id(x: u32) -> u32 {
    x.wrapping_sub(19)
}

#[no_mangle]
#[inline(never)]
pub fn rotate_color(x: u32) -> u32 {
    x.rotate_right(8)
}

#[no_mangle]
#[inline(never)]
pub fn network_order(x: u32) -> u32 {
    x.swap_bytes()
}

#[no_mangle]
#[inline(never)]
pub fn bit_total(x: u32) -> u32 {
    x.count_ones()
}

#[no_mangle]
#[inline(never)]
pub fn lowest_bit(x: u32) -> u32 {
    x & x.wrapping_neg()
}

#[no_mangle]
#[inline(never)]
pub fn upper_limit(x: u32) -> u32 {
    x.min(4095)
}

#[no_mangle]
#[inline(never)]
pub fn row_block(x: u32) -> u32 {
    x / 24
}

#[no_mangle]
#[inline(never)]
pub fn clock_minute(x: u32) -> u32 {
    x % 60
}

#[no_mangle]
#[inline(never)]
pub fn brightness(x: u32) -> u32 {
    x.clamp(17, 223)
}

#[no_mangle]
#[inline(never)]
pub fn low_nibble(x: u32) -> u32 {
    (x >> 4) & 15
}

#[no_mangle]
#[inline(never)]
pub fn dispatch(x: u32) -> u32 {
    x.wrapping_mul(37).rotate_left(11) ^ 0x00a0f1b3
}

#[no_mangle]
#[inline(never)]
pub fn distance_from_mid(x: u32) -> u32 {
    x.abs_diff(500)
}

#[no_mangle]
#[inline(never)]
pub fn combine_ids(x: u32, y: u32) -> u32 {
    (x << 16) | (y & 65535)
}

#[no_mangle]
#[inline(never)]
pub fn add_offset(x: u32, y: u32) -> u32 {
    x.wrapping_add(y)
}

#[no_mangle]
#[inline(never)]
pub fn remaining(x: u32, y: u32) -> u32 {
    x.saturating_sub(y)
}

#[no_mangle]
#[inline(never)]
pub fn count_pixels(x: u32, y: u32) -> u32 {
    x.wrapping_mul(y)
}

#[no_mangle]
#[inline(never)]
pub fn selected_mask(x: u32, y: u32) -> u32 {
    x & !y
}

#[no_mangle]
#[inline(never)]
pub fn flag_union(x: u32, y: u32) -> u32 {
    x | y
}

#[no_mangle]
#[inline(never)]
pub fn swap_lane(x: u32, y: u32) -> u32 {
    (x ^ y).rotate_left(9)
}

#[no_mangle]
#[inline(never)]
pub fn center(x: u32, y: u32) -> u32 {
    (x & y).wrapping_add((x ^ y) >> 1)
}

#[no_mangle]
#[inline(never)]
pub fn next_frame(x: u32, y: u32) -> u32 {
    x.wrapping_add(1).min(y)
}

#[no_mangle]
#[inline(never)]
pub fn scale_up(x: u32, y: u32) -> u32 {
    x.wrapping_shl(y)
}

#[no_mangle]
#[inline(never)]
pub fn choose_small(x: u32, y: u32) -> u32 {
    x.min(y)
}

#[no_mangle]
#[inline(never)]
pub fn order_gap(x: u32, y: u32) -> u32 {
    x.abs_diff(y)
}

#[no_mangle]
#[inline(never)]
pub fn long_side(x: u32, y: u32) -> u32 {
    x.max(y)
}

#[no_mangle]
#[inline(never)]
pub fn modulo_cell(x: u32, y: u32) -> u32 {
    x.checked_rem(y).unwrap_or(0)
}

#[no_mangle]
#[inline(never)]
pub fn tile_index(x: u32, y: u32) -> u32 {
    x.wrapping_mul(96).wrapping_add(y)
}

#[no_mangle]
#[inline(never)]
pub fn alarm(x: u32) -> bool {
    x >= 701
}

#[no_mangle]
#[inline(never)]
pub fn is_dash(x: u32) -> bool {
    x == 45
}

#[no_mangle]
#[inline(never)]
pub fn is_even(x: u32) -> bool {
    x & 1 == 0
}

#[no_mangle]
#[inline(never)]
pub fn is_empty_id(x: u32) -> bool {
    x == 0
}

#[no_mangle]
#[inline(never)]
pub fn in_window(x: u32) -> bool {
    (40..=102).contains(&x)
}

#[no_mangle]
#[inline(never)]
pub fn single_bit(x: u32) -> bool {
    x.is_power_of_two()
}

#[no_mangle]
#[inline(never)]
pub fn is_weekday(x: u32) -> bool {
    x < 5
}

#[no_mangle]
#[inline(never)]
pub fn is_aligned(x: u32) -> bool {
    x & 31 == 0
}

#[no_mangle]
#[inline(never)]
pub fn is_nonzero(x: u32) -> bool {
    x != 0
}

#[no_mangle]
#[inline(never)]
pub fn comes_after(x: i32, y: i32) -> bool {
    x > y
}

#[no_mangle]
#[inline(never)]
pub fn can_fit(x: i32, y: i32) -> bool {
    x <= y
}

#[no_mangle]
#[inline(never)]
pub fn is_distinct(x: i32, y: i32) -> bool {
    x != y
}

#[no_mangle]
#[inline(never)]
pub fn opposite_signs(x: i32, y: i32) -> bool {
    (x ^ y) < 0
}

#[no_mangle]
#[inline(never)]
pub fn same_side(x: i32, y: i32) -> bool {
    (x >= 0) == (y >= 0)
}

#[no_mangle]
#[inline(never)]
pub fn tool_mode(x: u32) -> u32 {
    match x {
        0 => 80,
        1 => 14,
        2 => 3,
        3 => 14,
        4 => 2,
        5 => 1,
        _ => 0,
    }
}

#[no_mangle]
#[inline(never)]
pub fn unit_width(x: u32) -> u32 {
    match x {
        1 => 1,
        4 => 2,
        8 => 3,
        16 => 4,
        256 => 5,
        _ => 6,
    }
}

#[no_mangle]
#[inline(never)]
pub fn grade(x: u32) -> u32 {
    match x {
        0..=9 => 0,
        10..=20 => 1,
        21..=50 => 3,
        _ => 4,
    }
}

#[no_mangle]
#[inline(never)]
pub fn status_icon(x: u32) -> u32 {
    match x {
        200 => 1,
        201 => 2,
        404 => 7,
        500 => 9,
        _ => 0,
    }
}

#[no_mangle]
#[inline(never)]
pub fn mode_mask(x: u32) -> u32 {
    match x {
        0 => 7,
        1 => 31,
        2 => 17,
        3 => 0,
        4 | 5 => 22,
        6 => 19,
        7 => 6,
        _ => 99,
    }
}

#[no_mangle]
#[inline(never)]
pub fn raster_step(x: u32) -> u32 {
    match x {
        0 => 4,
        1 => 8,
        2 => 16,
        3 => 32,
        _ => 64,
    }
}

#[no_mangle]
#[inline(never)]
pub fn change_case(x: u32) -> u32 {
    match x {
        65..=90 => x + 32,
        _ => x,
    }
}

#[no_mangle]
#[inline(never)]
pub fn sign_palette(x: u32) -> u32 {
    if x & 0x80000000 != 0 {
        255
    } else if x == 0 {
        0
    } else {
        17
    }
}

#[no_mangle]
#[inline(never)]
pub fn next_ticket(x: u32) -> Option<u32> {
    x.checked_add(13)
}

#[no_mangle]
#[inline(never)]
pub fn prior_row(x: u32) -> Option<u32> {
    x.checked_sub(32)
}

#[no_mangle]
#[inline(never)]
pub fn valid_port(x: u32) -> Option<u32> {
    (x < 65536).then_some(x)
}

#[no_mangle]
#[inline(never)]
pub fn nonempty(x: u32) -> Option<u32> {
    (x != 0).then_some(x)
}

#[no_mangle]
#[inline(never)]
pub fn image_area(x: u32) -> Option<u32> {
    x.checked_mul(x)
}

#[no_mangle]
#[inline(never)]
pub fn one_hot(x: u32) -> Option<u32> {
    1u32.checked_shl(x)
}

#[no_mangle]
#[inline(never)]
pub fn accept_speed(x: u32) -> Result<u32, u32> {
    if x > 240 {
        Err(77)
    } else {
        Ok(x)
    }
}

#[no_mangle]
#[inline(never)]
pub fn accept_key(x: u32) -> Result<u32, u32> {
    if x == 0 {
        Err(8)
    } else {
        Ok(x)
    }
}

#[no_mangle]
#[inline(never)]
pub fn parse_digit(x: u32) -> Result<u32, u32> {
    if (48..=57).contains(&x) {
        Ok(x - 48)
    } else {
        Err(x)
    }
}

#[no_mangle]
#[inline(never)]
pub fn decrement(x: u32) -> Result<u32, u32> {
    x.checked_sub(1).ok_or(99)
}

#[no_mangle]
#[inline(never)]
pub fn has_tab(d: &[u8]) -> bool {
    d.iter().any(|&v| v == 9)
}

#[no_mangle]
#[inline(never)]
pub fn no_spaces(d: &[u8]) -> bool {
    d.iter().all(|&v| v != 32)
}

#[no_mangle]
#[inline(never)]
pub fn below_ascii(d: &[u8]) -> bool {
    d.iter().all(|&v| v < 128)
}

#[no_mangle]
#[inline(never)]
pub fn has_control(d: &[u8]) -> bool {
    d.iter().any(|&v| v < 32)
}

#[no_mangle]
#[inline(never)]
pub fn all_large(d: &[u8]) -> bool {
    d.iter().all(|&v| v >= 64)
}

#[no_mangle]
#[inline(never)]
pub fn is_header(d: &[u8]) -> bool {
    d.starts_with(b"BM")
}

#[no_mangle]
#[inline(never)]
pub fn ends_crlf(d: &[u8]) -> bool {
    d.ends_with(b"\r\n")
}

#[no_mangle]
#[inline(never)]
pub fn is_config(d: &[u8]) -> bool {
    d.ends_with(b".cfg")
}

#[no_mangle]
#[inline(never)]
pub fn is_ping(d: &[u8]) -> bool {
    d == b"PING"
}

#[no_mangle]
#[inline(never)]
pub fn is_shebang(d: &[u8]) -> bool {
    d.starts_with(b"#!/")
}

#[no_mangle]
#[inline(never)]
pub fn strict_utf8(d: &[u8]) -> bool {
    std::str::from_utf8(d).is_ok()
}

#[no_mangle]
#[inline(never)]
pub fn has_marker(d: &[u8]) -> bool {
    d.windows(2).any(|p| p == b"::")
}

#[no_mangle]
#[inline(never)]
pub fn separator(d: &[u8]) -> Option<usize> {
    d.iter().position(|&x| x == 58)
}

#[no_mangle]
#[inline(never)]
pub fn last_slash(d: &[u8]) -> Option<usize> {
    d.iter().rposition(|&x| x == 47)
}

#[no_mangle]
#[inline(never)]
pub fn first_char(d: &[u8]) -> Option<u8> {
    d.first().copied()
}

#[no_mangle]
#[inline(never)]
pub fn last_char(d: &[u8]) -> Option<u8> {
    d.last().copied()
}

#[no_mangle]
#[inline(never)]
pub fn fourth_char(d: &[u8]) -> Option<u8> {
    d.get(3).copied()
}

#[no_mangle]
#[inline(never)]
pub fn greatest_char(d: &[u8]) -> Option<u8> {
    d.iter().copied().max()
}

#[no_mangle]
#[inline(never)]
pub fn final_item(d: &[u32]) -> Option<u32> {
    d.last().copied()
}

#[no_mangle]
#[inline(never)]
pub fn middle(d: &[u32]) -> Option<u32> {
    d.get(d.len() / 2).copied()
}

#[no_mangle]
#[inline(never)]
pub fn minimum(d: &[u32]) -> Option<u32> {
    d.iter().min().copied()
}

#[no_mangle]
#[inline(never)]
pub fn too_loud(d: &[u32]) -> bool {
    d.iter().any(|&x| x > 120)
}

#[no_mangle]
#[inline(never)]
pub fn all_positive(d: &[u32]) -> bool {
    d.iter().all(|&x| x != 0)
}

#[no_mangle]
#[inline(never)]
pub fn has_key(d: &[u32]) -> bool {
    d.iter().any(|&x| x == 1024)
}

#[no_mangle]
#[inline(never)]
pub fn ordered(d: &[u32]) -> bool {
    d.windows(2).all(|a| a[0] <= a[1])
}

#[no_mangle]
#[inline(never)]
pub fn channel_mask(d: &[u32]) -> u32 {
    d.iter().copied().fold(0, |a, b| a | b)
}

#[no_mangle]
#[inline(never)]
pub fn row_squares(d: &[u32]) -> u32 {
    d.iter()
        .map(|x| x.wrapping_mul(*x))
        .fold(0, u32::wrapping_add)
}

#[no_mangle]
#[inline(never)]
pub fn total_even(d: &[u32]) -> u32 {
    d.iter().copied().filter(|x| x & 1 == 0).sum()
}

#[no_mangle]
#[inline(never)]
pub fn running_total(d: &[u32]) -> u32 {
    d.iter().fold(300u32, |a, x| a.wrapping_add(*x))
}

#[no_mangle]
#[inline(never)]
pub fn cumulative(d: &[u32]) -> u32 {
    d.iter().fold(1u32, |a, x| a.wrapping_mul(*x))
}

#[no_mangle]
#[inline(never)]
pub fn row_cost(d: &[u32]) -> u32 {
    d.iter().map(|x| x.wrapping_add(3)).sum()
}

#[no_mangle]
#[inline(never)]
pub fn common_bits(d: &[u32]) -> u32 {
    d.iter().copied().fold(!0, |a, b| a & b)
}

#[no_mangle]
#[inline(never)]
pub fn max_height(d: &[u32]) -> u32 {
    d.iter().copied().fold(0, u32::max)
}

#[no_mangle]
#[inline(never)]
pub fn descending(d: &[u32]) -> u32 {
    d.iter().rev().fold(0u32, |a, b| a.rotate_left(4) ^ b)
}

#[no_mangle]
#[inline(never)]
pub fn first_six(d: &[u32]) -> u32 {
    d.iter().take(6).sum()
}

#[no_mangle]
#[inline(never)]
pub fn tab_width(d: &[u8]) -> u32 {
    d.iter().filter(|&&b| b == 9).count() as u32
}

#[no_mangle]
#[inline(never)]
pub fn weighted(d: &[u8]) -> u32 {
    d.iter()
        .fold(23u32, |a, &x| a.wrapping_mul(31) ^ u32::from(x))
}

#[no_mangle]
#[inline(never)]
pub fn byte_total(d: &[u8]) -> u32 {
    d.iter().map(|&x| u32::from(x)).sum()
}

#[no_mangle]
#[inline(never)]
pub fn high_bytes(d: &[u8]) -> u32 {
    d.iter().map(|&x| u32::from(x >> 4)).sum()
}

#[no_mangle]
#[inline(never)]
pub fn palette() -> Vec<u32> {
    vec![0x003366, 0xfedcba, 0x010203, 0xffffff]
}

#[no_mangle]
#[inline(never)]
pub fn offsets() -> Vec<u32> {
    vec![9, 28, 133]
}

#[no_mangle]
#[inline(never)]
pub fn stride_table() -> Vec<u32> {
    vec![1, 2, 4, 8, 16, 32, 64, 128]
}

#[no_mangle]
#[inline(never)]
pub fn magic_bytes() -> Vec<u8> {
    vec![0x46, 0x4c, 0x41, 0x47, 0, 9, 13, 10]
}

#[no_mangle]
#[inline(never)]
pub fn grey_ramp() -> Vec<u8> {
    vec![1, 5, 45, 165, 255]
}

#[no_mangle]
#[inline(never)]
pub fn remove_spaces(d: &[u8]) -> Vec<u8> {
    d.iter().copied().filter(|&v| v != 32).collect()
}

#[no_mangle]
#[inline(never)]
pub fn flip_case(d: &[u8]) -> Vec<u8> {
    d.iter().map(|v| v.to_ascii_uppercase()).collect()
}

#[no_mangle]
#[inline(never)]
pub fn reverse_copy(d: &[u8]) -> Vec<u8> {
    d.iter().rev().copied().collect()
}

#[no_mangle]
#[inline(never)]
pub fn title() -> String {
    "Raster tool".to_owned()
}

#[no_mangle]
#[inline(never)]
pub fn unit_label() -> String {
    String::from("π × 2")
}

#[no_mangle]
#[inline(never)]
pub fn multiline() -> String {
    String::from("ready\nset\ngo")
}

#[no_mangle]
#[inline(never)]
pub fn prompt() -> &'static str {
    "Choose a color"
}

#[no_mangle]
#[inline(never)]
pub fn short_help() -> &'static str {
    "Press q to exit"
}

#[no_mangle]
#[inline(never)]
pub fn levels(n: u32) -> u32 {
    (0..n).fold(1u32, |v, _| v.wrapping_mul(3))
}

#[no_mangle]
#[inline(never)]
pub fn count_tiles(n: u32) -> u32 {
    (1..=n).sum()
}

#[no_mangle]
#[inline(never)]
pub fn choose_width(n: u32) -> u32 {
    if n < 2 {
        7
    } else {
        choose_width(n - 1).rotate_left(7) ^ n
    }
}

#[no_mangle]
#[inline(never)]
pub fn stair_cost(n: u32) -> u32 {
    if n < 2 {
        1
    } else {
        stair_cost(n - 1).wrapping_add(stair_cost(n - 2))
    }
}
