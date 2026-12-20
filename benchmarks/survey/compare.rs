#[path = "fixture.rs"]
mod reference;
fn check<T: Copy, U: PartialEq + std::fmt::Debug>(
    label: &str,
    values: &[T],
    expected: fn(T) -> U,
    actual: fn(T) -> U,
) {
    let count = std::cell::Cell::new(0);
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for &v in values {
            assert_eq!(expected(v), actual(v), "{label} case {}", count.get());
            count.set(count.get() + 1);
        }
    }))
    .is_ok();
    println!(
        "{label}\t{}\t{}",
        if ok && count.get() > 0 {
            "pass"
        } else {
            "wrong"
        },
        count.get()
    );
}
fn main() {
    let mut word = vec![
        0u32,
        1,
        2,
        3,
        7,
        8,
        15,
        16,
        31,
        32,
        63,
        64,
        127,
        128,
        255,
        256,
        500,
        700,
        1023,
        4096,
        65535,
        0x7fff_ffff,
        0x8000_0000,
        0xFFFF_FFFF,
    ];
    let mut v = 1234567u32;
    for _ in 0..192 {
        v = v.wrapping_mul(1664525).wrapping_add(1013904223);
        word.push(v)
    }
    word.extend((0..=1024).flat_map(|x| [x, !x]));
    let pair = word[..216]
        .iter()
        .flat_map(|&x| [0, 1, 15, 31, 32, x, !x, u32::MAX].map(|y| (x, y)))
        .collect::<Vec<_>>();
    let samples = [
        0.,
        -0.,
        1.,
        -1.,
        2.,
        -3.,
        1.625,
        -0.25,
        9.5,
        1.0e-39,
        1.0e32,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::from_bits(1),
    ];
    let double = samples
        .iter()
        .flat_map(|&x| samples.map(|y| (x, y)))
        .collect::<Vec<_>>();
    let single = double
        .iter()
        .map(|&(x, y)| (x as f32, y as f32))
        .collect::<Vec<_>>();
    let fallback = word
        .iter()
        .map(|&x| Some(x))
        .chain([None])
        .collect::<Vec<_>>();
    let mut buf = Vec::new();
    for n in 0..=70 {
        buf.push(word[7..7 + n].to_vec());
        buf.push(vec![u32::MAX; n]);
        buf.push(vec![0; n]);
    }
    let words = buf.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let bin = buf
        .iter()
        .map(|v| v.iter().map(|x| *x as u8).collect::<Vec<_>>())
        .chain([(0..=255).collect()])
        .collect::<Vec<_>>();
    let bytes = bin.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let array = word
        .windows(5)
        .map(|w| <&[u32; 5]>::try_from(w).unwrap())
        .collect::<Vec<_>>();
    let (maybe, map, sets, vector) = (&word, &words, &words, &bytes);
    macro_rules! invoke {
        (single,$f:path,$a:expr) => {{
            let r = $f($a.0, $a.1);
            if r.is_nan() {
                f32::NAN.to_bits()
            } else {
                r.to_bits()
            }
        }};
        (double,$f:path,$a:expr) => {{
            let r = $f($a.0, $a.1);
            if r.is_nan() {
                f64::NAN.to_bits()
            } else {
                r.to_bits()
            }
        }};
        (pair,$f:path,$a:expr) => {
            $f($a.0, $a.1)
        };
        ($g:ident,$f:path,$a:expr) => {
            $f($a)
        };
    }
    let test = &word;
    macro_rules! compare {
        ($label:expr,$g:ident,$f:ident,$r:ident) => {
            check(
                $label,
                &$g[..],
                |v| invoke!($g, reference::$f, v),
                |v| invoke!($g, recovered::$r, v),
            )
        };
    }
    include!("selected.rs");
}
