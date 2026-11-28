//! `thing_state::decode`: each StateValue arm, the slot rules, and the refusals. Payloads are
//! written byte by byte so the test does not lean on the encoder it checks.

use cultcache_rs::SchemaCatalogMember;
use thing_core::port::StateValue::{self, *};
use thing_state::{StateDecodeError, decode};

const CANARY: &str = "CANARY-7f3a91c2";

fn rows(names: &[&str]) -> Vec<SchemaCatalogMember> {
    names
        .iter()
        .enumerate()
        .map(|(slot, name)| SchemaCatalogMember {
            slot: slot as u32,
            member_name: (*name).into(),
            type_name: "System.Object".into(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: false,
            index_alias: None,
        })
        .collect()
}

fn array(elements: &[Vec<u8>]) -> Vec<u8> {
    assert!(elements.len() < 16);
    let mut bytes = vec![0x90 | elements.len() as u8];
    bytes.extend(elements.iter().flatten());
    bytes
}

fn map(pairs: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = vec![0x80 | pairs.len() as u8];
    for (key, value) in pairs {
        bytes.extend(key);
        bytes.extend(value);
    }
    bytes
}

fn text(value: &str) -> Vec<u8> {
    let mut bytes = vec![0xa0 | value.len() as u8];
    bytes.extend(value.as_bytes());
    bytes
}

fn int(value: u8) -> Vec<u8> {
    assert!(value < 0x80);
    vec![value]
}

fn nil() -> Vec<u8> {
    vec![0xc0]
}

fn nested(levels: usize) -> Vec<u8> {
    let mut bytes = vec![0x91; levels - 1];
    bytes.push(0x90);
    bytes
}

fn record(pairs: &[(&str, StateValue)]) -> StateValue {
    Record(pairs.iter().map(|(name, value)| ((*name).to_string(), value.clone())).collect())
}

#[test]
fn every_arm_decodes_by_the_rows_names() {
    let f64_bytes = [vec![0xcb], 2.5f64.to_be_bytes().to_vec()].concat();
    let f32_bytes = [vec![0xca], 1.5f32.to_be_bytes().to_vec()].concat();
    let u64_max = [vec![0xcf], vec![0xff; 8]].concat();
    let i64_min = [vec![0xd3], i64::MIN.to_be_bytes().to_vec()].concat();
    let payload = array(&[
        nil(),
        vec![0xc3],
        u64_max,
        i64_min,
        f64_bytes,
        f32_bytes,
        text("hi"),
        vec![0xc4, 2, 9, 8],
        array(&[int(1), int(2)]),
        map(&[(text("x"), int(1)), (text("y"), nil())]),
        map(&[(int(1), text("one")), (text("k"), int(2))]),
    ]);
    let names = ["Nil", "Bool", "Max", "Min", "F64", "F32", "Text", "Bytes", "List", "Rec", "PairList"];
    let decoded = decode(&payload, &rows(&names)).unwrap();
    assert_eq!(
        decoded,
        record(&[
            ("Nil", Nil),
            ("Bool", Bool(true)),
            ("Max", Int(u64::MAX as i128)),
            ("Min", Int(i64::MIN as i128)),
            ("F64", Float(2.5)),
            ("F32", Float(1.5)),
            ("Text", Text("hi".into())),
            ("Bytes", Bytes(vec![9, 8])),
            ("List", List(vec![Int(1), Int(2)])),
            ("Rec", record(&[("x", Int(1)), ("y", Nil)])),
            ("PairList", List(vec![List(vec![Int(1), Text("one".into())]), List(vec![Text("k".into()), Int(2)])])),
        ])
    );
    assert_eq!(decoded.member("Text"), Some(&Text("hi".into())));
    assert_eq!(decoded.member("text"), None, "names match exactly, with no case folding");
}

#[test]
fn a_row_past_the_arrays_end_is_nil() {
    let decoded = decode(&array(&[int(7)]), &rows(&["A", "B", "C"])).unwrap();
    assert_eq!(decoded, record(&[("A", Int(7)), ("B", Nil), ("C", Nil)]));
}

#[test]
fn rows_decode_in_slot_order_whatever_the_order_given() {
    let mut given = rows(&["A", "B"]);
    given.reverse();
    let decoded = decode(&array(&[int(1), int(2)]), &given).unwrap();
    assert_eq!(decoded, record(&[("A", Int(1)), ("B", Int(2))]));
}

#[test]
fn a_non_nil_element_at_an_unnamed_slot_is_refused_and_a_nil_one_is_skipped() {
    let mut described = rows(&["A", "B", "C"]);
    described.remove(1); // slots 0 and 2
    assert_eq!(
        decode(&array(&[int(1), int(5), nil()]), &described),
        Err(StateDecodeError::UndescribedSlot { slot: 1 })
    );
    assert_eq!(decode(&array(&[int(1), nil(), int(3)]), &described).unwrap(), record(&[("A", Int(1)), ("C", Int(3))]));
    assert_eq!(decode(&array(&[int(1), int(2)]), &rows(&["A"])), Err(StateDecodeError::UndescribedSlot { slot: 1 }));
}

#[test]
fn no_member_rows_refuses_even_a_good_payload() {
    assert_eq!(decode(&array(&[int(1)]), &[]), Err(StateDecodeError::NoMembers));
}

#[test]
fn the_payload_must_be_one_array_with_nothing_after_it() {
    let names = rows(&["A"]);
    assert_eq!(decode(&int(1), &names), Err(StateDecodeError::NotARecord));
    assert_eq!(decode(&map(&[(text("A"), int(1))]), &names), Err(StateDecodeError::NotARecord));
    let mut trailing = array(&[int(1)]);
    trailing.extend([0xc0, 0xc0, 0xc0]);
    assert_eq!(decode(&trailing, &names), Err(StateDecodeError::TrailingBytes { count: 3 }));
    assert_eq!(decode(&[0x92, 0x01], &names), Err(StateDecodeError::Malformed));
    assert_eq!(decode(&[], &names), Err(StateDecodeError::Malformed));
}

#[test]
fn an_extension_value_is_refused_wherever_it_sits() {
    let names = rows(&["A"]);
    assert_eq!(decode(&array(&[vec![0xd4, 0x01, 0x00]]), &names), Err(StateDecodeError::Extension));
    assert_eq!(decode(&array(&[array(&[vec![0xd4, 0x01, 0x00]])]), &names), Err(StateDecodeError::Extension));
}

#[test]
fn a_repeated_text_key_is_refused_by_position() {
    let names = rows(&["A"]);
    let twice = map(&[(text("a"), int(1)), (text("b"), int(2)), (text("a"), int(3))]);
    assert_eq!(decode(&array(&[twice]), &names), Err(StateDecodeError::DuplicateKey { position: 2 }));
    // Distinct keys of different kinds are not duplicates.
    let mixed = map(&[(int(1), int(1)), (text("1"), int(2))]);
    assert!(decode(&array(&[mixed]), &names).is_ok());
}

#[test]
fn nesting_is_bounded_by_cultcaches_depth() {
    let names = rows(&["A"]);
    assert!(decode(&nested(256), &names).is_ok());
    assert_eq!(decode(&nested(257), &names), Err(StateDecodeError::TooDeep));
}

#[test]
fn refusals_never_print_a_value() {
    let names = rows(&["A"]);
    let secret = text(CANARY);
    let cases = [
        array(&[secret.clone(), secret.clone()]),
        [array(&[secret.clone()]), vec![0xc0]].concat(),
        array(&[map(&[(text(CANARY), int(1)), (text(CANARY), int(2))])]),
        array(&[secret.clone(), vec![0xd4, 0x01, 0x00]]),
        secret.clone(),
    ];
    for payload in cases {
        let error = decode(&payload, &names).unwrap_err();
        assert!(!error.to_string().contains(CANARY), "{error}");
        assert!(!format!("{error:?}").contains(CANARY), "{error:?}");
    }
}
