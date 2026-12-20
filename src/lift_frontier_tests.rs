//! Small synthetic ranges. No original symbols or external executable.
use super::*;

fn arm(words: &[u32]) -> BinaryInfo {
    let data = words
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect::<Vec<_>>();
    crate::machine::input(
        std::path::Path::new("code.raw"),
        Some("aarch64"),
        0,
        Some(&data),
    )
    .unwrap()
}
fn split(b: &mut BinaryInfo, spans: &[usize]) {
    let mut at = 0;
    b.funcs.clear();
    for &len in spans {
        b.funcs.push(Function {
            name: format!("sub_{at:x}"),
            address: at as u64,
            offset: at,
            size: len,
        });
        at += len;
    }
    assert_eq!(at, b.data.len());
}
#[test]
fn propagate_past_two_direct_jumps() {
    let mut b = arm(&[
        0x11001c00, 0x14000001, 0x51000400, 0x14000001, 0x7108741f, 0x1a9f97e0, 0xd65f03c0,
    ]);
    split(&mut b, &[8, 8, 12]);
    let p = Plan::build(&b, Some(0));
    let src = clean_bundle(&p, &b, &b.funcs[0]).unwrap();
    assert_eq!(src.matches("-> bool").count(), 3, "{src}");
    assert!(
        src.contains("wrapping_add(7") && src.contains("wrapping_sub(1"),
        "{src}"
    );
}
#[test]
fn reject_tail_cycles_and_unproven_destinations() {
    for dest in [0x17fffffd, 0x14000005, 0xd61f0000] {
        let mut b = arm(&[0x11001c00, 0x14000001, 0x51000400, dest]);
        split(&mut b, &[8, 8]);
        let p = Plan::build(&b, None);
        assert!(p
            .models
            .values()
            .all(|m| m.note != "typed direct tail call"));
    }
}
#[test]
fn nested_record_requires_three_consistent_field_maps() {
    let mut a = [
        0xf9400008, 0xb940080b, 0xf9400109, 0xb9400908, 0x2940252a, 0x0b0b0108, 0x0b090149,
        0x0b080128, 0x11017500, 0xd65f03c0,
    ];
    let b = arm(&a);
    let p = Plan::build(&b, None);
    let src = clean(&p, &b.funcs[0]).unwrap();
    assert_eq!(src.matches("#[repr(C)]").count(), 3, "{src}");
    assert!(src.contains("record.inner.inner.field_4"));
    // The branch's u32 load overlaps its pointer.
    a[3] = 0xb9400508;
    let b = arm(&a);
    let p = Plan::build(&b, None);
    assert!(!clean(&p, &b.funcs[0]).is_some_and(|s| s.contains("record.inner.inner.")));
}
#[test]
fn modulo_dispatch_checks_both_quotient_and_remainder() {
    let mut a = [
        0x529999a9, 0x2a0003e8, 0x72b99989, 0x9ba97c09, 0xd362fd29, 0x0b090929, 0x4b090009,
        0x1105a400, 0x7100093f, 0x54000120, 0x7100053f, 0x54000080, 0x35000109, 0x110b4900,
        0xd65f03c0, 0x52802d28, 0x1b087c00, 0xd65f03c0, 0x52802d48, 0x4a080000, 0xd65f03c0,
    ];
    let has_match = |code: &[u32]| {
        let b = arm(code);
        let p = Plan::build(&b, None);
        clean(&p, &b.funcs[0]).is_some_and(|s| s.contains("match x % 5"))
    };
    assert!(has_match(&a));
    a[5] = 0x0b090529;
    assert!(!has_match(&a));
    a[5] = 0x0b090929;
    a[0] = 0x52999989;
    assert!(!has_match(&a));
}

#[test]
fn empty_and_nonempty_values_are_distinct() {
    let a = [
        0xb4000101, 0xaa0003e8, 0x52800420, 0xb8404509, 0xf1000421, 0x0a000120, 0x54ffffa1,
        0xd65f03c0, 0x52800620, 0xd65f03c0,
    ];
    let b = arm(&a);
    let p = Plan::build(&b, None);
    let text = clean(&p, &b.funcs[0]).unwrap();
    assert!(
        text.contains("return 49") && text.contains("fold(33u32") && text.contains("acc & item"),
        "{text}"
    );
}

#[test]
fn seeded_byte_fold_must_use_the_right_stride() {
    let mut a = [
        0xb4000101, 0xaa0003e8, 0x528065a0, 0x38401509, 0xf1000421, 0x2a090000, 0x54ffffa1,
        0xd65f03c0, 0x52806520, 0xd65f03c0,
    ];
    let b = arm(&a);
    let p = Plan::build(&b, None);
    let text = clean(&p, &b.funcs[0]).unwrap();
    assert!(
        text.contains("return 809")
            && text.contains("fold(813u32")
            && text.contains("acc | u32::from(item)"),
        "{text}"
    );
    a[3] = 0x38402509;
    let b = arm(&a);
    assert!(!clean(&Plan::build(&b, None), &b.funcs[0]).is_some_and(|s| s.contains("fold(813u32")));
}
