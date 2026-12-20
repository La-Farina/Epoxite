// Small complete Linux command-line programs with stable C entry points.
#![no_main]
#![allow(dead_code)]
use std::ffi::c_char;

extern "C" {
    fn puts(text: *const c_char) -> i32;
    fn strlen(text: *const c_char) -> usize;
    fn fopen(path: *const c_char, mode: *const c_char) -> *mut u8;
    fn fgetc(file: *mut u8) -> i32;
    fn putchar(ch: i32) -> i32;
    fn fclose(file: *mut u8) -> i32;
}

#[no_mangle]
pub unsafe extern "C" fn main(argc: i32, argv: *const *const c_char) -> i32 {
    #[cfg(length)]
    {
        if argc != 2 {
            return 64;
        }
        let text = *argv.add(1);
        puts(text);
        strlen(text) as i32
    }
    #[cfg(any(peek, copy_byte))]
    {
        if argc != 2 {
            return 2;
        }
        let stream = fopen(*argv.add(1), c"rb".as_ptr());
        if stream.is_null() {
            return 3;
        }
        let byte = fgetc(stream);
        fclose(stream);
        #[cfg(peek)]
        {
            byte
        }
        #[cfg(copy_byte)]
        {
            if byte == -1 {
                return 1;
            }
            putchar(byte);
            0
        }
    }
}
