//! Unit tests for Thing 2.1 interaction payloads (`PointerEventPayload`, `WheelEventPayload`),
//! depth-checked raw payload helpers (`wire::encode_pointer_event` / `decode_pointer_event` /
//! `encode_wheel_event` / `decode_wheel_event`), and keyboard shortcut domains (`CharKey`,
//! `FunctionKey`, `ShortcutKey`, `ShortcutDecl`, `KeyModifiers`).

use thing_contract::{
    CharKey, CommandId, Count, FunctionKey, HitMode, KeyModifiers, NodeId, PointerButton, PointerEventPayload,
    PointerHitTarget, PointerPhase, RecordPayload, SchemaId, ShortcutDecl, ShortcutKey, WheelEventPayload, WheelUnit,
    wire,
};

const CANARY: &str = "CANARY-7f3a91c2";

#[test]
fn pointer_event_round_trips_and_enforces_schema_finite_trailing_depth() {
    let hit_target = PointerHitTarget::new(
        NodeId::new("drop-slot"),
        vec!["track-1".into(), "clip-4".into()],
        0.25,
        0.75,
        30.0,
        45.0,
        120.0,
        60.0,
    )
    .unwrap();
    assert_eq!(hit_target.node().as_str(), "drop-slot");
    assert_eq!(hit_target.items(), &["track-1", "clip-4"]);
    assert_eq!(hit_target.x(), 0.25);
    assert_eq!(hit_target.y(), 0.75);
    assert_eq!(hit_target.local_x(), 30.0);
    assert_eq!(hit_target.local_y(), 45.0);
    assert_eq!(hit_target.width(), 120.0);
    assert_eq!(hit_target.height(), 60.0);

    let payload = PointerEventPayload::new(
        PointerPhase::Down,
        PointerButton::Secondary,
        120.5,
        84.25,
        12.5,
        4.25,
        240.0,
        160.0,
        KeyModifiers { shift: true, ctrl: false, alt: true, meta: false },
        310.5,
        192.25,
        true,
        Some(hit_target.clone()),
    )
    .unwrap();

    let encoded = wire::encode_pointer_event(&payload).unwrap();
    assert_eq!(encoded.schema.as_str(), PointerEventPayload::SCHEMA_NAME);
    let decoded = wire::decode_pointer_event(&encoded).unwrap();
    assert_eq!(decoded, payload);
    assert_eq!(decoded.surface_x(), 310.5);
    assert_eq!(decoded.surface_y(), 192.25);
    assert!(decoded.over_surface());
    assert_eq!(decoded.target(), Some(&hit_target));

    // Every phase and button arm round-trips cleanly with target = None and over_surface = false.
    for phase in [PointerPhase::Down, PointerPhase::Move, PointerPhase::Up, PointerPhase::Cancel] {
        for button in [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle] {
            let p = PointerEventPayload::new(
                phase,
                button,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                1.0,
                KeyModifiers::NONE,
                -10.0,
                -20.0,
                false,
                None,
            )
            .unwrap();
            let rp = wire::encode_pointer_event(&p).unwrap();
            let d = wire::decode_pointer_event(&rp).unwrap();
            assert_eq!(d, p);
            assert!(!d.over_surface());
            assert_eq!(d.target(), None);
        }
    }

    // Wrong schema is refused.
    let bad_schema = RecordPayload {
        schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME),
        bytes: encoded.bytes.clone(),
    };
    assert!(wire::decode_pointer_event(&bad_schema).is_err());

    // Empty bytes refused.
    let empty = RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: vec![] };
    assert!(wire::decode_pointer_event(&empty).is_err());

    // Trailing bytes refused.
    let mut trailing = encoded.bytes.clone();
    trailing.push(0x00);
    let with_trailing = RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: trailing };
    let err = wire::decode_pointer_event(&with_trailing).unwrap_err().to_string();
    assert!(err.contains("trailing"), "unexpected error: {err}");

    // Deeply nested (> 256 containers) refused.
    let mut deep = vec![0x91; 257];
    deep.push(0xc0);
    let deep_rp = RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: deep };
    assert!(wire::decode_pointer_event(&deep_rp).is_err());

    // Non-finite floats refused on constructor, wire::decode_pointer_event, and direct rmp_serde::from_slice.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, bad, 0.0, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, bad, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, bad, 0.0, 1.0, 1.0, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, bad, 1.0, 1.0, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, bad, 1.0, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, 1.0, bad, KeyModifiers::NONE, 0.0, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE, bad, 0.0, true, None).is_err());
        assert!(PointerEventPayload::new(PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE, 0.0, bad, true, None).is_err());

        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], bad, 0.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], 0.0, bad, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], 0.0, 0.0, bad, 0.0, 1.0, 1.0).is_err());
        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], 0.0, 0.0, 0.0, bad, 1.0, 1.0).is_err());
        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], 0.0, 0.0, 0.0, 0.0, bad, 1.0).is_err());
        assert!(PointerHitTarget::new(NodeId::new("t"), vec![], 0.0, 0.0, 0.0, 0.0, 1.0, bad).is_err());

        // Construct raw MessagePack bytes for a 13-slot PointerEventPayload carrying a non-finite float64 in slot 2 (`x`).
        let raw_bad_f64 = rmp_serde::to_vec(&(
            PointerPhase::Down,
            PointerButton::Primary,
            bad,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            KeyModifiers::NONE,
            0.0_f64,
            0.0_f64,
            true,
            Option::<PointerHitTarget>::None,
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<PointerEventPayload>(&raw_bad_f64).is_err());
        let bad_rp = RecordPayload { schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME), bytes: raw_bad_f64 };
        assert!(wire::decode_pointer_event(&bad_rp).is_err());

        // Non-finite surface_x in slot 9 refused on raw decode.
        let raw_bad_surface_x = rmp_serde::to_vec(&(
            PointerPhase::Down,
            PointerButton::Primary,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            KeyModifiers::NONE,
            bad,
            0.0_f64,
            true,
            Option::<PointerHitTarget>::None,
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<PointerEventPayload>(&raw_bad_surface_x).is_err());

        // Non-finite target coordinate in slot 12 refused on raw decode.
        let raw_bad_target = rmp_serde::to_vec(&(
            PointerPhase::Down,
            PointerButton::Primary,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            KeyModifiers::NONE,
            0.0_f64,
            0.0_f64,
            true,
            Some(("drop", Vec::<String>::new(), bad, 0.0_f64, 0.0_f64, 0.0_f64, 1.0_f64, 1.0_f64)),
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<PointerEventPayload>(&raw_bad_target).is_err());

        // Also reject MessagePack float32 NaN/Inf directly on rmp_serde::from_slice.
        let raw_bad_f32 = rmp_serde::to_vec(&(
            PointerPhase::Down,
            PointerButton::Primary,
            bad as f32,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            KeyModifiers::NONE,
            0.0_f64,
            0.0_f64,
            true,
            Option::<PointerHitTarget>::None,
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<PointerEventPayload>(&raw_bad_f32).is_err());
    }

    // -0.0 bit-pattern and getter round-trip preserved.
    let neg_zero = PointerEventPayload::new(
        PointerPhase::Move,
        PointerButton::Middle,
        -0.0,
        0.0,
        -0.0,
        0.0,
        10.0,
        20.0,
        KeyModifiers::NONE,
        -0.0,
        0.0,
        true,
        None,
    )
    .unwrap();
    let neg_rp = wire::encode_pointer_event(&neg_zero).unwrap();
    let neg_decoded = wire::decode_pointer_event(&neg_rp).unwrap();
    assert_eq!(neg_decoded.phase(), PointerPhase::Move);
    assert_eq!(neg_decoded.button(), PointerButton::Middle);
    assert_eq!(neg_decoded.x().to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neg_decoded.local_x().to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neg_decoded.surface_x().to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neg_decoded.width(), 10.0);
    assert_eq!(neg_decoded.height(), 20.0);
    assert_eq!(neg_decoded.modifiers(), KeyModifiers::NONE);
    assert!(neg_decoded.over_surface());
    assert_eq!(neg_decoded.target(), None);
}

#[test]
fn hit_mode_all_arms_round_trip_and_default_is_auto() {
    assert_eq!(HitMode::default(), HitMode::Auto);
    for (idx, mode) in [HitMode::Auto, HitMode::Ignore, HitMode::DropTarget].into_iter().enumerate() {
        let bytes = rmp_serde::to_vec(&mode).unwrap();
        assert_eq!(bytes, [0x92, idx as u8, 0x90]);
        assert_eq!(rmp_serde::from_slice::<HitMode>(&bytes).unwrap(), mode);
    }
    assert!(rmp_serde::from_slice::<HitMode>(&[0x92, 0x03, 0x90]).is_err());
}

#[test]
fn wheel_event_round_trips_and_enforces_schema_finite_trailing_depth() {
    let payload = WheelEventPayload::new(
        10.0,
        20.0,
        5.0,
        6.0,
        100.0,
        200.0,
        -1.5,
        3.25,
        WheelUnit::Lines,
        KeyModifiers { shift: false, ctrl: true, alt: false, meta: true },
    )
    .unwrap();

    let encoded = wire::encode_wheel_event(&payload).unwrap();
    assert_eq!(encoded.schema.as_str(), WheelEventPayload::SCHEMA_NAME);
    assert_eq!(wire::decode_wheel_event(&encoded).unwrap(), payload);

    for unit in [WheelUnit::Units, WheelUnit::Lines] {
        let p = WheelEventPayload::new(0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, -2.0, unit, KeyModifiers::NONE).unwrap();
        let rp = wire::encode_wheel_event(&p).unwrap();
        assert_eq!(wire::decode_wheel_event(&rp).unwrap(), p);
    }

    // Wrong schema refused.
    let bad_schema = RecordPayload {
        schema: SchemaId::new(PointerEventPayload::SCHEMA_NAME),
        bytes: encoded.bytes.clone(),
    };
    assert!(wire::decode_wheel_event(&bad_schema).is_err());

    // Trailing bytes refused.
    let mut trailing = encoded.bytes.clone();
    trailing.push(0xc0);
    let with_trailing = RecordPayload { schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME), bytes: trailing };
    assert!(wire::decode_wheel_event(&with_trailing).is_err());

    // Deeply nested refused.
    let mut deep = vec![0x91; 257];
    deep.push(0xc0);
    let deep_rp = RecordPayload { schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME), bytes: deep };
    assert!(wire::decode_wheel_event(&deep_rp).is_err());

    // Non-finite floats refused on constructor, wire::decode_wheel_event, and direct rmp_serde::from_slice.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(WheelEventPayload::new(0.0, 0.0, 0.0, 0.0, 1.0, 1.0, bad, 0.0, WheelUnit::Units, KeyModifiers::NONE).is_err());
        assert!(WheelEventPayload::new(0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, bad, WheelUnit::Units, KeyModifiers::NONE).is_err());

        let raw_bad_f64 = rmp_serde::to_vec(&(
            0.0_f64,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            0.0_f64,
            bad,
            WheelUnit::Units,
            KeyModifiers::NONE,
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<WheelEventPayload>(&raw_bad_f64).is_err());
        let bad_rp = RecordPayload { schema: SchemaId::new(WheelEventPayload::SCHEMA_NAME), bytes: raw_bad_f64 };
        assert!(wire::decode_wheel_event(&bad_rp).is_err());

        let raw_bad_f32 = rmp_serde::to_vec(&(
            0.0_f64,
            0.0_f64,
            0.0_f64,
            0.0_f64,
            1.0_f64,
            1.0_f64,
            0.0_f64,
            bad as f32,
            WheelUnit::Units,
            KeyModifiers::NONE,
        ))
        .unwrap();
        assert!(rmp_serde::from_slice::<WheelEventPayload>(&raw_bad_f32).is_err());
    }

    // -0.0 bit-pattern and getter round-trip preserved.
    let neg_zero = WheelEventPayload::new(
        0.0,
        0.0,
        0.0,
        0.0,
        10.0,
        20.0,
        -0.0,
        -0.0,
        WheelUnit::Units,
        KeyModifiers::NONE,
    )
    .unwrap();
    let neg_rp = wire::encode_wheel_event(&neg_zero).unwrap();
    let neg_decoded = wire::decode_wheel_event(&neg_rp).unwrap();
    assert_eq!(neg_decoded.delta_x().to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neg_decoded.delta_y().to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neg_decoded.x(), 0.0);
    assert_eq!(neg_decoded.y(), 0.0);
    assert_eq!(neg_decoded.local_x(), 0.0);
    assert_eq!(neg_decoded.local_y(), 0.0);
    assert_eq!(neg_decoded.width(), 10.0);
    assert_eq!(neg_decoded.height(), 20.0);
    assert_eq!(neg_decoded.unit(), WheelUnit::Units);
    assert_eq!(neg_decoded.modifiers(), KeyModifiers::NONE);
}

#[test]
fn char_key_and_function_key_single_door_validation_on_ctor_and_serde() {
    // Valid CharKey scalars: ASCII, non-ASCII BMP, non-BMP emoji.
    for valid in ["a", "Z", "0", "/", "é", "Ω", "😀"] {
        let k = CharKey::new(valid).unwrap();
        assert_eq!(k.as_str(), valid);
        let bytes = rmp_serde::to_vec(&k).unwrap();
        let decoded: CharKey = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded, k);
    }

    // Invalid CharKey scalars: empty, multi-char, space, C0/DEL/C1 controls, canary.
    for invalid in ["", " ", "ab", "a ", "\0", "\n", "\r", "\t", "\x1f", "\x7f", "\u{0080}", "\u{009f}", CANARY] {
        let err = CharKey::new(invalid).unwrap_err();
        assert_eq!(err.domain(), "CharKey");
        assert!(!err.to_string().contains(CANARY));

        // Same refusal through serde Deserialize.
        let raw = rmp_serde::to_vec(&(invalid,)).unwrap();
        let de_err = rmp_serde::from_slice::<CharKey>(&raw).unwrap_err().to_string();
        assert!(de_err.contains("CharKey"), "{invalid:?}: {de_err}");
        assert!(!de_err.contains(CANARY), "{invalid:?}: {de_err}");
    }

    // Valid FunctionKey 1..=24.
    for n in 1..=24 {
        let f = FunctionKey::new(Count::new(n).unwrap()).unwrap();
        assert_eq!(f.get(), n);
        assert_eq!(f.number(), Count::new(n).unwrap());
        let bytes = rmp_serde::to_vec(&f).unwrap();
        let decoded: FunctionKey = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded, f);
    }

    // Out-of-range FunctionKey refused on ctor and serde.
    for bad in [-1, 0, 25, 100, i32::MAX] {
        let err = FunctionKey::from_number(bad).unwrap_err();
        assert_eq!(err.domain(), "FunctionKey");
        let raw = rmp_serde::to_vec(&(bad,)).unwrap();
        let de_err = rmp_serde::from_slice::<FunctionKey>(&raw).unwrap_err().to_string();
        assert!(de_err.contains("FunctionKey"), "{bad}: {de_err}");
    }
}

#[test]
fn shortcut_decl_all_seventeen_keys_round_trip() {
    let keys = vec![
        ShortcutKey::Space,
        ShortcutKey::Enter,
        ShortcutKey::Escape,
        ShortcutKey::Left,
        ShortcutKey::Right,
        ShortcutKey::Up,
        ShortcutKey::Down,
        ShortcutKey::Home,
        ShortcutKey::End,
        ShortcutKey::PageUp,
        ShortcutKey::PageDown,
        ShortcutKey::Backspace,
        ShortcutKey::Delete,
        ShortcutKey::Insert,
        ShortcutKey::Tab,
        ShortcutKey::F(FunctionKey::from_number(1).unwrap()),
        ShortcutKey::Char(CharKey::from_char('x').unwrap()),
    ];
    for (idx, key) in keys.into_iter().enumerate() {
        let decl = ShortcutDecl {
            key,
            modifiers: KeyModifiers { shift: idx % 2 == 1, ctrl: idx % 3 == 0, alt: false, meta: false },
            command: CommandId::new("go"),
            allow_repeat: idx % 2 == 0,
        };
        let bytes = rmp_serde::to_vec(&decl).unwrap();
        let decoded: ShortcutDecl = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded, decl);
    }
}
