//! AArch64 code from the small Rust recovery benchmark, compiled by LLVM 22.
//! Executable mappings and imports below are test doubles. None are executed.
use super::*;

fn sample(name: &str) -> (u64, Vec<u8>) {
    let line = include_str!("../examples/arm64-llvm22.tsv")
        .lines()
        .find(|line| line.split('\t').next() == Some(name))
        .unwrap();
    let mut fields = line.split('\t').skip(1);
    let pc = u64::from_str_radix(&fields.next().unwrap()[2..], 16).unwrap();
    (
        pc,
        crate::machine::parse(fields.next().unwrap(), false).unwrap(),
    )
}
fn put(b: &mut [u8], index: usize, w: u32) {
    b[4 * index..4 * index + 4].copy_from_slice(&w.to_le_bytes());
}
fn raw(b: &[u8]) -> Option<String> {
    let input = crate::machine::input(
        std::path::Path::new("loop.raw"),
        Some("aarch64"),
        0,
        Some(b),
    )
    .unwrap();
    let plan = Plan::build(&input, None);
    plan.units.get(&0)?.pretty.clone()
}
#[test]
fn vector_epilogues_require_each_word_exactly_once() {
    for (n, part) in [
        ("sum", "u32::wrapping_add"),
        ("xor", "acc ^ item"),
        ("or_all", "acc | item"),
        ("and_all", "acc & item"),
        ("plusone", "item.wrapping_add(1)"),
    ] {
        let (_, mut b) = sample(n);
        let source = raw(&b).expect("word reduction");
        assert!(source.contains(part), "{source}");
        let at = b.len() / 4 - 4;
        put(&mut b, at, 0x4b080168); // SUB instead of the scalar operation
        assert_ne!(raw(&b), Some(source));
    }
}
#[test]
fn reject_wrong_mask_stride_shuffle_or_identity() {
    for (n, idx, bad) in [
        ("sum", 11, 0x927cec29),     // round to 16, load 8
        ("sum", 16, 0x91004108),     // wrong stride
        ("xor", 22, 0x6e002001),     // rotate by four bytes
        ("xor", 25, 0xd361fd0a),     // extract only 31 bits
        ("or_all", 23, 0x2e211c00),  // XOR one pair
        ("and_all", 9, 0x6f00e400),  // wrong identity
        ("plusone", 14, 0xd503201f), // omit one complement
        ("plusone", 19, 0x6ea28400), // swap subtraction operands
    ] {
        let (_, mut b) = sample(n);
        let original = raw(&b).unwrap();
        put(&mut b, idx, bad);
        assert_ne!(raw(&b), Some(original), "{n} instruction {idx}");
    }
}
#[test]
fn recursion_proves_both_exits_and_the_recursive_argument() {
    for (n, sub) in [("fibrec1", 6), ("fibrec2", 9), ("fibrec3", 10)] {
        let (_, mut b) = sample(n);
        let s = raw(&b).expect("recursive loop");
        assert!(s.contains("n - 1") && s.contains("n -= 2") && s.contains("while n >= 2"));
        let before = read(&b, sub * 4, 4).unwrap() as u32;
        put(&mut b, sub, before + 2048); // n - 3 can wrap at 2
        assert!(raw(&b).is_none());
    }
    let (_, mut b) = sample("fibrec3");
    put(&mut b, 6, 0x11000660); // wrong small return
    assert!(raw(&b).is_none());
}
#[test]
fn recursion_preserves_an_alternative_step_and_operator() {
    let (_, mut b) = sample("fibrec2");
    put(&mut b, 11, 0x51000673); // n -= 1
    put(&mut b, 12, 0x4a140014);
    put(&mut b, 15, 0x4a140260);
    let s = raw(&b).unwrap();
    assert!(s.contains("acc ^ ") && s.contains("n -= 1"), "{s}");
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn wrapper(
    n: &str,
    import: &str,
    flags: u32,
    change: Option<(&str, usize, u32)>,
    ro: &[u8],
) -> Option<String> {
    let mut text = vec![0u8; 0x30000];
    for key in ["msg", "prefix", "try_alloc", "le", "words", "rustalloc"] {
        let (pc, mut b) = sample(key);
        if let Some((target, j, new)) = change {
            if target == key {
                put(&mut b, j, new);
            }
        }
        let start = pc as usize;
        text[start..start + b.len()].copy_from_slice(&b);
    }
    // Both imports use the same test slot. Only one path is checked per test.
    for pc in [0x3cb0, 0x170b0] {
        let page = (0x40000 - (pc & !4095)) >> 12;
        let stub = bytes(&[
            0x90000010 | ((page & 3) << 29) | ((page >> 2) << 5),
            0xf9400211,
            0x91000210,
            0xd61f0220,
        ]);
        text[pc as usize..pc as usize + stub.len()].copy_from_slice(&stub);
    }
    put(&mut text, 0x8a08 / 4, 0xd65f03c0);
    let mut b = crate::machine::input(
        std::path::Path::new("benchmark.raw"),
        Some("aarch64"),
        0,
        Some(&text),
    )
    .ok()?;
    b.raw = false;
    let mut im = Image::new(&b, 0);
    im.ranges.push((0, &text, 5));
    im.ranges.push((0x3a950, ro, flags));
    im.slots.insert(0x40000, import.into());
    let graph = |address: u64, size: usize| {
        decode(
            &im,
            &Function {
                name: String::new(),
                address,
                offset: address as usize,
                size,
            },
        )
        .ok()
    };
    let (a, t) = sample(n);
    let g = graph(a, t.len())?;
    let shim = graph(0x8a08, 4)?;
    recognize(&im, &g, &BTreeMap::from([(shim.start, shim)])).map(|m| m.signature)
}
const DATA: &[u8] = b"helloHello from Rust!";
#[test]
fn out_of_line_prefix_proves_length_and_import() {
    let result = wrapper("le", "memcmp", 4, None, DATA).unwrap();
    assert!(result.contains("data.starts_with(b\"hello\")"));
    let other = wrapper("le", "bcmp", 4, None, b"apple").unwrap();
    assert!(other.contains("b\"apple\""));
    for (import, flags, change) in [
        ("memcpy", 4, None),
        ("memcmp", 6, None),
        ("memcmp", 4, Some(("prefix", 1, 0x54000063))),
        ("memcmp", 4, Some(("prefix", 11, 0x1a9f07e0))),
        ("memcmp", 4, Some(("prefix", 8, 0xaa0103e2))),
    ] {
        assert!(wrapper("le", import, flags, change, DATA).is_none())
    }
}
#[test]
fn out_of_line_string_requires_checked_allocation() {
    let result = wrapper("msg", "malloc", 4, None, DATA).unwrap();
    assert!(result.contains("String::from(\"Hello from Rust!\")"));
    let other = wrapper("msg", "malloc", 4, None, b"helloAnother message!").unwrap();
    assert!(other.contains("Another message!"));
    for (n, idx, bad) in [
        ("msg", 18, 0x52800229),
        ("msg", 13, 0x540001a1),
        ("msg", 20, 0x3d800120),
        ("try_alloc", 33, 0xd503201f),
        ("try_alloc", 34, 0xb4fffec0),
        ("try_alloc", 25, 0xa900d275),
        ("try_alloc", 37, 0xf9000274),
    ] {
        assert!(
            wrapper("msg", "malloc", 4, Some((n, idx, bad)), DATA).is_none(),
            "{n} at {idx}"
        );
    }
    assert!(wrapper("msg", "free", 4, None, DATA).is_none());
    assert!(wrapper("msg", "malloc", 6, None, DATA).is_none());
}
#[test]
fn word_vector_requires_two_bounded_stores_and_the_correct_length() {
    let result = wrapper("words", "malloc", 4, None, DATA).unwrap();
    assert!(result.contains("vec![42, 54, 270, 5]"), "{result}");
    let other = wrapper("words", "malloc", 4, Some(("words", 9, 0xd2800008)), DATA).unwrap();
    assert!(other.contains("vec![0, 54, 270, 5]"), "{other}");
    for (idx, bad) in [(13, 0xa9012408), (14, 0x528000a8), (10, 0xd503201f)] {
        assert!(wrapper("words", "malloc", 4, Some(("words", idx, bad)), DATA).is_none());
    }
}
