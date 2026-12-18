use fls_board_contracts::forensics::{
    CrashRecord, ResetCause, TransitionEntry, CRASH_MAGIC, CRASH_WIRE_SIZE, TRANSITION_RING_CAP,
};
use fls_board_contracts::link::{decode_frame, encode_frame, LinkError};
use fls_board_contracts::storage::{
    FlashPartitionMap, LayoutError, PartitionSpan, ESP32S3_FLASH_MAP, NUCLEO_U545_FLASH_MAP,
    PICO2W_FLASH_MAP,
};
use fls_board_contracts::uid::ChipUid;

#[test]
fn all_three_board_flash_maps_pass_assert_layout() {
    let cases = [
        ("pico2w", PICO2W_FLASH_MAP, 2 * 1024 * 1024, 4096),
        ("esp32s3", ESP32S3_FLASH_MAP, 4 * 1024 * 1024, 4096),
        ("nucleo_u545", NUCLEO_U545_FLASH_MAP, 512 * 1024, 8192),
    ];

    for (expected_board, map, expected_flash, expected_erase) in cases {
        assert_eq!(map.board, expected_board);
        assert_eq!(map.flash_size, expected_flash);
        assert_eq!(map.erase_size, expected_erase);
        assert_eq!(
            map.assert_layout(),
            Ok(()),
            "flash map for {expected_board} failed assert_layout"
        );
        assert!(
            map.kv.sector_count(map.erase_size) >= 2,
            "{expected_board} kv partition must hold >= 2 erase pages"
        );
        assert!(
            map.smcb.sector_count(map.erase_size) >= 1,
            "{expected_board} smcb slot must hold >= 1 erase sector"
        );
        for span in map.partitions() {
            assert!(span.end().unwrap() <= map.flash_size);
        }
    }
}

#[test]
fn overlapping_or_unaligned_flash_map_fails_assert_layout() {
    let mut overlap = PICO2W_FLASH_MAP;
    overlap.smcb = PartitionSpan {
        name: "smcb",
        offset: overlap.kv.offset + 4096,
        size: 4096,
    };
    assert!(matches!(
        overlap.assert_layout(),
        Err(LayoutError::Overlap { .. })
    ));

    let mut unaligned = NUCLEO_U545_FLASH_MAP;
    unaligned.smcb = PartitionSpan {
        name: "smcb",
        offset: unaligned.smcb.offset + 4096,
        size: 4096,
    };
    assert!(matches!(
        unaligned.assert_layout(),
        Err(LayoutError::OutOfBounds(_)) | Err(LayoutError::UnalignedPartition(_))
    ));

    let mut unaligned_mid = PICO2W_FLASH_MAP;
    unaligned_mid.kv = PartitionSpan {
        name: "kv",
        offset: unaligned_mid.kv.offset + 512,
        size: 8192,
    };
    assert_eq!(
        unaligned_mid.assert_layout(),
        Err(LayoutError::UnalignedPartition("kv"))
    );

    let mut too_few_kv_pages = PICO2W_FLASH_MAP;
    too_few_kv_pages.kv.size = 4096;
    assert_eq!(
        too_few_kv_pages.assert_layout(),
        Err(LayoutError::InsufficientKvSectors {
            required: 2,
            actual: 1
        })
    );

    let zero_erase = FlashPartitionMap {
        erase_size: 0,
        ..PICO2W_FLASH_MAP
    };
    assert_eq!(zero_erase.assert_layout(), Err(LayoutError::ZeroEraseSize));
}

#[test]
fn crash_record_roundtrips_with_crc_and_rejects_corrupt_magic_or_crc() {
    // 1. Cold-boot uninitialized garbage returns None.
    let cold_garbage = [0xA5u8; CRASH_WIRE_SIZE];
    assert!(CrashRecord::decode(&cold_garbage).is_none());

    // 2. Recorded panic + 16-entry transition ring decodes cleanly after simulated reboot.
    let mut rec = CrashRecord::new(ResetCause::Watchdog);
    rec.boot_count = 7;
    rec.state_code = 0x0002_0004;
    for i in 0..20u16 {
        rec.push_transition(TransitionEntry {
            stamp_ms: 1000 + u32::from(i) * 25,
            from_state: i,
            to_state: i + 1,
            event_id: i + 100,
            _reserved: 0,
        });
    }
    rec.record_panic("i2c bus wedged in sensing");
    assert_eq!(rec.magic, CRASH_MAGIC);
    assert_eq!(rec.ring_len as usize, TRANSITION_RING_CAP);

    let mut retained_ram = [0u8; CRASH_WIRE_SIZE];
    rec.encode(&mut retained_ram);

    let decoded = CrashRecord::decode(&retained_ram).expect("valid retained crash record");
    assert_eq!(decoded.magic, CRASH_MAGIC);
    assert_eq!(decoded.reset_cause, ResetCause::Panic);
    assert!(decoded.valid_panic);
    assert_eq!(decoded.boot_count, 7);
    assert_eq!(decoded.state_code, 0x0002_0004);
    assert_eq!(decoded.panic_str(), "i2c bus wedged in sensing");

    let ring = decoded.ordered_transitions();
    assert_eq!(ring.len(), TRANSITION_RING_CAP);
    // Earliest 4 (0..4) were overwritten; 4..20 remain in chronological order.
    assert_eq!(ring[0].from_state, 4);
    assert_eq!(ring[15].from_state, 19);

    // 3. Single flipped bit anywhere in payload or CRC invalidates decode.
    let mut bit_flipped = retained_ram;
    bit_flipped[42] ^= 0x01;
    assert!(CrashRecord::decode(&bit_flipped).is_none());

    let mut bad_crc = retained_ram;
    bad_crc[CRASH_WIRE_SIZE - 1] ^= 0x80;
    assert!(CrashRecord::decode(&bad_crc).is_none());

    let mut bad_magic = retained_ram;
    bad_magic[0] ^= 0x01;
    assert!(CrashRecord::decode(&bad_magic).is_none());

    // 4. Clearing retained buffer invalidates subsequent boot reads.
    CrashRecord::clear_in(&mut retained_ram);
    assert!(CrashRecord::decode(&retained_ram).is_none());
}

#[test]
fn chip_uid_formats_lowercase_hex_and_enforces_bound() {
    let uid = ChipUid::from_bytes(&[0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x23]).unwrap();
    assert_eq!(uid.to_hex().as_str(), "deadbeef0123");
    assert!(ChipUid::from_bytes(&[0xAA; 17]).is_err());
}

#[test]
fn cobs_crc_link_frame_roundtrips_and_rejects_corruption() {
    let payload = b"hello-node-link";
    let mut wire = [0u8; 64];
    let n = encode_frame(payload, &mut wire).expect("encode link frame");
    assert_eq!(wire[n - 1], 0x00, "COBS packet ends with 0x00 delimiter");

    let mut out = [0u8; 64];
    let decoded_len = decode_frame(&wire[..n - 1], &mut out).expect("decode link frame");
    assert_eq!(&out[..decoded_len], payload);

    let mut corrupt = wire;
    corrupt[2] ^= 0x01;
    assert_eq!(
        decode_frame(&corrupt[..n - 1], &mut out),
        Err(LinkError::CrcMismatch)
    );
}
