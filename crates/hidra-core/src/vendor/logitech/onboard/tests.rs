use super::*;
use crate::session::ConfigChange;
use crate::test_support::{MockTransport, hidpp_reply};
use crate::vendor::logitech::hidpp::FEATURE_IROOT;

const SW_ID: u8 = 0x0A;
const DEV_IDX: u8 = 0x01;
const ONBOARD_IDX: u8 = 0x05;
const DPI_IDX: u8 = 0x06;
const EXT_RATE_IDX: u8 = 0x07;
const LEGACY_RATE_IDX: u8 = 0x08;

fn reply(feature_index: u8, function_id: u8, payload: &[u8]) -> Vec<u8> {
    hidpp_reply(DEV_IDX, feature_index, function_id, SW_ID, payload)
}

fn feature_lookup_reply(idx: u8) -> Vec<u8> {
    reply(FEATURE_IROOT, 0x00, &[idx])
}

fn build_desc_reply(
    memory_model_id: u8,
    profile_format_id: u8,
    macro_format_id: u8,
    slot_count: u8,
    sector_size: u16,
) -> Vec<u8> {
    let [sz_hi, sz_lo] = sector_size.to_be_bytes();
    reply(
        ONBOARD_IDX,
        0x00,
        &[
            memory_model_id,
            profile_format_id,
            macro_format_id,
            slot_count,
            0x00,
            0x00,
            0x00,
            sz_hi,
            sz_lo,
        ],
    )
}

fn build_sample_sector(size: usize, report_rate_byte: u8, default_dpi_idx: u8) -> Vec<u8> {
    let mut sector: Vec<u8> = (0..size).map(|i| (0xA0u8).wrapping_add(i as u8)).collect();
    sector[0x00] = report_rate_byte;
    sector[0x01] = default_dpi_idx;
    sector[0x02] = 0x00;
    // Populate 5 initial DPI slots (LE u16)
    let initial_dpis: [u16; 5] = [400, 800, 1200, 1600, 3200];
    for (i, dpi) in initial_dpis.iter().enumerate() {
        let offset = 0x03 + i * 2;
        sector[offset..offset + 2].copy_from_slice(&dpi.to_le_bytes());
    }
    let crc = crc16_ccitt(&sector[..size - 2]);
    sector[size - 2..].copy_from_slice(&crc.to_be_bytes());
    sector
}

fn is_onboard_write_frame(frame: &[u8]) -> bool {
    frame.len() >= 4 && frame[2] == ONBOARD_IDX && matches!(frame[3] >> 4, 0x06..=0x08)
}

#[test]
fn test_crc16_ccitt_known_vector() {
    assert_eq!(crc16_ccitt(b"123456789"), 0x29B1);
}

#[test]
fn test_save_onboard_reads_patches_crc_and_writes_preserving_other_bytes() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 4, 2); // 250 Hz, default slot index 2 (1200 DPI)
    let target_dpi: u16 = 2400;
    let target_rate_hz: u16 = 1000; // legacy rate param 1 -> byte 1

    let mut responses = vec![
        // Resolve 0x8100
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        // 0x8100 fn 0x00 getDescription
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        // 0x8100 fn 0x02 getOnboardMode -> Onboard (1)
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        // 0x8100 fn 0x04 getCurrentProfile -> slot 2
        Ok(reply(ONBOARD_IDX, 0x04, &2u16.to_be_bytes())),
        // Resolve 0x2201 DPI
        Ok(feature_lookup_reply(DPI_IDX)),
        // 0x2201 fn 0x02 getSensorDpi -> current 2400, default 800
        Ok(reply(DPI_IDX, 0x02, &[0x00, 0x09, 0x60, 0x03, 0x20])),
        // Resolve 0x8061 extended report rate -> absent
        Ok(feature_lookup_reply(0x00)),
        // Resolve 0x8060 legacy report rate -> present
        Ok(feature_lookup_reply(LEGACY_RATE_IDX)),
        // 0x8060 fn 0x01 getReportRate -> 1 ms (1000 Hz)
        Ok(reply(LEGACY_RATE_IDX, 0x01, &[1])),
    ];

    // 0x8100 fn 0x05 memoryRead chunks (32 bytes = 2 chunks of 16)
    for chunk in original_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }
    // 0x8100 fn 0x06 memoryAddrWrite ack
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    // 0x8100 fn 0x07 memoryWrite acks (2 chunks)
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    // 0x8100 fn 0x08 memoryWriteEnd ack
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    // Read-back verification of the patched sector
    let mut expected_sector = original_sector.clone();
    expected_sector[0x00] = (1000 / target_rate_hz) as u8;
    expected_sector[0x07..0x09].copy_from_slice(&target_dpi.to_le_bytes());
    let expected_crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&expected_crc.to_be_bytes());
    for chunk in expected_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }
    // Re-apply saved DPI via 0x2201 fn 0x03
    responses.push(Ok(feature_lookup_reply(DPI_IDX)));
    responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

    let mut transport = MockTransport::new(responses);
    let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None)
        .expect("save should succeed");

    assert_eq!(result.slot, 2);
    assert!(result.notes.is_empty());

    // Collect write frames
    let write_frames: Vec<&Vec<u8>> = transport
        .written
        .iter()
        .filter(|f| is_onboard_write_frame(f))
        .collect();
    assert_eq!(write_frames.len(), 4);

    // fn 0x06 memoryAddrWrite: sector_id=2, offset=0, length=32
    assert_eq!(write_frames[0][3] >> 4, 0x06);
    assert_eq!(
        u16::from_be_bytes([write_frames[0][4], write_frames[0][5]]),
        2
    );
    assert_eq!(
        u16::from_be_bytes([write_frames[0][6], write_frames[0][7]]),
        0
    );
    assert_eq!(
        u16::from_be_bytes([write_frames[0][8], write_frames[0][9]]),
        sector_size as u16
    );

    // fn 0x07 memoryWrite chunks
    let mut written_sector = Vec::new();
    for frame in &write_frames[1..3] {
        assert_eq!(frame[3] >> 4, 0x07);
        written_sector.extend_from_slice(&frame[4..20]);
    }
    assert_eq!(written_sector.len(), sector_size);

    // fn 0x08 memoryWriteEnd
    assert_eq!(write_frames[3][3] >> 4, 0x08);

    // Verify patched report rate byte and active DPI slot (index 2 -> offset 0x03 + 4 = 0x07)
    assert_eq!(written_sector[0x00], (1000 / target_rate_hz) as u8);
    assert_eq!(
        u16::from_le_bytes([written_sector[0x07], written_sector[0x08]]),
        target_dpi
    );

    // Verify untouched bytes match original sector
    for i in 0..sector_size - 2 {
        if i == 0x00 || i == 0x07 || i == 0x08 {
            continue;
        }
        assert_eq!(
            written_sector[i], original_sector[i],
            "unexpected modification at byte offset 0x{i:02X}"
        );
    }

    // Verify trailing CRC-16/CCITT
    let expected_crc = crc16_ccitt(&written_sector[..sector_size - 2]);
    let actual_crc = u16::from_be_bytes([
        written_sector[sector_size - 2],
        written_sector[sector_size - 1],
    ]);
    assert_eq!(actual_crc, expected_crc);
}

#[test]
fn test_save_onboard_rejects_unknown_memory_model_without_writing() {
    let responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(0x99, 0x99, 0x01, 3, 256)),
    ];
    let mut transport = MockTransport::new(responses);
    let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
    assert!(matches!(
        err,
        SessionError::UnsupportedDevice { .. } | SessionError::Protocol(_)
    ));
    assert!(
        !transport.written.iter().any(|f| is_onboard_write_frame(f)),
        "must not emit any 0x8100 write frames"
    );
}

#[test]
fn test_save_onboard_rejects_zero_or_out_of_range_slot() {
    for bad_slot in [0u16, 4u16] {
        let responses = vec![
            Ok(feature_lookup_reply(ONBOARD_IDX)),
            Ok(build_desc_reply(
                SUPPORTED_MEMORY_MODEL_ID,
                SUPPORTED_PROFILE_FORMAT_ID,
                0x01,
                3,
                32,
            )),
            Ok(reply(ONBOARD_IDX, 0x02, &[1])),
            Ok(reply(ONBOARD_IDX, 0x04, &bad_slot.to_be_bytes())),
        ];
        let mut transport = MockTransport::new(responses);
        let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
        assert!(matches!(err, SessionError::Protocol(_)));
        assert!(
            !transport.written.iter().any(|f| is_onboard_write_frame(f)),
            "must not emit any 0x8100 write frames for bad slot {bad_slot}"
        );
    }
}

#[test]
fn test_save_onboard_missing_0x8100_feature_returns_protocol_error() {
    let responses = vec![Ok(feature_lookup_reply(0x00))];
    let mut transport = MockTransport::new(responses);
    let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
    assert!(matches!(err, SessionError::Protocol(_)));
    assert!(
        !transport.written.iter().any(|f| is_onboard_write_frame(f)),
        "must not emit any 0x8100 write frames"
    );
}

#[test]
fn test_save_onboard_in_host_mode_still_writes_and_returns_note() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 2, 0);

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            2,
            sector_size as u16,
        )),
        // 0x8100 fn 0x02 getOnboardMode -> Host (2)
        Ok(reply(ONBOARD_IDX, 0x02, &[2])),
        // 0x8100 fn 0x04 getCurrentProfile -> slot 1
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        // Resolve 0x2201 DPI -> present
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(reply(DPI_IDX, 0x02, &[0x00, 0x06, 0x40, 0x03, 0x20])), // 1600 DPI
        // Resolve 0x8061 extended report rate -> present
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        // index 3 -> 1000 Hz
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    for chunk in original_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    let mut expected_sector = original_sector.clone();
    expected_sector[0x00] = 1; // 1000 Hz
    expected_sector[0x03..0x05].copy_from_slice(&1600u16.to_le_bytes());
    let expected_crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&expected_crc.to_be_bytes());
    for chunk in expected_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }
    // Re-apply saved DPI via 0x2201 fn 0x03
    responses.push(Ok(feature_lookup_reply(DPI_IDX)));
    responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

    let mut transport = MockTransport::new(responses);
    let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None)
        .expect("save should succeed");

    assert_eq!(result.slot, 1);
    assert!(
        result
            .notes
            .iter()
            .any(|n| n.contains("Onboard mode") && n.contains("other computers")),
        "expected Host mode advisory note, got: {:?}",
        result.notes
    );

    let write_frames: Vec<&Vec<u8>> = transport
        .written
        .iter()
        .filter(|f| is_onboard_write_frame(f))
        .collect();
    assert_eq!(write_frames.len(), 4);
    assert_eq!(write_frames[0][3] >> 4, 0x06);
    assert_eq!(write_frames[3][3] >> 4, 0x08);
}

#[test]
fn test_save_onboard_rejects_zero_or_tiny_sector_size_without_writing() {
    for sector_size in [0u16, 14u16] {
        let responses = vec![
            Ok(feature_lookup_reply(ONBOARD_IDX)),
            Ok(build_desc_reply(
                SUPPORTED_MEMORY_MODEL_ID,
                SUPPORTED_PROFILE_FORMAT_ID,
                0x01,
                2,
                sector_size,
            )),
        ];
        let mut transport = MockTransport::new(responses);
        let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
        assert!(matches!(err, SessionError::Protocol(_)));
        assert!(
            !transport.written.iter().any(|f| is_onboard_write_frame(f)),
            "must not emit any 0x8100 write frames for sector_size={sector_size}"
        );
    }
}

#[test]
fn test_save_onboard_rejects_corrupted_sector_crc_without_writing() {
    let sector_size = 32usize;
    let mut corrupted_sector = build_sample_sector(sector_size, 4, 2);
    let expected_crc = crc16_ccitt(&corrupted_sector[..sector_size - 2]);
    // Corrupt the trailing CRC byte
    corrupted_sector[sector_size - 1] ^= 0xFF;
    let actual_crc = u16::from_be_bytes([
        corrupted_sector[sector_size - 2],
        corrupted_sector[sector_size - 1],
    ]);

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(reply(ONBOARD_IDX, 0x04, &2u16.to_be_bytes())),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(reply(DPI_IDX, 0x02, &[0x00, 0x09, 0x60, 0x03, 0x20])),
        Ok(feature_lookup_reply(0x00)),
        Ok(feature_lookup_reply(LEGACY_RATE_IDX)),
        Ok(reply(LEGACY_RATE_IDX, 0x01, &[1])),
    ];
    for chunk in corrupted_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }

    let mut transport = MockTransport::new(responses);
    let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
    match err {
        SessionError::Protocol(msg) => {
            assert!(
                msg.contains(&format!("0x{expected_crc:04X}"))
                    && msg.contains(&format!("0x{actual_crc:04X}")),
                "expected CRC hex values in error message, got: {msg}"
            );
        }
        other => panic!("expected SessionError::Protocol, got: {other:?}"),
    }
    assert!(
        !transport.written.iter().any(|f| is_onboard_write_frame(f)),
        "must not emit any 0x8100 write frames on CRC mismatch"
    );
}

#[test]
fn test_save_onboard_rejects_unsupported_extended_polling_rate_without_writing() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 2, 0);

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            2,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(reply(DPI_IDX, 0x02, &[0x00, 0x06, 0x40, 0x03, 0x20])),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        // index 4 -> 2000 Hz
        Ok(reply(EXT_RATE_IDX, 0x01, &[4])),
    ];
    for chunk in original_sector.chunks(16) {
        responses.push(Ok(reply(ONBOARD_IDX, 0x05, chunk)));
    }

    let mut transport = MockTransport::new(responses);
    let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).unwrap_err();
    assert!(matches!(err, SessionError::Protocol(ref msg) if msg.contains("2000 Hz")));
    assert!(
        !transport.written.iter().any(|f| is_onboard_write_frame(f)),
        "must not emit any 0x8100 write frames for unsupported 2000 Hz rate"
    );
}

#[test]
fn test_save_onboard_profile_format_0x05_with_255_byte_sector_tail_aligned_read() {
    let sector_size = 255usize;
    let mut original_sector = build_sample_sector(sector_size, 2, 2);
    // Put a recognizable marker near the end of the sector (simulating UTF-16LE profile name).
    let marker = b"P\0R\0O\0F\0";
    original_sector[0x00A0..0x00A0 + marker.len()].copy_from_slice(marker);
    let orig_crc = crc16_ccitt(&original_sector[..sector_size - 2]);
    original_sector[sector_size - 2..].copy_from_slice(&orig_crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            PROFILE_FORMAT_ID_V5,
            0x01,
            1,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        Ok(feature_lookup_reply(DPI_IDX)),
        // current DPI = 3200 (0x0C80)
        Ok(reply(DPI_IDX, 0x02, &[0x00, 0x0C, 0x80, 0x03, 0x20])),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        // index 3 -> 1000 Hz
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    // 15 aligned 16-byte reads: offsets 0x00, 0x10, ..., 0xE0 (240 bytes)
    for chunk_idx in 0..15 {
        let start = chunk_idx * 16;
        responses.push(Ok(reply(
            ONBOARD_IDX,
            0x05,
            &original_sector[start..start + 16],
        )));
    }
    // Final tail-aligned read at offset 255 - 16 = 239 (0x00EF)
    responses.push(Ok(reply(
        ONBOARD_IDX,
        0x05,
        &original_sector[sector_size - 16..sector_size],
    )));
    // Write sequence: fn 0x06, 16 chunks of fn 0x07, fn 0x08
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    for _ in 0..16 {
        responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    }
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    let mut expected_sector_v5 = original_sector.clone();
    expected_sector_v5[PROFILE_OFFSET_REPORT_RATE] = 1;
    let active_dpi_off = PROFILE_OFFSET_DPI_SLOTS + 2 * 2;
    expected_sector_v5[active_dpi_off..active_dpi_off + 2].copy_from_slice(&3200u16.to_le_bytes());
    let expected_crc_v5 = crc16_ccitt(&expected_sector_v5[..sector_size - 2]);
    expected_sector_v5[sector_size - 2..].copy_from_slice(&expected_crc_v5.to_be_bytes());
    for chunk_idx in 0..15 {
        let start = chunk_idx * 16;
        responses.push(Ok(reply(
            ONBOARD_IDX,
            0x05,
            &expected_sector_v5[start..start + 16],
        )));
    }
    responses.push(Ok(reply(
        ONBOARD_IDX,
        0x05,
        &expected_sector_v5[sector_size - 16..sector_size],
    )));
    // Re-apply saved DPI via 0x2201 fn 0x03
    responses.push(Ok(feature_lookup_reply(DPI_IDX)));
    responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

    let mut transport = MockTransport::new(responses);
    let result =
        save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, None).expect("save format 0x05");
    assert_eq!(result.slot, 1);
    assert!(result.notes.is_empty());

    // Confirm the final fn 0x05 read used tail offset 0x00EF (239), never 0x00F0 (240).
    let read_offsets: Vec<u16> = transport
        .written
        .iter()
        .filter(|f| f[2] == ONBOARD_IDX && (f[3] >> 4) == 0x05)
        .map(|f| u16::from_be_bytes([f[6], f[7]]))
        .collect();
    // 16 initial reads + 16 read-back verification reads = 32 total.
    assert_eq!(read_offsets.len(), 32);
    assert_eq!(read_offsets[15], 0x00EF);
    assert_eq!(read_offsets[31], 0x00EF);

    // Verify memoryAddrWrite length is 255 bytes.
    let addr_write = transport
        .written
        .iter()
        .find(|f| f[2] == ONBOARD_IDX && (f[3] >> 4) == 0x06)
        .expect("memoryAddrWrite frame");
    assert_eq!(u16::from_be_bytes([addr_write[8], addr_write[9]]), 255);

    // Reconstruct the written 255-byte sector and verify patched fields + CRC + preserved bytes.
    let mut written_sector = Vec::new();
    for frame in transport
        .written
        .iter()
        .filter(|f| f[2] == ONBOARD_IDX && (f[3] >> 4) == 0x07)
    {
        written_sector.extend_from_slice(&frame[4..20]);
    }
    written_sector.truncate(sector_size);

    let mut expected = original_sector.clone();
    expected[PROFILE_OFFSET_REPORT_RATE] = 1; // 1000 Hz -> 1 ms
    let active_dpi_offset = PROFILE_OFFSET_DPI_SLOTS + 2 * 2;
    expected[active_dpi_offset..active_dpi_offset + 2].copy_from_slice(&3200u16.to_le_bytes());
    let expected_crc = crc16_ccitt(&expected[..sector_size - 2]);
    expected[sector_size - 2..].copy_from_slice(&expected_crc.to_be_bytes());

    assert_eq!(written_sector, expected);
    assert_eq!(
        &written_sector[0x00A0..0x00A0 + marker.len()],
        marker,
        "untouched profile name bytes must be preserved"
    );
}

fn build_dpi_range_reply(min: u16, step: u16, max: u16) -> Vec<u8> {
    let mut payload = vec![0x00];
    payload.extend_from_slice(&min.to_be_bytes());
    payload.extend_from_slice(&(0xE000 + step).to_be_bytes());
    payload.extend_from_slice(&max.to_be_bytes());
    reply(DPI_IDX, 0x01, &payload)
}

fn build_dpi_presets_reply(presets: &[u16]) -> Vec<u8> {
    let mut payload = vec![0x00];
    for p in presets {
        payload.extend_from_slice(&p.to_be_bytes());
    }
    reply(DPI_IDX, 0x01, &payload)
}

fn push_sector_read_responses(
    responses: &mut Vec<Result<Vec<u8>, crate::backend::TransportError>>,
    sector: &[u8],
) {
    let size = sector.len();
    let mut offset = 0usize;
    while offset < size {
        let remaining = size - offset;
        let read_offset = if remaining < 16 && size >= 16 {
            size - 16
        } else {
            offset
        };
        let chunk_end = (read_offset + 16).min(size);
        responses.push(Ok(reply(
            ONBOARD_IDX,
            0x05,
            &sector[read_offset..chunk_end],
        )));
        offset += 16.min(remaining);
    }
}

fn is_dpi_write_frame(frame: &[u8]) -> bool {
    frame.len() >= 4 && frame[2] == DPI_IDX && (frame[3] >> 4) == 0x03
}

#[test]
fn test_read_onboard_dpi_stages_decodes_disabled_slots_and_sanitizes_invalid_switched_idx() {
    let sector_size = 32usize;
    // Case 1: valid default_index=1, valid switched_index=3, 0x0000 and 0xFFFF disabled slots
    let mut sector_valid = build_sample_sector(sector_size, 1, 1);
    sector_valid[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 3;
    let raw_slots: [u16; 5] = [0x0000, 800, 0xFFFF, 1600, 3200];
    for (i, val) in raw_slots.iter().enumerate() {
        let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
        sector_valid[off..off + 2].copy_from_slice(&val.to_le_bytes());
    }
    let crc = crc16_ccitt(&sector_valid[..sector_size - 2]);
    sector_valid[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
    ];
    push_sector_read_responses(&mut responses, &sector_valid);

    let mut transport = MockTransport::new(responses);
    let stages = read_onboard_dpi_stages(&mut transport, DEV_IDX)
        .expect("read should succeed")
        .expect("stages should be Some");
    assert_eq!(
        stages.slots,
        vec![None, Some(800), None, Some(1600), Some(3200)]
    );
    assert_eq!(stages.default_index, 1);
    assert_eq!(stages.switched_index, Some(3));

    // Case 2: out-of-range switched_index (0xFF) sanitizes to None without dropping stages
    let mut sector_oor = sector_valid.clone();
    sector_oor[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 0xFF;
    let crc = crc16_ccitt(&sector_oor[..sector_size - 2]);
    sector_oor[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
    ];
    push_sector_read_responses(&mut responses, &sector_oor);

    let mut transport = MockTransport::new(responses);
    let stages = read_onboard_dpi_stages(&mut transport, DEV_IDX)
        .expect("read should succeed")
        .expect("stages should be Some");
    assert_eq!(
        stages.slots,
        vec![None, Some(800), None, Some(1600), Some(3200)]
    );
    assert_eq!(stages.default_index, 1);
    assert_eq!(stages.switched_index, None);

    // Case 3: switched_index pointing to a disabled slot (index 2 -> 0xFFFF) sanitizes to None
    let mut sector_disabled_sw = sector_valid.clone();
    sector_disabled_sw[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 2;
    let crc = crc16_ccitt(&sector_disabled_sw[..sector_size - 2]);
    sector_disabled_sw[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
    ];
    push_sector_read_responses(&mut responses, &sector_disabled_sw);

    let mut transport = MockTransport::new(responses);
    let stages = read_onboard_dpi_stages(&mut transport, DEV_IDX)
        .expect("read should succeed")
        .expect("stages should be Some");
    assert_eq!(
        stages.slots,
        vec![None, Some(800), None, Some(1600), Some(3200)]
    );
    assert_eq!(stages.default_index, 1);
    assert_eq!(stages.switched_index, None);
}

#[test]
fn test_read_onboard_dpi_stages_returns_none_for_unsupported_layout() {
    let responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(0x02, 0x09, 0x01, 3, 256)),
    ];
    let mut transport = MockTransport::new(responses);
    let result = read_onboard_dpi_stages(&mut transport, DEV_IDX).expect("should return Ok(None)");
    assert_eq!(result, None);
}

#[test]
fn test_read_onboard_dpi_stages_rejects_corrupted_crc() {
    let sector_size = 32usize;
    let mut sector = build_sample_sector(sector_size, 1, 0);
    sector[sector_size - 1] ^= 0x55;

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            1,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
    ];
    push_sector_read_responses(&mut responses, &sector);

    let mut transport = MockTransport::new(responses);
    let err = read_onboard_dpi_stages(&mut transport, DEV_IDX).unwrap_err();
    assert!(matches!(err, SessionError::Protocol(_)));
}

#[test]
fn test_save_onboard_with_dpi_stages_writes_all_slots_default_and_switched_atomically() {
    for (format_id, sector_size) in [
        (SUPPORTED_PROFILE_FORMAT_ID, 32usize),
        (PROFILE_FORMAT_ID_V5, 255usize),
    ] {
        let original_sector = build_sample_sector(sector_size, 2, 0);
        let new_stages = DpiStageConfig {
            slots: vec![Some(400), Some(800), None, Some(1600), Some(3200)],
            default_index: 1,
            switched_index: Some(0),
            has_cycle_control: true,
            has_shift_control: true,
        };

        let mut expected_sector = original_sector.clone();
        expected_sector[PROFILE_OFFSET_REPORT_RATE] = 1; // 1000 Hz
        expected_sector[PROFILE_OFFSET_DEFAULT_DPI_IDX] = 1;
        expected_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 0;
        let expected_vals: [u16; 5] = [400, 800, 0, 1600, 3200];
        for (i, val) in expected_vals.iter().enumerate() {
            let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
            expected_sector[off..off + 2].copy_from_slice(&val.to_le_bytes());
        }
        let expected_crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
        expected_sector[sector_size - 2..].copy_from_slice(&expected_crc.to_be_bytes());

        let chunk_count = sector_size.div_ceil(16);
        let mut responses = vec![
            Ok(feature_lookup_reply(ONBOARD_IDX)),
            Ok(build_desc_reply(
                SUPPORTED_MEMORY_MODEL_ID,
                format_id,
                0x01,
                1,
                sector_size as u16,
            )),
            Ok(reply(ONBOARD_IDX, 0x02, &[1])),
            // Constraints read via 0x2201 fn 0x01
            Ok(feature_lookup_reply(DPI_IDX)),
            Ok(build_dpi_range_reply(100, 50, 25600)),
            // Active slot read via 0x8100 fn 0x04
            Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
            // Polling rate read via 0x8061 -> 1000 Hz
            Ok(feature_lookup_reply(EXT_RATE_IDX)),
            Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
        ];
        push_sector_read_responses(&mut responses, &original_sector);
        responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
        for _ in 0..chunk_count {
            responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
        }
        responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
        push_sector_read_responses(&mut responses, &expected_sector);
        // Active slot DPI activation via 0x2201 fn 0x03
        responses.push(Ok(feature_lookup_reply(DPI_IDX)));
        responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

        let mut transport = MockTransport::new(responses);
        let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, Some(&new_stages))
            .expect("atomic multi-slot save should succeed");
        assert_eq!(result.slot, 1);

        let mut written_sector = Vec::new();
        for frame in transport
            .written
            .iter()
            .filter(|f| f[2] == ONBOARD_IDX && (f[3] >> 4) == 0x07)
        {
            written_sector.extend_from_slice(&frame[4..20]);
        }
        written_sector.truncate(sector_size);
        assert_eq!(written_sector, expected_sector, "format 0x{format_id:02X}");

        let dpi_writes: Vec<&Vec<u8>> = transport
            .written
            .iter()
            .filter(|f| is_dpi_write_frame(f))
            .collect();
        assert_eq!(dpi_writes.len(), 1);
        assert_eq!(
            u16::from_be_bytes([dpi_writes[0][5], dpi_writes[0][6]]),
            800
        );
    }
}

#[test]
fn test_save_onboard_with_dpi_stages_none_switched_preserves_original_byte() {
    let sector_size = 32usize;
    let mut original_sector = build_sample_sector(sector_size, 1, 0);
    let sentinel_switched = 0x04u8;
    original_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = sentinel_switched;
    let orig_crc = crc16_ccitt(&original_sector[..sector_size - 2]);
    original_sector[sector_size - 2..].copy_from_slice(&orig_crc.to_be_bytes());

    let new_stages = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1200), Some(1600), Some(3200)],
        default_index: 2,
        switched_index: None,
        has_cycle_control: true,
        has_shift_control: false,
    };

    let mut expected_sector = original_sector.clone();
    expected_sector[PROFILE_OFFSET_DEFAULT_DPI_IDX] = 2;
    // switched_index byte MUST remain 0x04
    let expected_crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&expected_crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            1,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(build_dpi_range_reply(100, 50, 25600)),
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    push_sector_read_responses(&mut responses, &original_sector);
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    push_sector_read_responses(&mut responses, &expected_sector);
    responses.push(Ok(feature_lookup_reply(DPI_IDX)));
    responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

    let mut transport = MockTransport::new(responses);
    save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, Some(&new_stages))
        .expect("save should succeed");

    let mut written_sector = Vec::new();
    for frame in transport
        .written
        .iter()
        .filter(|f| f[2] == ONBOARD_IDX && (f[3] >> 4) == 0x07)
    {
        written_sector.extend_from_slice(&frame[4..20]);
    }
    assert_eq!(
        written_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX],
        sentinel_switched
    );
}

#[test]
fn test_save_onboard_rejects_invalid_dpi_stages_without_writing() {
    let range_constraints = DpiConstraints {
        min: Some(100),
        max: Some(8000),
        step: Some(50),
        presets: Vec::new(),
    };
    let preset_constraints = DpiConstraints {
        min: Some(400),
        max: Some(3200),
        step: None,
        presets: vec![400, 800, 1600, 3200],
    };

    let invalid_cases = vec![
        (
            "zero active slots",
            DpiStageConfig {
                slots: vec![None, None, None, None, None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "wrong slot count",
            DpiStageConfig {
                slots: vec![Some(800), Some(1600)],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "default_index out of range",
            DpiStageConfig {
                slots: vec![Some(800), None, None, None, None],
                default_index: 5,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "default_index points to disabled slot",
            DpiStageConfig {
                slots: vec![Some(800), None, None, None, None],
                default_index: 1,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "switched_index out of range",
            DpiStageConfig {
                slots: vec![Some(800), None, None, None, None],
                default_index: 0,
                switched_index: Some(5),
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "switched_index points to disabled slot",
            DpiStageConfig {
                slots: vec![Some(800), None, None, None, None],
                default_index: 0,
                switched_index: Some(1),
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "DPI below min",
            DpiStageConfig {
                slots: vec![Some(50), None, None, None, None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "DPI above max",
            DpiStageConfig {
                slots: vec![Some(9000), None, None, None, None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "DPI off step",
            DpiStageConfig {
                slots: vec![Some(825), None, None, None, None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &range_constraints,
        ),
        (
            "DPI not in presets",
            DpiStageConfig {
                slots: vec![Some(1200), None, None, None, None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            },
            &preset_constraints,
        ),
    ];

    for (label, stages, constraints) in invalid_cases {
        let mut responses = vec![
            Ok(feature_lookup_reply(ONBOARD_IDX)),
            Ok(build_desc_reply(
                SUPPORTED_MEMORY_MODEL_ID,
                SUPPORTED_PROFILE_FORMAT_ID,
                0x01,
                1,
                32,
            )),
            Ok(reply(ONBOARD_IDX, 0x02, &[1])),
            Ok(feature_lookup_reply(DPI_IDX)),
        ];
        if constraints.presets.is_empty() {
            responses.push(Ok(build_dpi_range_reply(
                constraints.min.unwrap(),
                constraints.step.unwrap(),
                constraints.max.unwrap(),
            )));
        } else {
            responses.push(Ok(build_dpi_presets_reply(&constraints.presets)));
        }

        let mut transport = MockTransport::new(responses);
        let err = save_hidpp_onboard_profile(&mut transport, DEV_IDX, None, Some(&stages))
            .expect_err(&format!("case '{label}' must be rejected"));
        assert!(
            matches!(err, SessionError::Protocol(_)),
            "case '{label}' expected Protocol error, got {err:?}"
        );
        assert!(
            !transport.written.iter().any(|f| is_onboard_write_frame(f)),
            "case '{label}' must not emit any 0x8100 write frames"
        );
    }
}

#[test]
fn test_save_onboard_non_active_slot_does_not_overwrite_runtime_dpi() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 1, 0);
    let new_stages = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), None, None],
        default_index: 2,
        switched_index: Some(0),
        has_cycle_control: true,
        has_shift_control: true,
    };

    let mut expected_sector = original_sector.clone();
    expected_sector[PROFILE_OFFSET_DEFAULT_DPI_IDX] = 2;
    expected_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 0;
    let vals: [u16; 5] = [400, 800, 1600, 0, 0];
    for (i, v) in vals.iter().enumerate() {
        let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
        expected_sector[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    let crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(build_dpi_range_reply(100, 50, 25600)),
        // Active slot is 1, while requested_slot is Some(2)
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    push_sector_read_responses(&mut responses, &original_sector);
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    push_sector_read_responses(&mut responses, &expected_sector);

    let mut transport = MockTransport::new(responses);
    let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, Some(2), Some(&new_stages))
        .expect("save to non-active slot should succeed");
    assert_eq!(result.slot, 2);
    assert!(
        !transport.written.iter().any(|f| is_dpi_write_frame(f)),
        "must not overwrite runtime DPI when saving a non-active slot"
    );
}

#[test]
fn test_save_onboard_active_slot_activates_saved_default_dpi() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 1, 0);
    let new_stages = DpiStageConfig {
        slots: vec![Some(400), Some(1600), Some(3200), None, None],
        default_index: 1, // 1600 DPI
        switched_index: Some(0),
        has_cycle_control: true,
        has_shift_control: true,
    };

    let mut expected_sector = original_sector.clone();
    expected_sector[PROFILE_OFFSET_DEFAULT_DPI_IDX] = 1;
    expected_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 0;
    let vals: [u16; 5] = [400, 1600, 3200, 0, 0];
    for (i, v) in vals.iter().enumerate() {
        let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
        expected_sector[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    let crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        Ok(reply(ONBOARD_IDX, 0x02, &[1])),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(build_dpi_range_reply(100, 50, 25600)),
        // Active slot is 1, requested_slot is Some(1)
        Ok(reply(ONBOARD_IDX, 0x04, &1u16.to_be_bytes())),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    push_sector_read_responses(&mut responses, &original_sector);
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    push_sector_read_responses(&mut responses, &expected_sector);
    responses.push(Ok(feature_lookup_reply(DPI_IDX)));
    responses.push(Ok(reply(DPI_IDX, 0x03, &[])));

    let mut transport = MockTransport::new(responses);
    let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, Some(1), Some(&new_stages))
        .expect("save to active slot should succeed");
    assert_eq!(result.slot, 1);

    let dpi_writes: Vec<&Vec<u8>> = transport
        .written
        .iter()
        .filter(|f| is_dpi_write_frame(f))
        .collect();
    assert_eq!(dpi_writes.len(), 1);
    assert_eq!(
        u16::from_be_bytes([dpi_writes[0][5], dpi_writes[0][6]]),
        1600
    );
}

#[test]
fn test_save_onboard_explicit_slot_succeeds_when_host_mode_reports_active_slot_zero() {
    let sector_size = 32usize;
    let original_sector = build_sample_sector(sector_size, 1, 0);
    let new_stages = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), None, None],
        default_index: 1,
        switched_index: Some(0),
        has_cycle_control: true,
        has_shift_control: true,
    };

    let mut expected_sector = original_sector.clone();
    expected_sector[PROFILE_OFFSET_DEFAULT_DPI_IDX] = 1;
    expected_sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 0;
    let vals: [u16; 5] = [400, 800, 1600, 0, 0];
    for (i, v) in vals.iter().enumerate() {
        let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
        expected_sector[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    let crc = crc16_ccitt(&expected_sector[..sector_size - 2]);
    expected_sector[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            3,
            sector_size as u16,
        )),
        // Host mode (2)
        Ok(reply(ONBOARD_IDX, 0x02, &[2])),
        Ok(feature_lookup_reply(DPI_IDX)),
        Ok(build_dpi_range_reply(100, 50, 25600)),
        // fn 0x04 returns 0 in Host mode
        Ok(reply(ONBOARD_IDX, 0x04, &0u16.to_be_bytes())),
        Ok(feature_lookup_reply(EXT_RATE_IDX)),
        Ok(reply(EXT_RATE_IDX, 0x01, &[3])),
    ];
    push_sector_read_responses(&mut responses, &original_sector);
    responses.push(Ok(reply(ONBOARD_IDX, 0x06, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x07, &[])));
    responses.push(Ok(reply(ONBOARD_IDX, 0x08, &[])));
    push_sector_read_responses(&mut responses, &expected_sector);

    let mut transport = MockTransport::new(responses);
    let result = save_hidpp_onboard_profile(&mut transport, DEV_IDX, Some(1), Some(&new_stages))
        .expect("explicit slot save should succeed when fn 0x04 returns 0");
    assert_eq!(result.slot, 1);
    assert!(
        result.notes.iter().any(|n| n.contains("Host mode")),
        "expected Host mode advisory note, got: {:?}",
        result.notes
    );
    assert!(
        !transport.written.iter().any(|f| is_dpi_write_frame(f)),
        "must skip write_runtime_dpi when active slot is 0"
    );
}

#[test]
fn test_read_onboard_dpi_stages_host_mode_zero_slot_reads_single_profile_slot() {
    let sector_size = 32usize;
    let mut sector = build_sample_sector(sector_size, 1, 3);
    sector[PROFILE_OFFSET_SWITCHED_DPI_IDX] = 2;
    let vals: [u16; 5] = [450, 800, 3050, 6000, 0x0000];
    for (i, v) in vals.iter().enumerate() {
        let off = PROFILE_OFFSET_DPI_SLOTS + i * 2;
        sector[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    let crc = crc16_ccitt(&sector[..sector_size - 2]);
    sector[sector_size - 2..].copy_from_slice(&crc.to_be_bytes());

    let mut responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            1,
            sector_size as u16,
        )),
        // fn 0x04 active slot = 0 (Host mode)
        Ok(reply(ONBOARD_IDX, 0x04, &0u16.to_be_bytes())),
    ];
    push_sector_read_responses(&mut responses, &sector);

    let mut transport = MockTransport::new(responses);
    let stages = read_onboard_dpi_stages(&mut transport, DEV_IDX)
        .expect("read_onboard_dpi_stages should succeed for single-profile Host mode")
        .expect("should read lone onboard slot 1");
    assert_eq!(
        stages.slots,
        vec![Some(450), Some(800), Some(3050), Some(6000), None]
    );
    assert_eq!(stages.default_index, 3);
    assert_eq!(stages.switched_index, Some(2));
}

#[test]
fn test_read_onboard_dpi_stages_host_mode_zero_slot_returns_none_for_multi_profile() {
    let responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Ok(build_desc_reply(
            SUPPORTED_MEMORY_MODEL_ID,
            SUPPORTED_PROFILE_FORMAT_ID,
            0x01,
            2,
            32,
        )),
        // fn 0x04 active slot = 0 (Host mode)
        Ok(reply(ONBOARD_IDX, 0x04, &0u16.to_be_bytes())),
    ];

    let mut transport = MockTransport::new(responses);
    let stages = read_onboard_dpi_stages(&mut transport, DEV_IDX)
        .expect("read_onboard_dpi_stages should not error when active slot is 0 in Host mode");
    assert!(stages.is_none());
}

#[test]
fn test_parse_hidpp_dpi_event_matches_real_g705_frame_and_rejects_noise() {
    use crate::capabilities::DeviceEvent;

    // Exact frame captured on G705: 11 01 0b 10 04 00 ...
    let mut frame = [0u8; 20];
    frame[0] = 0x11;
    frame[1] = 0x01;
    frame[2] = 0x0B;
    frame[3] = 0x10;
    frame[4] = 0x04;
    assert_eq!(
        parse_hidpp_dpi_event(&frame, 0x01, 0x0B),
        Some(DeviceEvent::DpiStageChanged { slot_index: 4 })
    );

    // Reject wrong report ID (short report 0x10)
    let mut bad = frame;
    bad[0] = 0x10;
    assert_eq!(parse_hidpp_dpi_event(&bad, 0x01, 0x0B), None);

    // Reject wrong device index
    assert_eq!(parse_hidpp_dpi_event(&frame, 0x02, 0x0B), None);

    // Reject wrong feature index
    assert_eq!(parse_hidpp_dpi_event(&frame, 0x01, 0x0C), None);

    // Reject non-event software ID (0x11) or different event ID (0x00)
    let mut bad_sw = frame;
    bad_sw[3] = 0x11;
    assert_eq!(parse_hidpp_dpi_event(&bad_sw, 0x01, 0x0B), None);
    let mut bad_ev = frame;
    bad_ev[3] = 0x00;
    assert_eq!(parse_hidpp_dpi_event(&bad_ev, 0x01, 0x0B), None);

    // Reject truncated frame
    assert_eq!(parse_hidpp_dpi_event(&frame[..4], 0x01, 0x0B), None);
}

#[test]
fn test_hidpp_event_stream_ignores_timeouts_and_unrelated_reports() {
    use crate::capabilities::DeviceEvent;
    use crate::vendor::DeviceEventStream;

    let mut dpi_event = [0u8; 20];
    dpi_event[0] = 0x11;
    dpi_event[1] = DEV_IDX;
    dpi_event[2] = ONBOARD_IDX;
    dpi_event[3] = 0x10;
    dpi_event[4] = 0x02;

    let noise = [0x01u8, 0x02, 0x03, 0x04];
    let responses = vec![
        Ok(feature_lookup_reply(ONBOARD_IDX)),
        Err(TransportError::Timeout),
        Ok(noise.to_vec()),
        Ok(dpi_event.to_vec()),
    ];
    let transport = Box::new(MockTransport::new(responses));
    let mut stream = HidppEventStream::open(transport, DEV_IDX, "mouse:1")
        .expect("event stream should resolve 0x8100 index");

    assert_eq!(stream.next_event(50).unwrap(), None);
    assert_eq!(stream.next_event(50).unwrap(), None);
    assert_eq!(
        stream.next_event(50).unwrap(),
        Some(DeviceEvent::DpiStageChanged { slot_index: 2 })
    );
}

fn build_g705_sample_sector() -> Vec<u8> {
    let mut sector = vec![0xFFu8; 255];
    // Header from real G705 dump (profile_format=0x05, 1000Hz, default=3, switched=2)
    let header: [u8; 16] = [
        0x01, 0x03, 0x02, 0x58, 0x02, 0x0e, 0x06, 0x74, 0x0e, 0x00, 0x19, 0xaa, 0x1e, 0xff, 0xff,
        0xff,
    ];
    sector[..16].copy_from_slice(&header);
    // Base button table at 0x20 (6 entries * 4 bytes)
    let buttons: [u8; 24] = [
        0x80, 0x01, 0x00, 0x01, // Left Click
        0x80, 0x01, 0x00, 0x02, // Right Click
        0x80, 0x01, 0x00, 0x04, // Middle Click
        0x80, 0x01, 0x00, 0x08, // Back
        0x80, 0x01, 0x00, 0x10, // Forward
        0x90, 0x05, 0x00, 0x00, // DPI Cycle
    ];
    sector[0x20..0x20 + buttons.len()].copy_from_slice(&buttons);
    // G-Shift table mirror at 0x60
    sector[0x60..0x60 + buttons.len()].copy_from_slice(&buttons);
    let crc = crc16_ccitt(&sector[..253]);
    sector[253..255].copy_from_slice(&crc.to_be_bytes());
    sector
}

#[test]
fn parse_and_patch_onboard_buttons_round_trip_g705_layout() {
    let mut sector = build_g705_sample_sector();
    let buttons = parse_onboard_buttons(&sector, 6).expect("parse G705 buttons");
    assert_eq!(buttons.len(), 6);
    assert_eq!(buttons[0].cid, 0x0050);
    assert_eq!(buttons[0].name.as_deref(), Some("left-click"));
    assert!(!buttons[0].remappable);
    assert_eq!(buttons[3].cid, 0x0053);
    assert_eq!(buttons[3].name.as_deref(), Some("back"));
    assert!(buttons[3].remappable);
    assert_eq!(buttons[4].cid, 0x0056);
    assert_eq!(buttons[4].name.as_deref(), Some("forward"));
    assert_eq!(buttons[5].cid, 0x00FD);
    assert_eq!(buttons[5].name.as_deref(), Some("dpi-cycle"));
    assert!(buttons.iter().all(|b| b.remapped_to.is_none()));

    // Remap Back -> Forward
    patch_onboard_buttons(
        &mut sector,
        6,
        &[ConfigChange::RemapButton {
            source_cid: 0x0053,
            target_cid: 0x0056,
        }],
    )
    .expect("patch remap");
    assert_eq!(
        &sector[0x20 + 3 * 4..0x20 + 4 * 4],
        &[0x80, 0x01, 0x00, 0x10]
    );
    // G-Shift mirror at 0x60 stays untouched.
    assert_eq!(
        &sector[0x60 + 3 * 4..0x60 + 4 * 4],
        &[0x80, 0x01, 0x00, 0x08]
    );
    let updated = parse_onboard_buttons(&sector, 6).expect("re-parse after remap");
    assert_eq!(updated[3].remapped_to, Some(0x0056));

    // Reset Back -> default
    patch_onboard_buttons(
        &mut sector,
        6,
        &[ConfigChange::ResetButton { source_cid: 0x0053 }],
    )
    .expect("patch reset");
    let reset = parse_onboard_buttons(&sector, 6).expect("re-parse after reset");
    assert_eq!(reset[3].remapped_to, None);
}

#[test]
fn patch_onboard_buttons_rejects_unknown_source_and_target() {
    let mut sector = build_g705_sample_sector();
    assert!(matches!(
        patch_onboard_buttons(
            &mut sector,
            6,
            &[ConfigChange::RemapButton {
                source_cid: 0x0099,
                target_cid: 0x0056,
            }],
        ),
        Err(SessionError::ButtonNotFound { .. })
    ));
    assert!(matches!(
        patch_onboard_buttons(
            &mut sector,
            6,
            &[ConfigChange::RemapButton {
                source_cid: 0x0053,
                target_cid: 0x0099,
            }],
        ),
        Err(SessionError::ValidationFailed { .. })
    ));
}
