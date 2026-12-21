// Each function counts matching bytes using a different predicate.
#![allow(dead_code)]
#[no_mangle]
pub fn frequency(s: &[u8], needle: u8) -> usize {
    s.iter().filter(|&&b| b == needle).count()
}
#[no_mangle]
pub fn tabs(s: &[u8]) -> usize {
    s.iter().filter(|&&b| b == b'\t').count()
}
#[no_mangle]
pub fn newlines(s: &[u8]) -> usize {
    s.iter().filter(|&&b| b == b'\n').count()
}
#[no_mangle]
pub fn high(s: &[u8]) -> usize {
    s.iter().filter(|&&b| b == 0xD6).count()
}
