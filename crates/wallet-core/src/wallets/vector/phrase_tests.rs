use super::*;
use crate::keys::derive::sub_account_path;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes};
use sha2::{Digest, Sha256};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
#[test]
fn a_phrase_makes_the_same_keys_every_time_and_pins_them() {
    let first = phrase_seed(PHRASE, SchemeId::Xmss, 0).unwrap();
    let second = phrase_seed(PHRASE, SchemeId::Xmss, 1).unwrap();
    assert_ne!(first, second);
    assert_eq!(first, phrase_seed(PHRASE, SchemeId::Xmss, 0).unwrap());
    // Spacing does not matter; the words do.
    let spaced = PHRASE.replace(' ', "   ");
    assert_eq!(first, phrase_seed(&spaced, SchemeId::Xmss, 0).unwrap());

    // Pinned: changing the derivation changes every key made from a phrase.
    assert_eq!(hex::encode(first), PINNED_SEED_0);
    let (public, _) = phrase_key(PHRASE, SchemeId::Xmss, 0).unwrap();
    assert_eq!(
        &hex::encode(Sha256::digest(&public))[..16],
        PINNED_KEY_0_HASH
    );
}

const PINNED_SEED_0: &str = "d7e7dc860f11524a57b1c980776c4e47ac24e16c82329ab5dd164de8bc84912a";
const PINNED_KEY_0_HASH: &str = "f2246cdb16220731";

#[test]
fn the_seed_is_the_nodes_key_through_slip_0174s_key_generation_step() {
    // The node's key itself was the seed in Airlock 0.4.0 and earlier, and
    // this is its known answer from then.
    let (key, _) = node(b"Vector XMSS seed", PHRASE, &[0, 0, 0]).unwrap();
    assert_eq!(
        hex::encode(key),
        "ed626d6c3921e6f9d30fa3b3ae7e826bf21fca1c2e449cf66c76776bfe084a5e"
    );
    let seed = phrase_seed(PHRASE, SchemeId::Xmss, 0).unwrap();
    assert_eq!(seed, key_seed(&key, 32));
    assert_ne!(*seed, key);
}

#[test]
fn the_key_an_account_holds_is_found_again_by_its_number() {
    let (second, _) = phrase_key(PHRASE, SchemeId::Xmss, 1).unwrap();
    assert_eq!(find_phrase_key(PHRASE, SchemeId::Xmss, &second, 2), Ok(1));
    assert_eq!(
        find_phrase_key(PHRASE, SchemeId::Xmss, &second, 0),
        Err(VectorError::NotFromPhrase { searched: 0 })
    );
}

#[test]
fn a_bad_phrase_is_refused() {
    assert_eq!(
        phrase_seed("abandon abandon", SchemeId::Xmss, 0),
        Err(VectorError::BadPhrase)
    );
    let bad_checksum = PHRASE.replace("about", "abandon");
    assert_eq!(
        normalize_key_phrase(&bad_checksum),
        Err(VectorError::BadPhrase)
    );
    assert_eq!(new_key_phrase().split_whitespace().count(), 24);
}

/// A seed, a path, then the node's private key, chain code and key seed,
/// and the SHA-256 of the ML-DSA-44 public key.
type Vector<'a> = (&'a [u8], &'a [u32], &'a str, &'a str, &'a str, &'a str);

fn unhex(text: &str) -> [u8; 32] {
    hex::decode(text).unwrap().try_into().unwrap()
}

#[test]
fn the_tree_and_the_key_seed_are_slip_0174s() {
    // SLIP-0174 (draft, paxosglobal/slips at fcdc257), test vectors 1 and 2
    // for ML-DSA-44: each node's private key and chain code, and the 32-byte
    // key seed its key generation step makes of the private key. The step is
    // the same for every algorithm whose seed is 32 bytes.
    const MAX: u32 = 0x7fff_ffff;
    let one = hex::decode("000102030405060708090a0b0c0d0e0f").unwrap();
    let two = hex::decode(concat!(
        "fffcf9f6f3f0edeae7e4e1dedbd8d5d2cfccc9c6c3c0bdbab7b4b1aeaba8a5a2",
        "9f9c999693908d8a8784817e7b7875726f6c696663605d5a5754514e4b484542"
    ))
    .unwrap();
    let vectors: [Vector; 7] = [
        (
            &one,
            &[],
            "ac756033129f91856e7e6c5d02a250082b4bc06ca9c1fc0cbd2a4daf4b355c41",
            "bad2564b2fc5413b569caf520fd8e812490b25467721ba3a6d57d05b66449b9a",
            "2edbc9f84d98c576d468f669c2b4cc0258b3974d8d944b5ad20266b824d52a0c",
            "35f14c444d69739710d9eb6f219579853b4fe3ed46c46648676cd60280db29b9",
        ),
        (
            &one,
            &[0],
            "6d00b54eedfac86da354a5573b962bffe5bd03ff5fcf08b1d1fca2f86a515902",
            "6a9641b62d8a7ecf084a3ae1d906e965ad811e394825b65cb6f7792bee9c0b8a",
            "0df01699a25b5a432e98570ad9fa2d124f1188ae5787cdbfcece45ffb7ecb8cc",
            "f80a5eae59ca9eb55f8f61481b01723ae760a866760168ffe1fc2901a439769a",
        ),
        (
            &one,
            &[0, 1],
            "d64f0f29c286773b984229e6b03e4485eea1b16ff4aaa9caedeab673028ca934",
            "96b4dad1ce9887a70014c031cb0da09be556c887da10c3a26a9ac32aaef51b9f",
            "e2033cc94157be0a21aff40600bf2e30f420900d69bb0f39ee90eac3a6028fcd",
            "270c171205795893e26e8330b1acf474bd6d2c2e058193dffcda90a17a3e822a",
        ),
        (
            &one,
            &[0, 1, 2],
            "873dd58e4fd6dbe62cf9ac035d6f721d441c6b83c9402d9aa0d3e3327e631fa3",
            "6e89f17df4800aa7d8337487e13e03b3d9bf94502c8f0294d6f51f569d121787",
            "9f07aa1387375d13addd8748fdfae5b1fb95f156304381966ff0ae00ce627e23",
            "61e4d73c9eb230296697d53313781d3fb706977c028bb86d180ed1c89940752d",
        ),
        (
            &two,
            &[],
            "276a8c4130aba34415d61901a6a68d128a952ed2b16d253d1df23f5aa1105383",
            "ecd24de9a9d883e0133e52bdd59dececd1b612c445cf707f9f9370ba85c8533a",
            "2e0fb108bf8fd981e8c176e5489eb9d1010714a3ff8094c3aaffe17e5472c4fd",
            "aea26ba6f6b530dfdbb387dbbd3d5577bfc010776104459e2b3724a2aafff580",
        ),
        (
            &two,
            &[0],
            "16f85a7994d1fd0bceaab76f20e8224f07fad035003447b2a408a67ccc031cf6",
            "f8c8a7bf379a53082a4723af8f59cc058a962ac33a94716ced7cd9f9342c6404",
            "680646d84341b48a05234b2e9a9cf6a9efaabc595f0ddc48d508436cd07855ae",
            "bb4570d57e4012c7760359cbbdc30605a177365d02ce0cdbf729034d5be36202",
        ),
        (
            &two,
            &[0, MAX],
            "17853bce21d6a08cfb889881835a54c2869855decfc97cc754ffda45d4f6a3ca",
            "9948eb227ee6131eb81713fd415bb9456198e50834c0c3ba40f16ff38ae0f6e5",
            "286f17a7f8bb65e8eb4e356d1d500e6b2f927b4fc70159984e518028901f489f",
            "6c2aa4c18dc93141f3e76e1d299efa83eb2744f3869b4fa04d3edde0131819e7",
        ),
    ];
    for (seed, path, private, chain_code, seed_of_key, public) in vectors {
        let (key, chain) = node_of_seed(b"ML-DSA-44 seed", seed, path);
        assert_eq!(key, unhex(private), "private key at {path:?}");
        assert_eq!(chain, unhex(chain_code), "chain code at {path:?}");
        let z: [u8; 32] = key_seed(&key, 32).as_slice().try_into().unwrap();
        assert_eq!(z, unhex(seed_of_key), "key seed at {path:?}");
        // The key itself, as FIPS 204's ML-DSA.KeyGen_internal makes it of
        // the key seed.
        let (public_key, _) = ml_dsa_44::KG::keygen_from_seed(&z);
        assert_eq!(
            hex::encode(Sha256::digest(public_key.into_bytes())),
            public,
            "public key at {path:?}"
        );
    }
}

#[test]
fn an_ed25519_key_is_slip_0010s() {
    // SLIP-0010 and SLIP-0174, test vector 1 for ed25519: the node's key is
    // the private key.
    let seed = hex::decode("000102030405060708090a0b0c0d0e0f").unwrap();
    for (path, private, public) in [
        (
            &[0][..],
            "68e0fe46dfb67e368c75379acec591dad19df3cde26e63b93a8e704f1dade7a3",
            "8c8a13df77a28f3445213a0f432fde644acaa215fc72dcdf300d5efaa85d350c",
        ),
        (
            &[0, 1, 2][..],
            "92a5b23c0b8a99e37d07df3fb9966917f5d06e02ddbd909c7e184371463e9fc9",
            "ae98736566d30ed0e9d2f4486a64bc95740d89c7db33f52121f8ea8f76ff0fc1",
        ),
    ] {
        let (key, _) = node_of_seed(b"ed25519 seed", &seed, path);
        assert_eq!(hex::encode(key), private);
        let signer = KeypairSigner::from_seed(&key).unwrap();
        assert_eq!(hex::encode(signer.pubkey().to_bytes()), public);
    }
    // From a phrase, the secret a record keeps is that private key.
    let (public, secret) = phrase_key(PHRASE, SchemeId::Ed25519, 0).unwrap();
    assert_eq!(
        *secret,
        phrase_seed(PHRASE, SchemeId::Ed25519, 0).unwrap().to_vec()
    );
    let (key, _) = node(b"ed25519 seed", PHRASE, &[44, 501, 0, 0]).unwrap();
    assert_eq!(*secret, key);
    // It is the key a seed phrase wallet has at Solana's usual path.
    let usual = crate::keys::derive::keypair_at(PHRASE, "", "m/44'/501'/0'/0'").unwrap();
    assert_eq!(public, solana_signer::Signer::pubkey(&usual).to_bytes());
    assert_eq!(*secret, usual.secret_bytes().to_vec());
}

#[test]
fn the_keys_that_never_move_are_pinned_and_apart() {
    let mut seeds = Vec::new();
    for (scheme, pinned) in [
        (SchemeId::Ed25519, PINNED_ED25519),
        (SchemeId::MlDsa44, PINNED_MLDSA44),
        (SchemeId::Falcon512, PINNED_FALCON512),
    ] {
        let (public, secret) = phrase_key(PHRASE, scheme, 0).unwrap();
        assert_eq!(public.len(), scheme.key_len());
        // The same words make the same key, and the secret a record keeps.
        let again = phrase_key(PHRASE, scheme, 0).unwrap();
        assert_eq!((&public, &secret), (&again.0, &again.1));
        assert_eq!(
            &hex::encode(Sha256::digest(&public))[..16],
            pinned,
            "{scheme:?}"
        );
        seeds.push(phrase_seed(PHRASE, scheme, 0).unwrap());
    }
    // Each scheme has a tree of its own.
    seeds.push(phrase_seed(PHRASE, SchemeId::Xmss, 0).unwrap());
    for (i, seed) in seeds.iter().enumerate() {
        assert!(seeds[i + 1..].iter().all(|other| other != seed));
    }
}

const PINNED_ED25519: &str = "07c9c96b7616d460";
const PINNED_MLDSA44: &str = "5fd88fd3b7cd4157";
const PINNED_FALCON512: &str = "5cb35bfd66718789";

#[test]
fn the_tree_is_winterwallets_step_for_step() {
    // Winterwallet at 672fc67, core/tests/mnemonic.rs: under its magic
    // string, the node at wallet 0 / parent 0 / child 0, then its hardened
    // children 0 (the first scalar) and 17 (the last checksum scalar, N=16).
    let phrase = "earn foster affair make exclude object spring oppose one hollow garage kind";
    let (key, chain) = node(b"Winternitz seed", phrase, &[0, 0, 0]).unwrap();
    assert_eq!(
        hardened_child(&key, &chain, 0).0,
        [
            164, 137, 216, 51, 111, 169, 142, 239, 113, 82, 90, 41, 78, 207, 49, 227, 244, 190,
            165, 199, 162, 239, 152, 191, 15, 151, 156, 180, 239, 59, 94, 121,
        ]
    );
    assert_eq!(
        hardened_child(&key, &chain, 17).0,
        [
            66, 231, 115, 99, 93, 127, 202, 150, 2, 62, 233, 121, 122, 138, 241, 229, 8, 138, 133,
            41, 125, 139, 108, 9, 227, 127, 80, 87, 189, 114, 145, 60,
        ]
    );
}

fn key_hash(public: &[u8]) -> String {
    hex::encode(Sha256::digest(public))[..16].to_string()
}

#[test]
fn the_phrase_functions_are_the_tree_at_sub_account_0_with_no_passphrase() {
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    for scheme in [
        SchemeId::Ed25519,
        SchemeId::MlDsa44,
        SchemeId::Falcon512,
        SchemeId::Xmss,
    ] {
        assert_eq!(
            phrase_key(PHRASE, scheme, 0).unwrap(),
            tree_key(&seed, scheme, 0, 0).unwrap(),
            "{scheme:?}"
        );
    }
    // A phrase's Ed25519 number is the sub-account, and XMSS's the key.
    assert_eq!(
        phrase_key(PHRASE, SchemeId::Ed25519, 2).unwrap(),
        tree_key(&seed, SchemeId::Ed25519, 2, 0).unwrap()
    );
    assert_eq!(
        phrase_key(PHRASE, SchemeId::Xmss, 2).unwrap(),
        tree_key(&seed, SchemeId::Xmss, 0, 2).unwrap()
    );
}

#[test]
fn sub_account_1_of_each_scheme_is_pinned_and_apart_from_0() {
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    for (scheme, pinned) in [
        (SchemeId::Ed25519, PINNED_SUB1_ED25519),
        (SchemeId::MlDsa44, PINNED_SUB1_MLDSA44),
        (SchemeId::Falcon512, PINNED_SUB1_FALCON512),
        (SchemeId::Xmss, PINNED_SUB1_XMSS),
    ] {
        let (public, secret) = tree_key(&seed, scheme, 1, 0).unwrap();
        assert_eq!(public.len(), scheme.key_len(), "{scheme:?}");
        assert_eq!(key_hash(&public), pinned, "{scheme:?}");
        let (zero, zero_secret) = tree_key(&seed, scheme, 0, 0).unwrap();
        assert_ne!(public, zero, "{scheme:?}");
        assert_ne!(secret, zero_secret, "{scheme:?}");
    }
    // The next XMSS key of sub-account 1 is neither its first nor
    // sub-account 0's second.
    let (next, _) = tree_key(&seed, SchemeId::Xmss, 1, 1).unwrap();
    assert_eq!(key_hash(&next), PINNED_SUB1_XMSS_1);
    assert_ne!(next, tree_key(&seed, SchemeId::Xmss, 0, 1).unwrap().0);
    assert_ne!(next, tree_key(&seed, SchemeId::Xmss, 1, 0).unwrap().0);
    // Ed25519 at sub-account 1 is the key Solana wallets have at their
    // second account.
    let (public, secret) = tree_key(&seed, SchemeId::Ed25519, 1, 0).unwrap();
    let (at, address) = seed.ed25519_at(&sub_account_path(1)).unwrap();
    assert_eq!(public, address.to_bytes());
    assert_eq!(*secret, at);
}

const PINNED_SUB1_ED25519: &str = "00d3dcefefb8e7a3";
const PINNED_SUB1_MLDSA44: &str = "94bbc12eb034dc1f";
const PINNED_SUB1_FALCON512: &str = "6fb03475e0e08ba1";
const PINNED_SUB1_XMSS: &str = "612da746a528746a";
const PINNED_SUB1_XMSS_1: &str = "95cf031e342a9459";

#[test]
fn a_passphrase_changes_every_schemes_key() {
    let plain = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let guarded = Bip39Seed::from_phrase(PHRASE, "TREZOR").unwrap();
    assert_ne!(plain.as_bytes(), guarded.as_bytes());
    assert_ne!(plain.mark(), guarded.mark());
    for (scheme, pinned) in [
        (SchemeId::Ed25519, PINNED_PASS_ED25519),
        (SchemeId::MlDsa44, PINNED_PASS_MLDSA44),
        (SchemeId::Falcon512, PINNED_PASS_FALCON512),
        (SchemeId::Xmss, PINNED_PASS_XMSS),
    ] {
        for sub in [0, 1] {
            let (public, secret) = tree_key(&guarded, scheme, sub, 0).unwrap();
            let (other, other_secret) = tree_key(&plain, scheme, sub, 0).unwrap();
            assert_ne!(public, other, "{scheme:?} at {sub}");
            assert_ne!(secret, other_secret, "{scheme:?} at {sub}");
        }
        let (public, _) = tree_key(&guarded, scheme, 0, 0).unwrap();
        assert_eq!(key_hash(&public), pinned, "{scheme:?}");
    }
}

const PINNED_PASS_ED25519: &str = "a7200963b93c7ef5";
const PINNED_PASS_MLDSA44: &str = "b566c2714d972486";
const PINNED_PASS_FALCON512: &str = "be792d83069f5545";
const PINNED_PASS_XMSS: &str = "8ab2e7e6d329c2b4";

#[test]
fn the_ed25519_tree_key_is_the_seed_phrase_wallets_at_every_sub_account() {
    for passphrase in ["", "secret"] {
        let seed = Bip39Seed::from_phrase(PHRASE, passphrase).unwrap();
        for sub in [0, 1, 7] {
            let usual = crate::keys::derive::keypair_at(PHRASE, passphrase, &sub_account_path(sub))
                .unwrap();
            let (public, secret) = tree_key(&seed, SchemeId::Ed25519, sub, 0).unwrap();
            assert_eq!(public, solana_signer::Signer::pubkey(&usual).to_bytes());
            assert_eq!(*secret, usual.secret_bytes().to_vec());
        }
    }
}

#[test]
fn a_key_of_a_sub_account_is_found_again_by_its_number() {
    let seed = Bip39Seed::from_phrase(PHRASE, "x").unwrap();
    let (second, _) = tree_key(&seed, SchemeId::Xmss, 3, 1).unwrap();
    assert_eq!(find_tree_key(&seed, SchemeId::Xmss, 3, &second, 2), Ok(1));
    assert_eq!(
        find_tree_key(&seed, SchemeId::Xmss, 0, &second, 2),
        Err(VectorError::NotFromPhrase { searched: 2 })
    );
    let (falcon, _) = tree_key(&seed, SchemeId::Falcon512, 3, 0).unwrap();
    assert_eq!(
        find_tree_key(&seed, SchemeId::Falcon512, 3, &falcon, 0),
        Ok(0)
    );
}

/// The public test phrase of the drive script and the docs: `abandon` 23
/// times, then `art`.
const TEST_PHRASE_24: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
    abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
    abandon abandon abandon abandon art";

#[test]
fn a_mayo2_key_is_made_of_24_bytes_under_its_own_magic_string() {
    // Our extension of SLIP-0174, which names no MAYO: the magic string in
    // the draft's form, the path of ML-DSA-44 and Falcon-512, and the key
    // pair step's KDF for 24 bytes (L = 192), which is not the first 24 of
    // the 32 bytes the other schemes take. Computed apart from this code, by
    // a re-implementation in Python of the derivation, and checked here.
    let (node_key, _) = node(b"MAYO-2 seed", TEST_PHRASE_24, &[0, 0, 0]).unwrap();
    let seed = phrase_seed(TEST_PHRASE_24, SchemeId::Mayo2, 0).unwrap();
    assert_eq!(
        hex::encode(&*seed),
        "3c0994cebdb629def9816e57ce1734d9d0d48ef66c93378d"
    );
    assert_eq!(*seed, *key_seed(&node_key, 24));
    assert_ne!(seed[..], key_seed(&node_key, 32)[..24]);
    // The seed is the compact secret key the record keeps, and the key is
    // `mayo2`'s of it.
    let (public, secret) = phrase_key(TEST_PHRASE_24, SchemeId::Mayo2, 0).unwrap();
    assert_eq!(*secret, *seed);
    assert_eq!(public.len(), SchemeId::Mayo2.key_len());
    assert_eq!(
        hex::encode(Sha256::digest(&public)),
        "225c3ac65efa99b218fb8811d89e7fb489ce69c495db80f47297028bcbfefe55"
    );
    // Its tree shares no node with the other schemes' under the same words.
    for other in [SchemeId::MlDsa44, SchemeId::Falcon512, SchemeId::Xmss] {
        assert_ne!(
            phrase_seed(TEST_PHRASE_24, other, 0).unwrap()[..24],
            seed[..],
            "{other:?}"
        );
    }
    // Sub-account 1 is another key.
    let bip39 = Bip39Seed::from_phrase(TEST_PHRASE_24, "").unwrap();
    assert_ne!(tree_key(&bip39, SchemeId::Mayo2, 1, 0).unwrap().0, public);
    assert_eq!(tree_key(&bip39, SchemeId::Mayo2, 0, 0).unwrap().0, public);
}
