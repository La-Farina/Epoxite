// Standalone integer kernels, also used as the reference for the portable test.
#![allow(dead_code)]
#[no_mangle]
pub fn sum_bias(v: &[u32]) -> u32 {
    v.iter()
        .fold(701u32, |acc, &x| acc.wrapping_add(x.wrapping_add(923)))
}
#[no_mangle]
pub fn mix_low(v: &[u8]) -> u32 {
    v.iter()
        .fold(441u32, |acc, &x| acc.wrapping_sub((x as u32) & 0xbd))
}
#[no_mangle]
pub fn mask_sum(v: &[u32]) -> u32 {
    v.iter().fold(811u32, |acc, &x| acc.wrapping_add(x ^ 517))
}
#[no_mangle]
pub fn mixed_product(v: &[u8]) -> u32 {
    v.iter()
        .fold(415u32, |acc, &x| acc.wrapping_mul((x as u32) | 197))
}
#[no_mangle]
pub fn product_minus(v: &[u32]) -> u32 {
    v.iter()
        .fold(73u32, |acc, &x| acc.wrapping_mul(x.wrapping_sub(247)))
}
#[no_mangle]
pub fn sum_scaled(v: &[u8]) -> u32 {
    v.iter().fold(527u32, |acc, &x| {
        acc.wrapping_add((x as u32).wrapping_mul(459))
    })
}
#[no_mangle]
pub fn bit_filter(v: &[u32]) -> u32 {
    v.iter().fold(0x298au32, |acc, &x| acc | (x & 0x512))
}
#[no_mangle]
pub fn mix_new(v: &[u32]) -> u32 {
    v.iter().fold(811u32, |acc, &x| acc.wrapping_add(x ^ 373))
}
