use super::*;
use base64::Engine;

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn v1_wire(len: usize) -> Vec<u8> {
    let mut wire = vec![V1_PREFIX];
    wire.resize(len, 7);
    wire
}

fn v2_wire(len: usize) -> Vec<u8> {
    let mut wire = vec![V2_PREFIX];
    wire.resize(len, 7);
    wire
}

/// An ML-DSA-44 entry of a v2 transaction: scheme 1, the bump, a 1,312-byte
/// key and a 2,420-byte signature.
fn ml_dsa_44_entry() -> Vec<u8> {
    let mut entry = vec![1, 254];
    entry.extend([5; 1312]);
    entry.extend([6; 2420]);
    entry
}

/// Every frame of `payload` through a collector, in order.
fn transfer(payload: &[u8]) -> Vec<u8> {
    let mut collector = Collector::new();
    let mut last = None;
    for frame in encode_frames(payload, DEFAULT_CHUNK).unwrap() {
        last = Some(collector.push(&frame.encode()).unwrap());
    }
    let Some(Collected::Complete { payload, .. }) = last else {
        panic!("the transfer completes");
    };
    payload
}

#[test]
fn single_frame_roundtrip() {
    let payload = b"hello signing world";
    let frames = encode_frames(payload, 768).unwrap();
    assert_eq!(frames.len(), 1);
    let parsed = parse_frame(&frames[0].encode()).unwrap();
    let mut asm = Assembler::new();
    let done = asm.push(parsed).unwrap();
    assert_eq!(done.as_deref(), Some(payload.as_slice()));
}

#[test]
fn the_header_is_little_endian_wincode() {
    let frame = encode_frames(b"abc", 64).unwrap().remove(0);
    let bytes = frame.encode();
    assert_eq!(&bytes[..4], MAGIC);
    assert_eq!(bytes[4], VERSION);
    use sha2::{Digest, Sha256};
    assert_eq!(&bytes[5..13], &Sha256::digest(b"abc")[..8]);
    assert_eq!(&bytes[13..15], &0u16.to_le_bytes());
    assert_eq!(&bytes[15..17], &1u16.to_le_bytes());
    assert_eq!(&bytes[17..21], &3u32.to_le_bytes());
    assert_eq!(&bytes[21..25], &crc32(b"abc").to_le_bytes());
    assert_eq!(&bytes[HEADER_LEN..HEADER_LEN + 3], b"abc");
}

#[test]
fn every_frame_is_the_same_size_however_small_the_payload() {
    for payload in [vec![1u8], vec![2; 768], vec![3; 769], vec![4; 5000]] {
        for frame in encode_frames(&payload, DEFAULT_CHUNK).unwrap() {
            assert_eq!(frame.encode().len(), HEADER_LEN + DEFAULT_CHUNK);
        }
        assert_eq!(transfer(&payload), payload);
    }
}

#[test]
fn the_largest_payload_out_of_order() {
    let payload: Vec<u8> = (0..MAX_PAYLOAD).map(|i| (i % 251) as u8).collect();
    let mut frames = encode_frames(&payload, 700).unwrap();
    assert!(frames.len() > 1);
    frames.reverse();

    let mut asm = Assembler::new();
    let mut result = None;
    for frame in frames {
        result = asm.push(parse_frame(&frame.encode()).unwrap()).unwrap();
    }
    assert_eq!(result.unwrap(), payload);
}

#[test]
fn rejects_too_large() {
    let payload = vec![1u8; MAX_PAYLOAD + 1];
    assert!(matches!(
        encode_frames(&payload, 768),
        Err(ProtocolError::TooLarge { .. })
    ));
}

#[test]
fn rejects_truncated() {
    assert_eq!(parse_frame(b"QRS1"), Err(ProtocolError::Truncated));
}

#[test]
fn rejects_bad_magic() {
    let mut bytes = encode_frames(b"abc", 64).unwrap()[0].encode();
    bytes[0] = b'X';
    assert_eq!(parse_frame(&bytes), Err(ProtocolError::BadMagic));
}

#[test]
fn new_transfer_replaces_old() {
    let a = encode_frames(b"aaaa", 64).unwrap();
    let b = encode_frames(b"bbbbbbbbbbbb", 64).unwrap();
    let mut asm = Assembler::new();
    asm.push(a[0].clone()).unwrap();
    let done = asm.push(b.into_iter().next().unwrap()).unwrap();
    assert_eq!(done.as_deref(), Some(b"bbbbbbbbbbbb".as_slice()));
}

#[test]
fn collector_hands_a_transfer_over_once_and_ignores_other_codes() {
    let payload: Vec<u8> = (0..200u8).collect();
    let frames = encode_frames(&payload, 64).unwrap();
    assert!(frames.len() > 1);
    let mut collector = Collector::new();
    assert_eq!(
        collector.push(b"https://example.test").unwrap(),
        Collected::Unrelated
    );

    let last = frames.len() - 1;
    for (i, frame) in frames.iter().enumerate() {
        let step = collector.push(&frame.encode()).unwrap();
        if i < last {
            assert!(matches!(step, Collected::Collecting { received, .. } if received == i + 1));
        } else {
            assert!(
                matches!(step, Collected::Complete { payload: ref got, .. } if *got == payload)
            );
        }
    }
    assert!(collector.have().iter().all(|have| *have));
    assert!(matches!(
        collector.push(&frames[0].encode()).unwrap(),
        Collected::Repeat { .. }
    ));
}

#[test]
fn crc_detects_corruption() {
    let mut frame = encode_frames(b"payload-bytes", 64).unwrap().remove(0);
    frame.chunk[0] ^= 0xff;
    let mut asm = Assembler::new();
    assert_eq!(asm.push(frame), Err(ProtocolError::CorruptPayload));
}

#[test]
fn a_frame_shorter_than_its_stated_length_is_corrupt() {
    let mut frame = encode_frames(b"payload-bytes", 64).unwrap().remove(0);
    frame.chunk.truncate(4);
    let mut asm = Assembler::new();
    assert_eq!(asm.push(frame), Err(ProtocolError::CorruptPayload));
}

#[test]
fn transaction_and_signature_roundtrip() {
    let tx = QrObject::Transaction(v1_wire(24));
    assert_eq!(decode_object(&encode_object(&tx).unwrap()).unwrap(), tx);

    let sig = QrObject::Signature(Signed::Transaction {
        pubkey: [7; 32],
        signature: [9; 64],
    });
    let encoded = encode_object(&sig).unwrap();
    // Count, kind, target, pubkey, signature.
    assert_eq!(encoded.len(), 2 + 1 + 1 + 32 + 64);
    assert_eq!(&encoded[..4], &[1, 0, 2, 0]);
    assert_eq!(decode_object(&transfer(&encoded)).unwrap(), sig);
}

#[test]
fn the_largest_transaction_and_its_note_travel_together() {
    let wire = v1_wire(MAX_TRANSACTION_SIZE);
    let pins: Vec<ContextPin> = (0..MAX_PINS as u8)
        .map(|i| ContextPin {
            program_id: [i; 32],
            idl_sha256: [i; 32],
        })
        .collect();
    let authorizations: Vec<ContextAuthorization> = (0..MAX_AUTHORIZATIONS as u8)
        .map(|i| ContextAuthorization {
            account: [i; 32],
            nonce: [i; 32],
            leaf_floor: u32::from(i),
        })
        .collect();
    let context = TxContext::new([5; 32], &pins, &authorizations).unwrap();
    let objects = vec![QrObject::Transaction(wire), QrObject::Context(context)];
    let payload = encode_payload(&objects).unwrap();
    assert!(payload.len() <= MAX_PAYLOAD);
    assert_eq!(decode_payload(&transfer(&payload)).unwrap(), objects);
    // One object is asked for, and two arrived.
    assert_eq!(decode_object(&payload), Err(ProtocolError::NotOneObject(2)));
}

#[test]
fn a_payload_is_refused_empty_or_with_too_many_objects() {
    assert_eq!(encode_payload(&[]), Err(ProtocolError::Empty));
    assert_eq!(decode_payload(&[0, 0]), Err(ProtocolError::Empty));
    let sig = QrObject::Signature(Signed::Transaction {
        pubkey: [7; 32],
        signature: [9; 64],
    });
    assert_eq!(
        encode_payload(&vec![sig; MAX_OBJECTS + 1]),
        Err(ProtocolError::BadObject)
    );
}

#[test]
fn a_transaction_object_is_a_v1_or_v2_wire() {
    assert_eq!(
        encode_object(&QrObject::Transaction(vec![1, 0, 0])),
        Err(ProtocolError::BadObject)
    );
    assert_eq!(
        encode_object(&QrObject::Transaction(Vec::new())),
        Err(ProtocolError::BadObject)
    );
    assert_eq!(
        encode_object(&QrObject::Transaction(v1_wire(MAX_TRANSACTION_SIZE + 1))),
        Err(ProtocolError::BadObject)
    );
    // A v2 wire holds twice as much, and no more.
    let largest = QrObject::Transaction(v2_wire(MAX_V2_TRANSACTION_SIZE));
    assert_eq!(
        decode_object(&encode_object(&largest).unwrap()).unwrap(),
        largest
    );
    assert_eq!(
        encode_object(&QrObject::Transaction(v2_wire(MAX_V2_TRANSACTION_SIZE + 1))),
        Err(ProtocolError::BadObject)
    );
    // The length is checked on the way in too, not only on the way out.
    let mut over = encode_object(&QrObject::Transaction(v2_wire(MAX_V2_TRANSACTION_SIZE))).unwrap();
    let len = (MAX_V2_TRANSACTION_SIZE + 1) as u16;
    over[3..5].copy_from_slice(&len.to_le_bytes());
    over.push(7);
    assert_eq!(decode_payload(&over), Err(ProtocolError::BadObject));
    // A v1 wire past 4,096 bytes is still refused, though a v2 one may be
    // that long.
    let mut v1_over =
        encode_object(&QrObject::Transaction(v2_wire(MAX_TRANSACTION_SIZE + 1))).unwrap();
    v1_over[5] = V1_PREFIX;
    assert_eq!(decode_payload(&v1_over), Err(ProtocolError::BadObject));
    // A bare wire is not a payload.
    assert_eq!(decode_payload(&v1_wire(40)), Err(ProtocolError::BadObject));
    assert_eq!(decode_payload(&v2_wire(40)), Err(ProtocolError::BadObject));
}

/// How many codes a transfer takes at the chunk every transfer uses.
fn codes(payload: &[u8]) -> usize {
    encode_frames(payload, DEFAULT_CHUNK).unwrap().len()
}

#[test]
fn a_v2_transaction_crosses_in_a_handful_of_codes() {
    // About what an ML-DSA-44 wallet's send to a Vector wallet is unsigned,
    // with its entry laid out, and the largest a v2 transaction may be.
    let unsigned = encode_object(&QrObject::Transaction(v2_wire(6_542))).unwrap();
    assert_eq!(unsigned.len(), 6_547);
    assert_eq!(codes(&unsigned), 9);
    let full = encode_object(&QrObject::Transaction(v2_wire(MAX_V2_TRANSACTION_SIZE))).unwrap();
    assert_eq!(full.len(), 8_197);
    assert_eq!(codes(&full), 11);
    assert_eq!(decode_payload(&transfer(&full)).unwrap().len(), 1);
    // Its signature back, alone.
    let signature = encode_object(&QrObject::Signature(Signed::TypedTransaction {
        entry: ml_dsa_44_entry(),
    }))
    .unwrap();
    assert_eq!(signature.len(), 2 + 1 + 1 + 2 + 3_734);
    assert_eq!(codes(&signature), 5);
    // Everything at once: the transaction, its signature again and a note.
    let context = TxContext::new([5; 32], &[], &[]).unwrap();
    let everything = encode_payload(&[
        QrObject::Transaction(v2_wire(MAX_V2_TRANSACTION_SIZE)),
        QrObject::Signature(Signed::TypedTransaction {
            entry: ml_dsa_44_entry(),
        }),
        QrObject::Context(context),
    ])
    .unwrap();
    assert!(everything.len() <= MAX_PAYLOAD);
    assert_eq!(codes(&everything), 16);
}

#[test]
fn pasted_text_is_json_or_a_transaction_in_any_format() {
    let sig = QrObject::Signature(Signed::Transaction {
        pubkey: [7; 32],
        signature: [9; 64],
    });
    let json = payload_json(std::slice::from_ref(&sig)).unwrap();
    assert_eq!(
        parse_payload_text(&json, |_| true).unwrap(),
        vec![sig.clone()]
    );
    // The wire form of a payload is not text anyone pastes.
    let payload = encode_object(&sig).unwrap();
    assert_eq!(
        parse_payload_text(&b64(&payload), |_| false),
        Err(ProtocolError::BadObject)
    );

    let legacy = vec![1, 2, 3, 4];
    let is_legacy = |bytes: &[u8]| bytes == [1, 2, 3, 4];
    assert_eq!(
        parse_payload_text(&b64(&legacy), is_legacy).unwrap(),
        vec![QrObject::Transaction(legacy.clone())]
    );
    assert_eq!(
        parse_payload_text(&bs58::encode(&legacy).into_string(), is_legacy).unwrap(),
        vec![QrObject::Transaction(legacy)]
    );
    assert_eq!(
        parse_payload_text("not anything", |_| true),
        Err(ProtocolError::BadObject)
    );
    assert_eq!(
        parse_payload_text("  ", |_| true),
        Err(ProtocolError::Empty)
    );
}

#[test]
fn context_note_round_trips_and_rejects_extra_bytes() {
    let pins = [
        ContextPin {
            program_id: [1; 32],
            idl_sha256: [2; 32],
        },
        ContextPin {
            program_id: [3; 32],
            idl_sha256: [4; 32],
        },
        // The same program again is kept once.
        ContextPin {
            program_id: [1; 32],
            idl_sha256: [9; 32],
        },
    ];
    let context = TxContext::new([5; 32], &pins, &[]).unwrap();
    assert_eq!(context.pins.len(), 2);
    let object = QrObject::Context(context);
    let mut encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&encoded).unwrap(), object);
    encoded.push(0);
    assert_eq!(decode_object(&encoded), Err(ProtocolError::BadObject));
}

#[test]
fn a_note_with_more_than_it_holds_is_refused() {
    let too_many: Vec<ContextPin> = (0..=MAX_PINS as u8)
        .map(|i| ContextPin {
            program_id: [i; 32],
            idl_sha256: [i; 32],
        })
        .collect();
    assert_eq!(
        TxContext::new([1; 32], &too_many, &[]),
        Err(ProtocolError::BadObject)
    );
}

#[test]
fn a_signature_says_what_it_signs() {
    let for_transaction = QrObject::Signature(Signed::Transaction {
        pubkey: [7; 32],
        signature: [9; 64],
    });
    let for_authorization = QrObject::Signature(Signed::Authorization {
        authority: [7; 32],
        signature: [9; 64],
    });
    // The same key and the same bytes are two different objects.
    let (a, b) = (
        encode_object(&for_transaction).unwrap(),
        encode_object(&for_authorization).unwrap(),
    );
    assert_ne!(a, b);
    assert_eq!(decode_object(&a).unwrap(), for_transaction);
    assert_eq!(decode_object(&b).unwrap(), for_authorization);

    let mut unknown = a.clone();
    unknown[3] = 3;
    assert_eq!(decode_object(&unknown), Err(ProtocolError::BadObject));
    let mut unknown_kind = a.clone();
    unknown_kind[2] = 0;
    assert_eq!(decode_object(&unknown_kind), Err(ProtocolError::BadObject));
    for cut in [3, 40, a.len() - 1] {
        assert_eq!(decode_object(&a[..cut]), Err(ProtocolError::BadObject));
    }
    let mut longer = a;
    longer.push(0);
    assert_eq!(decode_object(&longer), Err(ProtocolError::BadObject));
}

#[test]
fn a_typed_signature_carries_its_whole_entry() {
    let object = QrObject::Signature(Signed::TypedTransaction {
        entry: ml_dsa_44_entry(),
    });
    let encoded = encode_object(&object).unwrap();
    // Count, kind, what it signs, the entry's length, the entry.
    assert_eq!(&encoded[..4], &[1, 0, 2, 3]);
    assert_eq!(&encoded[4..6], &3_734u16.to_le_bytes());
    assert_eq!(decode_object(&transfer(&encoded)).unwrap(), object);

    // Cut short, or with a byte after it, it is no payload.
    assert_eq!(
        decode_object(&encoded[..encoded.len() - 1]),
        Err(ProtocolError::BadObject)
    );
    let mut longer = encoded.clone();
    longer.push(0);
    assert_eq!(decode_object(&longer), Err(ProtocolError::BadObject));
    // An entry is a scheme byte and more.
    for entry in [Vec::new(), vec![1]] {
        assert_eq!(
            encode_object(&QrObject::Signature(Signed::TypedTransaction { entry })),
            Err(ProtocolError::BadObject)
        );
    }
    // And no longer than a v2 transaction, on the way out or in.
    let huge = QrObject::Signature(Signed::TypedTransaction {
        entry: vec![1; MAX_V2_TRANSACTION_SIZE + 1],
    });
    assert_eq!(encode_object(&huge), Err(ProtocolError::BadObject));
    let mut stated = vec![1, 0, 2, 3];
    stated.extend(((MAX_V2_TRANSACTION_SIZE + 1) as u16).to_le_bytes());
    stated.extend(vec![1; MAX_V2_TRANSACTION_SIZE + 1]);
    assert_eq!(decode_payload(&stated), Err(ProtocolError::BadObject));
    // A length past the payload's limit is refused before anything is
    // made for it.
    let mut lying = vec![1, 0, 2, 3, 0xff, 0xff];
    lying.extend([1; 10]);
    assert_eq!(decode_payload(&lying), Err(ProtocolError::BadObject));
}

#[test]
fn the_longest_account_signature_fits_a_transfer() {
    // ML-DSA-44: the longest signature any scheme makes.
    let object = QrObject::Signature(Signed::AccountAuthorization {
        account: [1; 32],
        nonce: [2; 32],
        signature: vec![3; 2420],
    });
    let encoded = encode_object(&object).unwrap();
    assert_eq!(encoded.len(), 2 + 1 + 1 + 32 + 32 + 2 + 2420);
    assert_eq!(decode_object(&transfer(&encoded)).unwrap(), object);

    // The length it states has to be the length it has, and not zero.
    assert_eq!(
        decode_object(&encoded[..encoded.len() - 1]),
        Err(ProtocolError::BadObject)
    );
    let empty = QrObject::Signature(Signed::AccountAuthorization {
        account: [1; 32],
        nonce: [2; 32],
        signature: Vec::new(),
    });
    assert_eq!(encode_object(&empty), Err(ProtocolError::BadObject));
    let huge = QrObject::Signature(Signed::AccountAuthorization {
        account: [1; 32],
        nonce: [2; 32],
        signature: vec![3; 70_000],
    });
    assert!(matches!(
        encode_object(&huge),
        Err(ProtocolError::TooLarge { .. })
    ));
}

#[test]
fn a_public_key_travels_with_its_verifier() {
    let object = QrObject::PublicKey {
        verifier: [5; 32],
        key: vec![4; 1312],
    };
    let encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&encoded).unwrap(), object);
    assert_eq!(
        encode_object(&QrObject::PublicKey {
            verifier: [5; 32],
            key: Vec::new(),
        }),
        Err(ProtocolError::BadObject)
    );
}

#[test]
fn wallet_keys_round_trip_with_their_roles_and_labels() {
    let object = QrObject::WalletKeys(vec![
        WalletKey {
            role: KeyRole::Address,
            label: "Cold".into(),
            key: vec![7; PUBKEY_BYTES],
        },
        WalletKey {
            role: KeyRole::Vector { verifier: [5; 32] },
            label: String::new(),
            key: vec![4; 1312],
        },
        WalletKey {
            role: KeyRole::Programmatic,
            label: "Signer".into(),
            key: vec![5; PUBKEY_BYTES],
        },
        WalletKey {
            role: KeyRole::Squads {
                program: 1,
                vault: 2,
            },
            label: "Treasury".into(),
            key: vec![6; PUBKEY_BYTES],
        },
    ]);
    let encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&encoded).unwrap(), object);
}

#[test]
fn a_wallet_key_label_is_cut_on_a_character_boundary() {
    let objects = encode_wallet_keys(&[WalletKey {
        role: KeyRole::Address,
        label: "é".repeat(40),
        key: vec![1; PUBKEY_BYTES],
    }])
    .unwrap();
    let QrObject::WalletKeys(keys) = &objects[0] else {
        panic!("wallet keys");
    };
    assert_eq!(keys[0].label, "é".repeat(MAX_KEY_LABEL / 2));
}

#[test]
fn malformed_wallet_keys_are_refused() {
    let one = |role: KeyRole, label: &str, key: Vec<u8>| {
        encode_object(&QrObject::WalletKeys(vec![WalletKey {
            role,
            label: label.into(),
            key,
        }]))
    };
    // An address is 32 bytes, and so are a signer's authority and a
    // multisig account.
    for role in [
        KeyRole::Address,
        KeyRole::Programmatic,
        KeyRole::Squads {
            program: 0,
            vault: 0,
        },
    ] {
        assert_eq!(one(role, "x", vec![1; 31]), Err(ProtocolError::BadObject));
    }
    // No key at all.
    assert_eq!(
        one(KeyRole::Vector { verifier: [1; 32] }, "x", Vec::new()),
        Err(ProtocolError::BadObject)
    );
    // A label longer than a label may be.
    assert_eq!(
        one(
            KeyRole::Address,
            &"x".repeat(MAX_KEY_LABEL + 1),
            vec![1; 32]
        ),
        Err(ProtocolError::BadObject)
    );
    // No entries.
    assert_eq!(
        encode_object(&QrObject::WalletKeys(Vec::new())),
        Err(ProtocolError::BadObject)
    );

    let good = one(KeyRole::Address, "x", vec![1; 32]).unwrap();
    // Count, kind, entry count, role, then the label's length and byte.
    let role = 2 + 1 + 2;
    let mut unknown = good.clone();
    unknown[role] = 9;
    assert_eq!(decode_object(&unknown), Err(ProtocolError::BadObject));
    let mut bad_label = good;
    bad_label[role + 3] = 0xff;
    assert_eq!(decode_object(&bad_label), Err(ProtocolError::BadObject));
}

#[test]
fn many_wallet_keys_split_into_payloads_that_each_fit_a_transfer() {
    let keys: Vec<WalletKey> = (0..30u8)
        .map(|n| WalletKey {
            role: KeyRole::Vector { verifier: [5; 32] },
            label: format!("Quantum {n}"),
            key: vec![n; 1312],
        })
        .collect();
    let objects = encode_wallet_keys(&keys).unwrap();
    assert!(objects.len() > 1);
    let mut back = Vec::new();
    for object in &objects {
        let payload = encode_object(object).unwrap();
        assert!(encode_frames(&payload, DEFAULT_CHUNK).is_ok());
        let QrObject::WalletKeys(part) = decode_object(&payload).unwrap() else {
            panic!("wallet keys");
        };
        back.extend(part);
    }
    assert_eq!(back, keys);

    let small: Vec<WalletKey> = (0..40u8)
        .map(|n| WalletKey {
            role: KeyRole::Address,
            label: String::new(),
            key: vec![n; PUBKEY_BYTES],
        })
        .collect();
    assert_eq!(encode_wallet_keys(&small).unwrap().len(), 2);
    assert!(encode_wallet_keys(&[]).unwrap().is_empty());
}

#[test]
fn a_key_rotation_round_trips_and_fits_a_transfer() {
    let rotation = KeyRotation {
        account: [3; PUBKEY_BYTES],
        verifier: [7; 32],
        next_key: vec![9; 41],
        signed: (0..3u8)
            .map(|n| RotationSignature {
                nonce: [n; 32],
                signature: vec![n; 1037],
            })
            .collect(),
    };
    let object = QrObject::KeyRotation(rotation.clone());
    let encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&transfer(&encoded)).unwrap(), object);

    assert_eq!(
        encode_object(&QrObject::KeyRotation(KeyRotation {
            signed: Vec::new(),
            ..rotation
        })),
        Err(ProtocolError::BadObject)
    );
}

#[test]
fn an_account_state_round_trips() {
    let object = QrObject::AccountState(AccountState {
        account: [3; PUBKEY_BYTES],
        verifier: [7; 32],
        nonce: [5; 32],
        leaf_floor: 200,
        key: vec![9; 41],
    });
    let encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&encoded).unwrap(), object);
}

/// An account state as a device from before move proofs (kind 9) shows it,
/// written out byte by byte: it still reads, alone, and a proof beside it
/// reads too.
#[test]
fn an_account_state_from_before_move_proofs_still_reads() {
    let mut old = vec![1, 0]; // one object, as a u16
    old.push(7);
    old.extend([3; PUBKEY_BYTES]);
    old.extend([7; 32]);
    old.extend([5; 32]);
    old.extend(200u32.to_le_bytes());
    old.extend(41u16.to_le_bytes());
    old.extend([9; 41]);
    let state = AccountState {
        account: [3; PUBKEY_BYTES],
        verifier: [7; 32],
        nonce: [5; 32],
        leaf_floor: 200,
        key: vec![9; 41],
    };
    assert_eq!(
        decode_payload(&old).unwrap(),
        vec![QrObject::AccountState(state.clone())]
    );
    // What a device that sends a proof shows: the same state, unchanged,
    // and the proof after it.
    let proof = MoveProof {
        account: [3; PUBKEY_BYTES],
        nonce: [5; 32],
        signature_sha256: [6; 32],
    };
    let both = encode_payload(&[
        QrObject::AccountState(state.clone()),
        QrObject::MoveProof(proof.clone()),
    ])
    .unwrap();
    assert_eq!(both[..2], [2, 0]);
    assert_eq!(both[2..old.len()], old[2..]);
    assert_eq!(both[old.len()], 9);
    assert_eq!(both.len(), old.len() + 1 + 32 * 3);
    assert_eq!(
        decode_payload(&both).unwrap(),
        vec![QrObject::AccountState(state), QrObject::MoveProof(proof)]
    );
}

/// The keys of sub-account 1 of an account: an Ed25519 address and a key of
/// each post-quantum scheme.
fn sub_account() -> SeedKeys {
    SeedKeys {
        label: "Main".into(),
        mark: [8; 16],
        sub: 1,
        keys: vec![
            WalletKey {
                role: KeyRole::Address,
                label: "Main 1".into(),
                key: vec![1; PUBKEY_BYTES],
            },
            // ML-DSA-44.
            WalletKey {
                role: KeyRole::Vector { verifier: [2; 32] },
                label: "Main 1 ML-DSA".into(),
                key: vec![3; 1312],
            },
            // Falcon-512.
            WalletKey {
                role: KeyRole::Vector { verifier: [4; 32] },
                label: "Main 1 Falcon".into(),
                key: vec![5; 897],
            },
            // XMSS.
            WalletKey {
                role: KeyRole::Vector { verifier: [6; 32] },
                label: "Main 1 XMSS".into(),
                key: vec![7; 41],
            },
        ],
    }
}

#[test]
fn a_sub_account_fits_one_transfer_and_comes_back_whole() {
    let seed = sub_account();
    let payload = encode_seed_keys(&seed).unwrap();
    // Count, then kind 8.
    assert_eq!(payload[..3], [1, 0, 8]);
    assert!(payload.len() < 2600, "{}", payload.len());
    assert_eq!(
        decode_object(&transfer(&payload)).unwrap(),
        QrObject::SeedKeys(seed.clone())
    );
    assert_eq!(
        encode_object(&QrObject::SeedKeys(seed.clone())).unwrap(),
        payload
    );
}

#[test]
fn seed_keys_labels_are_cut_on_a_character_boundary() {
    let mut seed = sub_account();
    seed.label = "é".repeat(40);
    seed.keys[0].label = "é".repeat(40);
    let QrObject::SeedKeys(back) = decode_object(&encode_seed_keys(&seed).unwrap()).unwrap() else {
        panic!("seed keys");
    };
    assert_eq!(back.label, "é".repeat(MAX_KEY_LABEL / 2));
    assert_eq!(back.keys[0].label, "é".repeat(MAX_KEY_LABEL / 2));
    assert_eq!(back.keys[1..], seed.keys[1..]);
    assert_eq!((back.mark, back.sub), (seed.mark, seed.sub));
}

#[test]
fn a_sub_account_that_does_not_fit_a_payload_is_refused() {
    let mut seed = sub_account();
    seed.keys = (0..MAX_WALLET_KEYS as u8)
        .map(|n| WalletKey {
            role: KeyRole::Vector { verifier: [2; 32] },
            label: String::new(),
            key: vec![n; 1312],
        })
        .collect();
    assert!(matches!(
        encode_seed_keys(&seed),
        Err(ProtocolError::TooLarge { .. })
    ));
}

#[test]
fn malformed_seed_keys_are_refused() {
    let with = |change: &dyn Fn(&mut SeedKeys)| {
        let mut seed = sub_account();
        change(&mut seed);
        encode_object(&QrObject::SeedKeys(seed))
    };
    // No keys.
    assert_eq!(
        with(&|seed| seed.keys.clear()),
        Err(ProtocolError::BadObject)
    );
    // More keys than an object holds.
    assert_eq!(
        with(&|seed| {
            seed.keys = (0..=MAX_WALLET_KEYS as u8)
                .map(|n| WalletKey {
                    role: KeyRole::Address,
                    label: String::new(),
                    key: vec![n; PUBKEY_BYTES],
                })
                .collect()
        }),
        Err(ProtocolError::BadObject)
    );
    // An account label longer than a label may be, and a key's.
    assert_eq!(
        with(&|seed| seed.label = "x".repeat(MAX_KEY_LABEL + 1)),
        Err(ProtocolError::BadObject)
    );
    assert_eq!(
        with(&|seed| seed.keys[1].label = "x".repeat(MAX_KEY_LABEL + 1)),
        Err(ProtocolError::BadObject)
    );
    // An empty key.
    assert_eq!(
        with(&|seed| seed.keys[2].key.clear()),
        Err(ProtocolError::BadObject)
    );
    // An address that is not 32 bytes.
    assert_eq!(
        with(&|seed| {
            seed.keys[0].key.pop();
        }),
        Err(ProtocolError::BadObject)
    );
    // The same refusals on the way in.
    let mut long = sub_account();
    long.label = "x".repeat(MAX_KEY_LABEL + 1);
    assert_eq!(
        decode_object(&wincode_long_label(&long)),
        Err(ProtocolError::BadObject)
    );
    long.label.pop();
    assert_eq!(
        decode_object(&wincode_long_label(&long)).unwrap(),
        QrObject::SeedKeys(long)
    );
}

/// A payload holding `seed` as written, past the checks `encode_object`
/// makes: the account label goes in with no length check.
fn wincode_long_label(seed: &SeedKeys) -> Vec<u8> {
    let mut short = seed.clone();
    short.label = String::new();
    let mut bytes = encode_object(&QrObject::SeedKeys(short)).unwrap();
    // Count (2), kind (1), then the label's length (2) and bytes.
    let at = 2 + 1;
    bytes[at..at + 2].copy_from_slice(&(seed.label.len() as u16).to_le_bytes());
    bytes.splice(at + 2..at + 2, seed.label.bytes());
    bytes
}

/// One of every kind, each field set to something it can be told apart by.
fn every_kind() -> Vec<QrObject> {
    vec![
        QrObject::Transaction(v1_wire(40)),
        QrObject::Signature(Signed::Transaction {
            pubkey: [1; 32],
            signature: [2; 64],
        }),
        QrObject::Signature(Signed::Authorization {
            authority: [3; 32],
            signature: [4; 64],
        }),
        QrObject::Signature(Signed::AccountAuthorization {
            account: [5; 32],
            nonce: [6; 32],
            signature: vec![7; 2420],
        }),
        QrObject::Transaction(v2_wire(6_000)),
        QrObject::Signature(Signed::TypedTransaction {
            entry: ml_dsa_44_entry(),
        }),
        QrObject::Context(TxContext {
            message_sha256: [8; 32],
            pins: vec![ContextPin {
                program_id: [9; 32],
                idl_sha256: [10; 32],
            }],
            authorizations: vec![ContextAuthorization {
                account: [11; 32],
                nonce: [12; 32],
                leaf_floor: 13,
            }],
            accounts: vec![ContextAccount {
                pubkey: [14; 32],
                data: vec![15; 20],
            }],
        }),
        QrObject::PublicKey {
            verifier: [5; 32],
            key: vec![16; 897],
        },
        QrObject::WalletKeys(vec![
            WalletKey {
                role: KeyRole::Address,
                label: "Cold".into(),
                key: vec![17; PUBKEY_BYTES],
            },
            WalletKey {
                role: KeyRole::Vector { verifier: [6; 32] },
                label: String::new(),
                key: vec![18; 41],
            },
            WalletKey {
                role: KeyRole::Programmatic,
                label: "Signer".into(),
                key: vec![27; PUBKEY_BYTES],
            },
            WalletKey {
                role: KeyRole::Squads {
                    program: 0,
                    vault: 1,
                },
                label: "Treasury".into(),
                key: vec![28; PUBKEY_BYTES],
            },
        ]),
        QrObject::KeyRotation(KeyRotation {
            account: [19; 32],
            verifier: [6; 32],
            next_key: vec![20; 41],
            signed: vec![RotationSignature {
                nonce: [21; 32],
                signature: vec![22; 100],
            }],
        }),
        QrObject::AccountState(AccountState {
            account: [23; 32],
            verifier: [6; 32],
            nonce: [24; 32],
            leaf_floor: 25,
            key: vec![26; 41],
        }),
        QrObject::SeedKeys(SeedKeys {
            label: "Main".into(),
            mark: [29; 16],
            sub: 3,
            keys: vec![
                WalletKey {
                    role: KeyRole::Address,
                    label: "Main 3".into(),
                    key: vec![30; PUBKEY_BYTES],
                },
                WalletKey {
                    role: KeyRole::Vector { verifier: [6; 32] },
                    label: String::new(),
                    key: vec![31; 41],
                },
            ],
        }),
        QrObject::MoveProof(MoveProof {
            account: [23; 32],
            nonce: [24; 32],
            signature_sha256: [32; 32],
        }),
    ]
}

#[test]
fn every_kind_round_trips_as_json_alone_and_together() {
    let all = every_kind();
    for object in &all {
        let json = payload_json(std::slice::from_ref(object)).unwrap();
        assert!(json.trim_start().starts_with('{'), "{json}");
        assert_eq!(parse_payload_json(&json).unwrap(), vec![object.clone()]);
    }
    for pair in all.chunks(2) {
        let json = payload_json(pair).unwrap();
        if pair.len() > 1 {
            assert!(json.trim_start().starts_with('['), "{json}");
        }
        assert_eq!(parse_payload_json(&json).unwrap(), pair);
    }
}

#[test]
fn json_names_keys_as_solana_prints_them() {
    let object = QrObject::Signature(Signed::Transaction {
        pubkey: [1; 32],
        signature: [2; 64],
    });
    let json = payload_json(&[object]).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "type": "signature",
            "signs": "transaction",
            "pubkey": bs58::encode([1u8; 32]).into_string(),
            "signature": bs58::encode([2u8; 64]).into_string(),
        })
    );

    let note = QrObject::Context(TxContext::new([8; 32], &[], &[]).unwrap());
    let value: serde_json::Value = serde_json::from_str(&payload_json(&[note]).unwrap()).unwrap();
    assert_eq!(value["type"], "contextNote");
    assert_eq!(value["message"], hex::encode([8u8; 32]));

    // A Vector account's scheme is its verifier's address, in base58, and a
    // note's authorization names no scheme: the transaction does.
    let note = QrObject::Context(
        TxContext::new(
            [8; 32],
            &[],
            &[ContextAuthorization {
                account: [3; 32],
                nonce: [4; 32],
                leaf_floor: 5,
            }],
        )
        .unwrap(),
    );
    let value: serde_json::Value = serde_json::from_str(&payload_json(&[note]).unwrap()).unwrap();
    assert_eq!(
        value["authorizations"][0],
        serde_json::json!({
            "account": bs58::encode([3u8; 32]).into_string(),
            "nonce": hex::encode([4u8; 32]),
            "leafFloor": 5,
        })
    );
    let key = QrObject::PublicKey {
        verifier: [6; 32],
        key: vec![7; 41],
    };
    let value: serde_json::Value = serde_json::from_str(&payload_json(&[key]).unwrap()).unwrap();
    assert_eq!(value["verifier"], bs58::encode([6u8; 32]).into_string());

    let keys = QrObject::WalletKeys(vec![WalletKey {
        role: KeyRole::Address,
        label: "Cold".into(),
        key: vec![17; PUBKEY_BYTES],
    }]);
    let value: serde_json::Value = serde_json::from_str(&payload_json(&[keys]).unwrap()).unwrap();
    assert_eq!(
        value["keys"][0],
        serde_json::json!({
            "role": "address",
            "label": "Cold",
            "key": bs58::encode([17u8; 32]).into_string(),
        })
    );

    // An account's keys: its mark in hex, its sub-account a number, and its
    // keys as wallet keys name them.
    let seed = QrObject::SeedKeys(SeedKeys {
        label: "Main".into(),
        mark: [9; 16],
        sub: 2,
        keys: vec![WalletKey {
            role: KeyRole::Vector { verifier: [6; 32] },
            label: "Quantum".into(),
            key: vec![7; 41],
        }],
    });
    let value: serde_json::Value = serde_json::from_str(&payload_json(&[seed]).unwrap()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "type": "seedKeys",
            "label": "Main",
            "mark": hex::encode([9u8; 16]),
            "sub": 2,
            "keys": [{
                "role": "vector",
                "label": "Quantum",
                "verifier": bs58::encode([6u8; 32]).into_string(),
                "key": b64(&[7; 41]),
            }],
        })
    );
}

#[test]
fn json_that_breaks_a_rule_is_refused() {
    let refused = |text: &str| {
        assert_eq!(
            parse_payload_json(text),
            Err(ProtocolError::BadObject),
            "{text}"
        )
    };
    let pubkey = bs58::encode([1u8; 32]).into_string();
    let signature = bs58::encode([2u8; 64]).into_string();
    // A kind this build does not know.
    refused(r#"{"type":"poem"}"#);
    // A field it does not know.
    refused(&format!(
        r#"{{"type":"signature","signs":"transaction","pubkey":"{pubkey}","signature":"{signature}","extra":1}}"#
    ));
    // An address that is not 32 bytes.
    refused(&format!(
        r#"{{"type":"signature","signs":"transaction","pubkey":"{signature}","signature":"{signature}"}}"#
    ));
    // A transaction starts with 0x81 or 0x82.
    refused(r#"{"type":"transaction","wire":"AQID"}"#);
    // A typed signature's entry is more than a scheme byte.
    refused(r#"{"type":"signature","signs":"typedTransaction","entry":"AQ=="}"#);
    // An empty list of objects, and an empty key list.
    assert_eq!(parse_payload_json("[]"), Err(ProtocolError::Empty));
    refused(r#"{"type":"walletKeys","keys":[]}"#);
    let mark = hex::encode([5u8; 16]);
    refused(&format!(
        r#"{{"type":"seedKeys","label":"Main","mark":"{mark}","sub":0,"keys":[]}}"#
    ));
    // A mark is 16 bytes.
    refused(&format!(
        r#"{{"type":"seedKeys","label":"Main","mark":"{}","sub":0,"keys":[{{"role":"address","key":"{pubkey}"}}]}}"#,
        hex::encode([5u8; 32])
    ));
    refused("{ not json");
    // A scheme as a byte, as version 2 wrote it, is not read.
    refused(r#"{"type":"publicKey","scheme":6,"key":"AQID"}"#);
    let account = bs58::encode([3u8; 32]).into_string();
    let nonce = hex::encode([4u8; 32]);
    refused(&format!(
        r#"{{"type":"contextNote","message":"{nonce}","authorizations":[{{"account":"{account}","scheme":1,"nonce":"{nonce}","leafFloor":0}}]}}"#
    ));
}

#[test]
fn a_frame_of_another_version_is_refused() {
    let frame = encode_frames(b"abc", 64).unwrap().remove(0);
    let mut bytes = frame.encode();
    for version in [2, VERSION + 1] {
        bytes[4] = version;
        assert_eq!(
            parse_frame(&bytes),
            Err(ProtocolError::UnsupportedVersion(version))
        );
    }
}

#[test]
fn a_code_of_another_transfer_at_a_place_already_held_starts_it_over() {
    let payload = vec![7u8; 2000];
    let frames = encode_frames(&payload, DEFAULT_CHUNK).unwrap();
    let mut asm = Assembler::new();
    assert_eq!(asm.push(frames[0].clone()), Ok(None));
    // The same code again changes nothing.
    assert_eq!(asm.push(frames[0].clone()), Ok(None));
    // Another chunk claiming the same place and transfer.
    let mut other = frames[0].clone();
    other.chunk[0] ^= 1;
    assert_eq!(asm.push(other), Err(ProtocolError::ConflictingFrame));
    assert_eq!(asm.received(), 0);
    // Scanned again, the real codes complete it.
    let mut done = None;
    for frame in frames {
        done = asm.push(frame).unwrap();
    }
    assert_eq!(done, Some(payload));
}

#[test]
fn a_payload_that_is_not_what_its_id_names_is_refused() {
    let payload = vec![7u8; 100];
    let mut frame = encode_frames(&payload, DEFAULT_CHUNK).unwrap().remove(0);
    // Another payload with a matching CRC passes the old check: only the
    // id, a hash of the payload, tells them apart.
    let forged = vec![8u8; 100];
    frame.chunk[..100].copy_from_slice(&forged);
    frame.crc32 = crc32(&forged);
    let mut asm = Assembler::new();
    assert_eq!(asm.push(frame), Err(ProtocolError::CorruptPayload));
    // Refused, the transfer can be scanned again from the start.
    assert_eq!(asm.expected(), 0);
}

#[test]
fn a_key_with_no_wallet_travels_with_its_account_and_round_trips() {
    let mut seed = sub_account();
    seed.keys.push(WalletKey {
        role: KeyRole::Key { verifier: [9; 32] },
        label: String::new(),
        key: vec![3; 1312],
    });
    let object = QrObject::SeedKeys(seed);
    let encoded = encode_object(&object).unwrap();
    assert_eq!(decode_object(&encoded).unwrap(), object);
    let json = payload_json(std::slice::from_ref(&object)).unwrap();
    assert!(json.contains("\"role\": \"key\""), "{json}");
    assert_eq!(parse_payload_json(&json).unwrap(), vec![object]);
}

#[test]
fn a_key_with_no_wallet_is_refused_on_its_own() {
    let alone = QrObject::WalletKeys(vec![WalletKey {
        role: KeyRole::Key { verifier: [9; 32] },
        label: String::new(),
        key: vec![3; 1312],
    }]);
    assert_eq!(encode_object(&alone), Err(ProtocolError::BadObject));
    assert!(!KeyRole::Key { verifier: [9; 32] }.is_address());
}

/// The objects a build before kind 9 decodes: every kind up to 8, with the
/// same tags and fields.
#[derive(Debug, wincode::SchemaRead)]
#[allow(dead_code)]
enum BeforeMoveProof {
    #[wincode(tag = 1)]
    Transaction(Vec<u8>),
    #[wincode(tag = 2)]
    Signature(Signed),
    #[wincode(tag = 3)]
    Context(TxContext),
    #[wincode(tag = 4)]
    PublicKey {
        verifier: [u8; PUBKEY_BYTES],
        key: Vec<u8>,
    },
    #[wincode(tag = 5)]
    WalletKeys(Vec<WalletKey>),
    #[wincode(tag = 6)]
    KeyRotation(KeyRotation),
    #[wincode(tag = 7)]
    AccountState(AccountState),
    #[wincode(tag = 8)]
    SeedKeys(SeedKeys),
}

/// `payload` as a build before kind 9 decodes it.
fn decode_before_move_proof(payload: &[u8]) -> Option<Vec<BeforeMoveProof>> {
    use wincode::config::Configuration;
    use wincode::len::UseIntLen;
    let config = Configuration::default()
        .with_length_encoding::<UseIntLen<u16>>()
        .with_tag_encoding::<u8>()
        .with_preallocation_size_limit::<MAX_PAYLOAD>();
    wincode::config::deserialize_exact(payload, config).ok()
}

#[test]
fn a_build_before_move_proofs_refuses_a_state_shown_with_one_whole() {
    let state = AccountState {
        account: [3; PUBKEY_BYTES],
        verifier: [7; 32],
        nonce: [5; 32],
        leaf_floor: 0,
        key: vec![9; 41],
    };
    // The state alone, as an online device shows it when there is no move
    // to prove, still reads there.
    let alone = encode_object(&QrObject::AccountState(state.clone())).unwrap();
    assert!(matches!(
        decode_before_move_proof(&alone).as_deref(),
        Some([BeforeMoveProof::AccountState(_)])
    ));
    // With the proof beside it, nothing of the payload is taken: not even
    // the state that comes first.
    let proof = MoveProof {
        account: state.account,
        nonce: state.nonce,
        signature_sha256: [1; 32],
    };
    let both =
        encode_payload(&[QrObject::AccountState(state), QrObject::MoveProof(proof)]).unwrap();
    assert!(decode_before_move_proof(&both).is_none());
}

/// What a build from before v2 transactions decodes a signature as: the
/// three kinds it had, with the same tags and fields.
#[derive(Debug, wincode::SchemaRead)]
#[allow(dead_code)]
enum BeforeV2Signed {
    #[wincode(tag = 0)]
    Transaction {
        pubkey: [u8; PUBKEY_BYTES],
        signature: [u8; SIGNATURE_BYTES],
    },
    #[wincode(tag = 1)]
    Authorization {
        authority: [u8; PUBKEY_BYTES],
        signature: [u8; SIGNATURE_BYTES],
    },
    #[wincode(tag = 2)]
    AccountAuthorization {
        account: [u8; PUBKEY_BYTES],
        nonce: [u8; 32],
        signature: Vec<u8>,
    },
}

/// The objects a build from before v2 transactions decodes: every kind it
/// had, its signatures as [`BeforeV2Signed`].
#[derive(Debug, wincode::SchemaRead)]
#[allow(dead_code)]
enum BeforeV2 {
    #[wincode(tag = 1)]
    Transaction(Vec<u8>),
    #[wincode(tag = 2)]
    Signature(BeforeV2Signed),
    #[wincode(tag = 3)]
    Context(TxContext),
    #[wincode(tag = 4)]
    PublicKey {
        verifier: [u8; PUBKEY_BYTES],
        key: Vec<u8>,
    },
    #[wincode(tag = 5)]
    WalletKeys(Vec<WalletKey>),
    #[wincode(tag = 6)]
    KeyRotation(KeyRotation),
    #[wincode(tag = 7)]
    AccountState(AccountState),
    #[wincode(tag = 8)]
    SeedKeys(SeedKeys),
    #[wincode(tag = 9)]
    MoveProof(MoveProof),
}

/// `payload` as a build from before v2 transactions takes it: decoded, then
/// each transaction checked as it checked one, a v1 wire of at most 4,096
/// bytes. `None` when it refuses the payload.
fn decode_before_v2(payload: &[u8]) -> Option<Vec<BeforeV2>> {
    use wincode::config::Configuration;
    use wincode::len::UseIntLen;
    let config = Configuration::default()
        .with_length_encoding::<UseIntLen<u16>>()
        .with_tag_encoding::<u8>()
        .with_preallocation_size_limit::<MAX_PAYLOAD>();
    let objects: Vec<BeforeV2> = wincode::config::deserialize_exact(payload, config).ok()?;
    objects
        .iter()
        .all(|object| match object {
            BeforeV2::Transaction(wire) => {
                wire.first() == Some(&V1_PREFIX) && wire.len() <= MAX_TRANSACTION_SIZE
            }
            _ => true,
        })
        .then_some(objects)
}

#[test]
fn a_build_before_v2_refuses_what_carries_one_whole_and_reads_the_rest() {
    // What it read before, it still reads: a v1 transaction and an Ed25519
    // signature, which is also what an Ed25519 signer of a v2 transaction
    // sends.
    let v1 = encode_payload(&[
        QrObject::Transaction(v1_wire(MAX_TRANSACTION_SIZE)),
        QrObject::Signature(Signed::Transaction {
            pubkey: [1; 32],
            signature: [2; 64],
        }),
    ])
    .unwrap();
    assert!(matches!(
        decode_before_v2(&v1).as_deref(),
        Some([BeforeV2::Transaction(_), BeforeV2::Signature(_)])
    ));
    // A v2 transaction, small or large, is refused whole: never read as a
    // v1 one, nor cut.
    for len in [200, MAX_TRANSACTION_SIZE, MAX_V2_TRANSACTION_SIZE] {
        let v2 = encode_object(&QrObject::Transaction(v2_wire(len))).unwrap();
        assert!(decode_before_v2(&v2).is_none(), "{len}");
    }
    // A typed signature is a tag it does not know: the payload is refused
    // whole, the Ed25519 signature beside it included.
    let typed = encode_payload(&[
        QrObject::Signature(Signed::Transaction {
            pubkey: [1; 32],
            signature: [2; 64],
        }),
        QrObject::Signature(Signed::TypedTransaction {
            entry: ml_dsa_44_entry(),
        }),
    ])
    .unwrap();
    assert!(decode_before_v2(&typed).is_none());
    // And so is the JSON of each, as text pasted there.
    let mut json = payload_json(&[QrObject::Signature(Signed::TypedTransaction {
        entry: ml_dsa_44_entry(),
    })])
    .unwrap();
    assert!(json.contains(r#""signs": "typedTransaction""#), "{json}");
    json = json.replace("typedTransaction", "poem");
    assert_eq!(parse_payload_json(&json), Err(ProtocolError::BadObject));
}
