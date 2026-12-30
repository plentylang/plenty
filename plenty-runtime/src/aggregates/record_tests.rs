use super::*;

static INTEGER: Type = Type {
    kind: b'4',
    affine: false,
    reflexive: true,
    inline_range: false,
    inline_bytes: 0,
    key: None,
    value: None,
    name: "",
    variants: &[],
    drop: None,
    wrapper: None,
    plan: None,
    redacted: false,
    transparent: false,
    keyed: 0,
    decimal_key: false,
    debug: None,
    display: None,
    selected_debug: None,
    compare: None,
    replaces_equality: false,
    ownerless: false,
    quantity: None,
    finite: None,
    destroy: None,
    array: None,
};
static WIDE: Type = Type {
    kind: b'v',
    inline_bytes: 64,
    ..INTEGER
};
static RANGE: Type = Type {
    kind: b'R',
    ..INTEGER
};
#[cfg(feature = "allocation-checks")]
static EMPTY: Type = Type {
    kind: b'C',
    ..INTEGER
};

#[cfg(feature = "allocation-checks")]
#[test]
fn copy_failure_clears_mixed_width_fields_without_consuming_source() {
    unsafe extern "C" fn destroy(header: *mut Header) {
        unsafe { plenty_box_destroy(header, &BOX) }
    }
    static BOX: Type = Type {
        kind: b'O',
        affine: true,
        key: Some(&INTEGER),
        destroy: Some(destroy),
        array: None,
        ..INTEGER
    };
    static TUPLE: Type = Type {
        kind: b'B',
        affine: true,
        variants: &[Variant {
            name: "",
            fields: &[&BOX, &WIDE, &BOX, &EMPTY, &BOX],
        }],
        ..INTEGER
    };
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::accounting::fail_after(None);
        }
    }
    // SAFETY: fields own their boxes, and the synthetic WIDE slot reserves its payload
    // without embedded pointers. EMPTY has no payload, but still has a value slot.
    unsafe {
        let mut source = [0u128; 9];
        for index in [0, 6, 8] {
            source[index] = try_box_new(&BOX, 42).unwrap() as u128;
        }
        source[1] = 17;
        for budget in 0..3 {
            let mut copy = source;
            let mut value = copy.as_mut_ptr() as u128;
            let result = {
                let _restore = Restore;
                crate::accounting::fail_after(Some(budget));
                try_copy_into(&mut value, &TUPLE, CopyDestination::Ordinary)
            };
            assert_eq!(result, Err(AllocError::OutOfMemory));
            assert_eq!(value, 0);
            for index in [0, 1, 6, 7, 8] {
                assert_eq!(copy[index], 0);
            }
            for index in [0, 6, 8] {
                let boxed = source[index] as *const Boxed;
                assert_eq!(std::ptr::addr_of!((*boxed).slot).cast::<u128>().read(), 42);
            }
        }
        release(source.as_mut_ptr() as u128, &TUPLE);
    }
}

#[test]
fn record_slots_cover_variable_widths_and_class_state() {
    static FIELDS: &[&Type] = &[&INTEGER, &WIDE, &RANGE, &INTEGER];
    static CLASS: &[Variant] = &[
        Variant {
            name: "a",
            fields: &[&INTEGER],
        },
        Variant {
            name: "b",
            fields: &[&WIDE],
        },
        Variant {
            name: "c",
            fields: &[&RANGE],
        },
        Variant {
            name: "d",
            fields: &[&INTEGER],
        },
    ];
    for fields in [Fields::Variant(FIELDS), Fields::Class(CLASS)] {
        for state in [false, true] {
            let mut storage = [0u128; 11];
            let record = Record {
                fields,
                base: storage.as_mut_ptr(),
                state,
            };
            assert_eq!(record.words(), 10 + usize::from(state));
            for ((slot, ty), (offset, expected)) in
                record.slots().zip([0, 1, 6, 9].into_iter().zip(FIELDS))
            {
                assert!(!slot.flat);
                assert_eq!(
                    slot.at,
                    storage
                        .as_mut_ptr()
                        .wrapping_add(offset + usize::from(state))
                );
                assert!(std::ptr::eq(ty, *expected));
            }
            assert_eq!(record.slots().count(), 4);
            assert_eq!(
                record.slots().nth(2).unwrap().0.at,
                storage.as_mut_ptr().wrapping_add(6 + usize::from(state))
            );
        }
    }
    for fields in [Fields::Variant(&[]), Fields::Class(&[])] {
        let record = Record {
            fields,
            base: std::ptr::null_mut(),
            state: false,
        };
        assert_eq!(record.words(), 0);
        assert_eq!(record.slots().count(), 0);
    }
}

#[test]
fn scalar_fields_share_a_word_without_touching_neighbors() {
    static BYTE: Type = Type {
        kind: b'1',
        ..INTEGER
    };
    static HALF: Type = Type {
        kind: b'6',
        ..INTEGER
    };
    static FIELDS: &[Variant] = &[
        Variant {
            name: "a",
            fields: &[&BYTE],
        },
        Variant {
            name: "b",
            fields: &[&BYTE],
        },
        Variant {
            name: "c",
            fields: &[&HALF],
        },
        Variant {
            name: "d",
            fields: &[&INTEGER],
        },
    ];
    let mut storage = [u128::MAX; 3];
    let record = Record {
        fields: Fields::Class(FIELDS),
        state: true,
        base: storage.as_mut_ptr(),
    };
    assert_eq!(record.bytes(), 32);
    let base = storage.as_mut_ptr().cast::<u8>();
    for ((field, ty), offset) in record.slots().zip([16, 17, 18, 24]) {
        assert_eq!(field.at.cast::<u8>(), base.wrapping_add(offset));
        // SAFETY: each descriptor names a naturally aligned field in storage.
        unsafe {
            field.clear(ty);
            assert!(field.is_clear(ty));
        }
    }
    assert_eq!(storage, [u128::MAX, 0xffff_ffff_0000_0000, u128::MAX]);
    let (field, ty) = record.slot(1).unwrap();
    // SAFETY: the second field holds one signed byte.
    unsafe {
        field.write(0x80, ty);
        assert_eq!(field.read(), -128i64 as u64 as u128);
    }
    assert_eq!(storage[1], 0xffff_ffff_0000_8000);
}

#[test]
fn variant_records_store_class_records_flat() {
    // A class with a two-word record, such as three i64 fields.
    static POINT: Type = Type {
        kind: b'C',
        inline_bytes: 32,
        ..INTEGER
    };
    static FIELDS: &[&Type] = &[&POINT, &INTEGER, &POINT];
    let mut storage = [0u128; 5];
    let record = Record {
        fields: Fields::Variant(FIELDS),
        base: storage.as_mut_ptr(),
        state: false,
    };
    assert_eq!(record.words(), 5);
    let slots: Vec<_> = record
        .slots()
        .map(|(field, _)| (field.at, field.flat))
        .collect();
    let base = storage.as_mut_ptr();
    assert_eq!(
        slots,
        [
            (base, true),
            (base.wrapping_add(2), false),
            (base.wrapping_add(3), true)
        ]
    );
}

fn tuple_type(width: usize) -> Type {
    let fields = Box::leak(vec![&INTEGER; width].into_boxed_slice());
    Type {
        kind: b'B',
        name: "tuple[wide]",
        variants: Box::leak(vec![Variant { name: "", fields }].into_boxed_slice()),
        ..INTEGER
    }
}

#[test]
fn wide_tuple_equality_order_and_hash_reach_the_last_field() {
    let ty = tuple_type(1024);
    let mut left: Vec<u128> = (0..1024).collect();
    let mut right = left.clone();
    let a = left.as_mut_ptr() as u128;
    let b = right.as_mut_ptr() as u128;
    // SAFETY: both buffers contain all 1024 integer fields of this descriptor.
    unsafe {
        assert!(equal(a, b, &ty));
        assert_eq!(compare(a, b, &ty), Ordering::Equal);
        assert_eq!(
            hashing::hash_with_key(a, &ty, &[0; 16]),
            hashing::hash_with_key(b, &ty, &[0; 16])
        );
        right[1023] += 1;
        assert!(!equal(a, b, &ty));
        assert_eq!(compare(a, b, &ty), Ordering::Less);
        assert_ne!(
            hashing::hash_with_key(a, &ty, &[0; 16]),
            hashing::hash_with_key(b, &ty, &[0; 16])
        );
    }
}

/// Run optimized and single-threaded with --ignored --nocapture. No timing
/// thresholds: this is a reproducible scaling probe, not a CI performance gate.
#[test]
#[ignore = "manual wide-tuple scaling measurement"]
fn wide_tuple_traversal_benchmark() {
    use std::hint::black_box;
    use std::time::Instant;
    const REPEATS: usize = 1000;
    for width in [16, 64, 256, 1024] {
        let ty = tuple_type(width);
        let mut left = vec![42u128; width];
        let mut right = left.clone();
        let a = left.as_mut_ptr() as u128;
        let b = right.as_mut_ptr() as u128;
        let record = ty.record(a).unwrap();
        let start = Instant::now();
        for _ in 0..REPEATS {
            for i in 0..black_box(record.len()) {
                let offset: usize = (0..i).map(|j| black_box(record.ty(j)).slot_words()).sum();
                black_box(record.base.wrapping_add(offset));
            }
        }
        let old = start.elapsed();
        let start = Instant::now();
        for _ in 0..REPEATS {
            for (slot, ty) in black_box(&record).slots() {
                black_box((slot, ty));
            }
        }
        let new = start.elapsed();
        let start = Instant::now();
        for _ in 0..REPEATS {
            // SAFETY: buffers remain live with identical integer tuple layouts.
            unsafe {
                black_box(equal(black_box(a), black_box(b), &ty));
                black_box(hashing::hash_with_key(black_box(a), &ty, &[0; 16]));
            }
        }
        eprintln!(
            "width={width} iterations={REPEATS} legacy_offsets_us={} running_offsets_us={} hash_equal_us={}",
            old.as_micros(),
            new.as_micros(),
            start.elapsed().as_micros()
        );
    }
}

#[test]
fn packed_array_cleanup_preserves_unaligned_neighbor_bytes() {
    static BYTE: Type = Type {
        kind: b'5',
        ..INTEGER
    };
    static ARRAY: Type = Type {
        kind: b'a',
        inline_bytes: 16,
        key: Some(&BYTE),
        array: Some(&ArrayLayout {
            len: 3,
            stride: 1,
            rows: 0,
        }),
        ..INTEGER
    };
    let mut bytes = [0xa5u8; 8];
    bytes[1..4].copy_from_slice(&[1, 2, 3]);
    let record = ARRAY
        .record(bytes[1..].as_mut_ptr() as usize as u128)
        .unwrap();
    assert_eq!(record.bytes(), 3);
    assert_eq!(unsafe { record.slots().nth(2).unwrap().0.read() }, 3);
    assert!(unsafe { release_next_fields(record) }.is_none());
    assert_eq!(bytes, [0xa5, 0, 0, 0, 0xa5, 0xa5, 0xa5, 0xa5]);
}

#[test]
fn zero_width_array_record_retains_its_logical_element_count() {
    static EMPTY: Type = Type {
        kind: b'a',
        key: Some(&INTEGER),
        array: Some(&ArrayLayout {
            len: 0,
            stride: 8,
            rows: 0,
        }),
        ..INTEGER
    };
    static ARRAY: Type = Type {
        kind: b'a',
        key: Some(&EMPTY),
        array: Some(&ArrayLayout {
            len: 2,
            stride: 0,
            rows: 0,
        }),
        ..INTEGER
    };
    let record = ARRAY.record(0).unwrap();
    assert_eq!(record.len(), 2);
    assert_eq!(record.bytes(), 0);
    assert_eq!(record.slots().count(), 2);
}

#[test]
fn destructor_only_release_observes_state_and_skips_fields() {
    unsafe extern "C" fn count(receiver: *mut u128) {
        // SAFETY: the receiver is followed by the state and a scalar counter.
        unsafe {
            *receiver.add(2) += 1;
        }
    }
    static CLASS: Type = Type {
        kind: b'C',
        inline_bytes: 32,
        variants: &[Variant {
            name: "count",
            fields: &[&INTEGER],
        }],
        drop: Some(count),
        plan: Some(&Plan {
            strings: &[],
            only_strings: false,
            fixed: true,
            tag_bits: 0,
            hook_only: true,
            variant_copies: None,
        }),
        ..INTEGER
    };
    // SAFETY: storage includes the virtual receiver, state and counter.
    // Start armed with one observer. Only the owner runs the hook.
    let mut storage = [0u128, 3, 0];
    let base = storage.as_mut_ptr().wrapping_add(1) as u128;
    let record = CLASS.record(base).unwrap();
    unsafe {
        assert!(!record.begin_release(&CLASS));
        assert_eq!(storage, [0, 1, 0]);
        assert!(!record.begin_release(&CLASS));
        assert_eq!(storage, [0, 0, 1]);
        assert!(!record.begin_release(&CLASS));
        assert_eq!(storage, [0, 0, 1]);
        // Without proof, even an unarmed instance needs field cleanup.
        let fallback = Type {
            plan: None,
            ..CLASS
        };
        assert!(record.begin_release(&fallback));
    }
}
