use tetra_ms_core::{
    llc::{LlcAction, LlcConfig, LlcCore, LlcEvent, Service},
    mac::{MsMac, StolenSignalling, downlink, wire},
    mle::{MleAction, MleConfig, MleCore, MleEvent, Network, SyncMetadata as MleSyncMetadata},
    reassembly::MsReassembly,
    types::{BitError, BitView, BitViewMut, TdmaTime, TetraAddress},
};

// Independently specified wire fields, not output from a production encoder:
// 1010 100101 11 10010 111100 11 101 1 0 1
// 0011101110 00000000000110 10 01 1
const SYNC_CANDIDATE: [u8; 8] = [0xa9, 0x79, 0x79, 0xda, 0x77, 0x00, 0x0d, 0x30];
// 0010 001100 01 00111 010111 00 010 0 1 0
// 1110000101 10011100001111 01 11 0
const SYNC_SERVING: [u8; 8] = [0x23, 0x13, 0xae, 0x25, 0xc2, 0xce, 0x1e, 0xe0];

#[test]
fn full_sync_literal_retains_all_wire_fields_without_network_policy() {
    let metadata = downlink::sync_metadata(BitView::new(&SYNC_CANDIDATE, 60).unwrap()).unwrap();
    assert_eq!(
        metadata,
        downlink::SyncMetadata {
            header: downlink::SyncHeader {
                system_code: 10,
                colour_code: 37,
                time: TdmaTime { t: 4, f: 18, m: 60, h: 0 },
                sharing_mode: 3,
                ts_reserved_frames: 5,
                u_plane_dtx: true,
                frame_18_ext: false,
                reserved: true,
                sdu_offset: 31,
            },
            mle: MleSyncMetadata {
                mcc: 238,
                mnc: 6,
                neighbor_cell_broadcast: 2,
                cell_load_ca: 1,
                late_entry_supported: true,
            },
        }
    );
    let mut padded = SYNC_CANDIDATE;
    padded[7] |= 15;
    assert_eq!(downlink::sync_metadata(BitView::new(&padded, 64).unwrap()), Ok(metadata));

    let mut maximum = SYNC_CANDIDATE;
    let mut view = BitViewMut::new(&mut maximum, 60).unwrap();
    for (offset, width, value) in [
        (0, 4, 15),
        (4, 6, 63),
        (23, 2, 3),
        (25, 3, 7),
        (31, 10, 1023),
        (41, 14, 16383),
        (55, 2, 3),
        (57, 2, 3),
    ] {
        view.write(offset, width, value).unwrap();
    }
    let maximum = downlink::sync_metadata(BitView::new(&maximum, 60).unwrap()).unwrap();
    assert_eq!(
        (
            maximum.header.system_code,
            maximum.header.colour_code,
            maximum.header.ts_reserved_frames
        ),
        (15, 63, 7)
    );
    assert_eq!(
        (
            maximum.mle.mcc,
            maximum.mle.mnc,
            maximum.mle.neighbor_cell_broadcast,
            maximum.mle.cell_load_ca
        ),
        (1023, 16383, 3, 3)
    );
}

#[test]
fn sync_requires_full_payload_but_legacy_header_parser_does_not() {
    let full = BitView::new(&SYNC_CANDIDATE, 60).unwrap();
    let expected = downlink::sync_metadata(full).unwrap();
    for len in 0..60 {
        // The backing bytes contain the complete PDU; only the view is short.
        let short = full.window(0, len).unwrap();
        assert_eq!(
            downlink::sync_metadata(short),
            Err(downlink::DecodeError::Bits(BitError::Truncated)),
            "{len}"
        );
        if len < 31 {
            assert!(matches!(
                downlink::sync(short),
                Err(downlink::DecodeError::Bits(BitError::Truncated))
            ));
        } else {
            let header = downlink::sync(short).unwrap();
            assert_eq!((header.colour_code, header.time, header.sdu_offset), (37, expected.header.time, 31));
        }
    }
    let payload = full.window(31, 29).unwrap();
    for len in 0..29 {
        assert_eq!(MleSyncMetadata::parse(payload.window(0, len).unwrap()), Err(BitError::Truncated));
    }
    assert_eq!(MleSyncMetadata::parse(payload), Ok(expected.mle));
    // Existing downstream callers can still construct the original public type.
    let old = downlink::Sync {
        colour_code: 37,
        time: expected.header.time,
        sdu_offset: 31,
    };
    assert_eq!(downlink::sync(full).unwrap().time, old.time);
}

#[test]
fn sync_validates_all_tdma_encodings_and_field_widths() {
    for frame in 0..32 {
        for multiframe in 0..64 {
            let mut bytes = SYNC_CANDIDATE;
            let mut view = BitViewMut::new(&mut bytes, 60).unwrap();
            view.write(12, 5, frame).unwrap();
            view.write(17, 6, multiframe).unwrap();
            let bits = BitView::new(&bytes, 60).unwrap();
            if (1..=18).contains(&frame) && (1..=60).contains(&multiframe) {
                let parsed = downlink::sync_metadata(bits).unwrap();
                assert_eq!(
                    (u32::from(parsed.header.time.f), u32::from(parsed.header.time.m)),
                    (frame, multiframe)
                );
            } else {
                assert_eq!(
                    downlink::sync_metadata(bits),
                    Err(downlink::DecodeError::Bits(BitError::InvalidValue))
                );
                assert!(matches!(
                    downlink::sync(bits),
                    Err(downlink::DecodeError::Bits(BitError::InvalidValue))
                ));
            }
        }
    }
    // There is no invalid two-bit timeslot: wire 0..=3 means logical 1..=4.
    for slot in 0..4 {
        let mut bytes = SYNC_CANDIDATE;
        BitViewMut::new(&mut bytes, 60).unwrap().write(10, 2, slot).unwrap();
        assert_eq!(
            u32::from(downlink::sync_metadata(BitView::new(&bytes, 60).unwrap()).unwrap().header.time.t),
            slot + 1
        );
    }
    // Wider values cannot be represented in these wire fields, not a parser policy.
    let mut bytes = SYNC_CANDIDATE;
    for (offset, width) in [
        (0, 4),
        (4, 6),
        (10, 2),
        (12, 5),
        (17, 6),
        (23, 2),
        (25, 3),
        (28, 1),
        (29, 1),
        (30, 1),
        (31, 10),
        (41, 14),
        (55, 2),
        (57, 2),
        (59, 1),
    ] {
        assert_eq!(
            BitViewMut::new(&mut bytes, 60).unwrap().write(offset, width, 1 << width),
            Err(BitError::InvalidValue)
        );
    }
    assert_eq!(bytes, SYNC_CANDIDATE);
}

#[test]
fn sync_parses_nested_unaligned_views_and_respects_each_boundary() {
    let original = BitView::new(&SYNC_CANDIDATE, 60).unwrap();
    let expected = downlink::sync_metadata(original).unwrap();
    for prefix in 0..16 {
        let mut bytes = [0xff; 12];
        for bit in 0..60 {
            BitViewMut::new(&mut bytes, 96)
                .unwrap()
                .write(prefix + 3 + bit, 1, original.read(bit, 1).unwrap())
                .unwrap();
        }
        let outer = BitView::new(&bytes, 96).unwrap().window(prefix, 63).unwrap();
        let nested = outer.window(3, 60).unwrap();
        assert_eq!(downlink::sync_metadata(nested), Ok(expected));
        assert_eq!(
            MleSyncMetadata::parse(nested.window(expected.header.sdu_offset, 29).unwrap()),
            Ok(expected.mle)
        );
        for len in 0..60 {
            assert_eq!(
                downlink::sync_metadata(nested.window(0, len).unwrap()),
                Err(downlink::DecodeError::Bits(BitError::Truncated))
            );
        }
    }
}

#[test]
fn sync_probe_preserves_serving_mac_mle_and_queued_actions_until_explicit_apply() {
    let network = Network { mcc: 901, mnc: 9999 };
    let config = MleConfig {
        home_network: network,
        allowed_networks: &[],
        subscriber_class: Some(1),
    };
    let serving_bits = BitView::new(&SYNC_SERVING, 60).unwrap();
    let serving = downlink::sync_metadata(serving_bits).unwrap();
    assert_eq!((serving.mle.mcc, serving.mle.mnc, serving.header.colour_code), (901, 9999, 12));
    let mut mle = MleCore::new();
    let mut untouched_mle = MleCore::new();
    for core in [&mut mle, &mut untouched_mle] {
        core.handle(config, MleEvent::Sync(serving_bits.window(serving.header.sdu_offset, 29).unwrap()))
            .unwrap();
        core.handle(
            config,
            MleEvent::Monitor {
                downlink_available: true,
                rssi_dbfs: Some(-42.0),
            },
        )
        .unwrap();
    }
    let mut mac = MsMac::default();
    mac.adopt_sync(downlink::sync(serving_bits).unwrap());
    mac.mcc = Some(network.mcc);
    mac.mnc = Some(network.mnc);
    mac.scrambling_code = Some(0x12345678);
    let queued = StolenSignalling {
        mac_block: wire::stolen_data(42, BitView::new(&[0xa0], 4).unwrap()).unwrap(),
        scrambling_code: mac.scrambling_code.unwrap(),
        tx_reporter: Some(7),
    };
    let queued_bits = queued.mac_block.clone();
    assert!(mac.pending_stolen_signalling.push_drop_oldest(queued).is_none());
    let mac_before = mac.snapshot();
    let clock_network_before = (mac.dltime, mac.last_recovered_dltime, mac.mcc, mac.mnc, mac.cc, mac.scrambling_code);
    let mle_before = mle.state();
    let candidate_bits = BitView::new(&SYNC_CANDIDATE, 60).unwrap();
    let candidate = downlink::sync_metadata(candidate_bits).unwrap();
    assert_ne!(
        (candidate.mle.mcc, candidate.mle.mnc, candidate.header.colour_code),
        (network.mcc, network.mnc, serving.header.colour_code)
    );
    for len in 0..60 {
        assert!(downlink::sync_metadata(candidate_bits.window(0, len).unwrap()).is_err());
    }
    let mut bad_time = SYNC_CANDIDATE;
    BitViewMut::new(&mut bad_time, 60).unwrap().write(12, 5, 0).unwrap();
    assert!(downlink::sync_metadata(BitView::new(&bad_time, 60).unwrap()).is_err());
    assert_eq!(mac.snapshot(), mac_before);
    assert_eq!(
        (mac.dltime, mac.last_recovered_dltime, mac.mcc, mac.mnc, mac.cc, mac.scrambling_code),
        clock_network_before
    );
    assert_eq!(mle.state(), mle_before);
    assert_eq!(mle.pending_actions(), untouched_mle.pending_actions());
    assert!(mle.pending_actions() > 0);
    while let Some(action) = untouched_mle.pop_action() {
        assert_eq!(mle.pop_action(), Some(action));
    }
    assert_eq!(mle.pop_action(), None);
    let queued = mac.pending_stolen_signalling.pop_front().unwrap();
    assert_eq!(queued.mac_block, queued_bits);
    assert_eq!((queued.scrambling_code, queued.tx_reporter), (0x12345678, Some(7)));
    assert!(mac.pending_stolen_signalling.pop_front().is_none());

    // Only the caller's explicit old API calls apply the inspected candidate.
    let candidate_network = Network {
        mcc: candidate.mle.mcc,
        mnc: candidate.mle.mnc,
    };
    let allowed = [candidate_network];
    let config = MleConfig {
        allowed_networks: &allowed,
        ..config
    };
    mle.handle(
        config,
        MleEvent::Sync(candidate_bits.window(candidate.header.sdu_offset, 29).unwrap()),
    )
    .unwrap();
    let applied = mle.state().serving_cell.unwrap();
    assert_eq!(
        MleSyncMetadata {
            mcc: applied.mcc,
            mnc: applied.mnc,
            neighbor_cell_broadcast: applied.neighbor_cell_broadcast,
            cell_load_ca: applied.cell_load_ca,
            late_entry_supported: applied.late_entry_supported,
        },
        candidate.mle
    );
    assert_eq!(mle.pop_action(), Some(MleAction::ConfigureNetwork(candidate_network)));
    mac.adopt_sync(downlink::sync(candidate_bits).unwrap());
    assert_eq!((mac.dltime, mac.cc), (candidate.header.time, Some(candidate.header.colour_code)));
}

#[test]
fn fragmented_downlink_delivers_exact_llc_sdu_and_ack_without_desktop_services() {
    let address = TetraAddress::issi(1234);
    let mut fragments = MsReassembly::new();
    let mut llc = LlcCore::new(LlcConfig { own_issi: address.ssi }).unwrap();
    let first = TdmaTime::default();
    let last = first.add_timeslots(8);

    // The existing BL-DATA + detach golden, 0001000010, split across MAC fragments.
    fragments.first(first, address, None, BitView::new(&[0x00], 3).unwrap()).unwrap();
    fragments
        .next(first.add_timeslots(4), BitView::new(&[0x80], 3).unwrap(), false)
        .unwrap();
    fragments.next(last, BitView::new(&[0x20], 4).unwrap(), true).unwrap();
    let (metadata, pdu) = fragments.completed(last).unwrap();
    llc.handle(
        last,
        &LlcEvent::Receive {
            tag: 9,
            address: metadata.address,
            pdu,
        },
    )
    .unwrap();
    fragments.release(last).unwrap();

    let Some(LlcAction::Deliver { tag, service, sdu, .. }) = llc.poll_action() else {
        panic!("SDU delivery");
    };
    assert_eq!(tag, 9);
    assert_eq!(service, Service::Acknowledged);
    assert_eq!(sdu.len(), 5);
    assert_eq!(sdu.view().read(0, 5), Ok(0b00010));
    llc.handle(last, &LlcEvent::Tick).unwrap();
    let Some(LlcAction::Transmit {
        receipt, ack_slot, pdu, ..
    }) = llc.poll_action()
    else {
        panic!("automatic ACK");
    };
    assert_eq!(receipt, None);
    assert_eq!(ack_slot, Some(last.add_timeslots(-2).t));
    assert_eq!(pdu.len(), 5);
    assert_eq!(pdu.view().read(0, 5), Ok(0b00110));
    assert!(llc.poll_action().is_none());
}
