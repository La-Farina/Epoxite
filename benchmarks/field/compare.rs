// This runs separately from the stripped input, after signature checks.
#[path = "fixture.rs"]
mod reference;

fn run(label: &str, check: impl FnOnce(&mut u32) + std::panic::UnwindSafe) {
    let mut count = 0;
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&mut count))).is_ok();
    let result = if ok && count > 0 { "pass" } else { "wrong" };
    if result == "wrong" {
        eprintln!("Mismatch in {label} after {count} matches");
    }
    println!("{label}\t{result}\t{count}");
}

fn main() {
    let mut numbers: Vec<u32> = (0..=260)
        .chain([
            404,
            500,
            700,
            701,
            4095,
            4096,
            65535,
            65536,
            0x7fff_ffff,
            0x8000_0000,
            u32::MAX,
        ])
        .collect();
    for x in 0..=32 {
        numbers.push(u32::MAX - x);
    }
    let mut state = 0x8753u32;
    for _ in 0..256 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        numbers.push(state);
    }
    let mut bytes = vec![
        b"PING".to_vec(),
        b"BM".to_vec(),
        b"#!/test".to_vec(),
        b"\r\n".to_vec(),
        b"path.cfg".to_vec(),
        b"hello \tfile::".to_vec(),
        b"/one/two".to_vec(),
        vec![255, 0, 254],
    ];
    let mut words = vec![vec![120, 121], vec![1024], vec![u32::MAX, 0, 1]];
    for n in 0..=65 {
        bytes.push((0..n).map(|i| (i * 73 + 11) as u8).collect());
        words.push(numbers[280..280 + n].to_vec());
        bytes.push(vec![b'a'; n]);
        words.push(vec![24; n]);
        if n > 0 {
            for i in [0, n / 2, n - 1] {
                for b in [0, 9, 32, 47, 58, 128, 255] {
                    let mut v = vec![b'a'; n];
                    v[i] = b;
                    bytes.push(v);
                }
                for x in [0, 1024, 121, u32::MAX] {
                    let mut v = vec![24; n];
                    v[i] = x;
                    words.push(v);
                }
            }
        }
    }
    macro_rules! cases {
        (numbers, $f:expr) => {
            for &x in &numbers {
                ($f)(x);
            }
        };
        (pairs, $f:expr) => {
            for &x in &numbers {
                for y in [0, 1, 7, 31, 32, x, !x, u32::MAX] {
                    ($f)(x, y);
                }
            }
        };
        (signed, $f:expr) => {
            for &x in &numbers {
                for y in [0, 1, -1, i32::MIN, i32::MAX, x as i32] {
                    ($f)(x as i32, y);
                }
            }
        };
        (words, $f:expr) => {
            for x in &words {
                ($f)(x.as_slice());
            }
        };
        (bytes, $f:expr) => {
            for x in &bytes {
                ($f)(x.as_slice());
            }
        };
        (small, $f:expr) => {
            for x in 0..=20 {
                ($f)(x);
            }
        };
        (none, $f:expr) => {
            ($f)();
        };
    }
    macro_rules! compare {
        ($label:expr,$group:ident,$f:ident,$g:ident, $($arg:ident),*) => {
            run($label, |total| {
                cases!($group, |$($arg),*| {
                    let actual=recovered::$g($($arg),*);
                    let expected=reference::$f($($arg),*);
                    assert_eq!(actual,expected,"{}  {:?}",$label,($($arg,)*));
                    *total+=1;
                });
            });
        }
    }
    include!("selected.rs");
}
