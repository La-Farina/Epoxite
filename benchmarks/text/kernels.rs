#[no_mangle]
#[inline(never)]
pub fn width(t: &str) -> usize {
    t.lines().map(str::len).max().unwrap_or_default()
}
#[no_mangle]
#[inline(never)]
pub fn words(t: &str) -> usize {
    t.split_whitespace().count()
}
#[no_mangle]
#[inline(never)]
pub fn characters(t: &str) -> usize {
    t.chars().count()
}
#[no_mangle]
#[inline(never)]
pub fn lines(t: &str) -> usize {
    t.lines().count()
}
