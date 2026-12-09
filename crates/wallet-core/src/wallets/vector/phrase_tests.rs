use super::*;
use sha2::{Digest, Sha256};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const OLD: PhraseDerivation = PhraseDerivation::NodeKey;
const NEW: PhraseDerivation = PhraseDerivation::Slip0174;

#[test]
fn a_phrase_makes_the_same_keys_every_time_and_pins_them() {
    assert_eq!(PhraseDerivation::NEW, NEW);
    assert_eq!(PhraseDerivation::default(), OLD);
    for (derivation, pinned_seed, pinned_key) in [
        (OLD, PINNED_OLD_SEED_0, PINNED_OLD_KEY_0_HASH),
        (NEW, PINNED_NEW_SEED_0, PINNED_NEW_KEY_0_HASH),
    ] {
        let first = phrase_seed(PHRASE, SchemeId::Xmss, derivation, 0).unwrap();
        let second = phrase_seed(PHRASE, SchemeId::Xmss, derivation, 1).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            first,
            phrase_seed(PHRASE, SchemeId::Xmss, derivation, 0).unwrap()
        );
        // Only a scheme whose key moves on is made from a phrase, and each
        // has its own magic string.
        assert!(phrase_seed(PHRASE, SchemeId::Winternitz, derivation, 0).is_err());
        // Spacing does not matter; the words do.
        let spaced = PHRASE.replace(' ', "   ");
        assert_eq!(
            first,
            phrase_seed(&spaced, SchemeId::Xmss, derivation, 0).unwrap()
        );

        // Pinned: changing the derivation changes every key made from a
        // phrase.
        assert_eq!(hex::encode(first), pinned_seed);
        let (public, _) = phrase_key(PHRASE, SchemeId::Xmss, derivation, 0).unwrap();
        assert_eq!(&hex::encode(Sha256::digest(&public))[..16], pinned_key);
    }
}

/// Airlock 0.4.0 and earlier: these two must never change.
const PINNED_OLD_SEED_0: &str = "ed626d6c3921e6f9d30fa3b3ae7e826bf21fca1c2e449cf66c76776bfe084a5e";
const PINNED_OLD_KEY_0_HASH: &str = "61ecd8d18a520f32";
const PINNED_NEW_SEED_0: &str = "d7e7dc860f11524a57b1c980776c4e47ac24e16c82329ab5dd164de8bc84912a";
const PINNED_NEW_KEY_0_HASH: &str = "f2246cdb16220731";

#[test]
fn the_new_seed_is_the_old_one_through_slip_0174s_key_generation_step() {
    for index in [0, 1, 7] {
        let old = phrase_seed(PHRASE, SchemeId::Xmss, OLD, index).unwrap();
        let new = phrase_seed(PHRASE, SchemeId::Xmss, NEW, index).unwrap();
        assert_eq!(*new, key_seed(&old));
        assert_ne!(new, old);
    }
}

#[test]
fn the_key_an_account_holds_is_found_again_by_its_number() {
    for derivation in [OLD, NEW] {
        let (second, _) = phrase_key(PHRASE, SchemeId::Xmss, derivation, 1).unwrap();
        assert_eq!(
            find_phrase_key(PHRASE, SchemeId::Xmss, derivation, &second, 2),
            Ok(1)
        );
        assert_eq!(
            find_phrase_key(PHRASE, SchemeId::Xmss, derivation, &second, 0),
            Err(VectorError::NotFromPhrase { searched: 0 })
        );
    }
    // A key of one derivation is not among the other's.
    let (old, _) = phrase_key(PHRASE, SchemeId::Xmss, OLD, 1).unwrap();
    assert_eq!(
        find_phrase_key(PHRASE, SchemeId::Xmss, NEW, &old, 2),
        Err(VectorError::NotFromPhrase { searched: 2 })
    );
}

#[test]
fn a_bad_phrase_and_a_key_that_never_moves_are_refused() {
    assert_eq!(
        phrase_seed("abandon abandon", SchemeId::Xmss, NEW, 0),
        Err(VectorError::BadPhrase)
    );
    let bad_checksum = PHRASE.replace("about", "abandon");
    assert_eq!(
        normalize_key_phrase(&bad_checksum),
        Err(VectorError::BadPhrase)
    );
    assert!(phrase_key(PHRASE, SchemeId::MlDsa44, NEW, 0).is_err());
    assert_eq!(new_key_phrase().split_whitespace().count(), 24);
}

/// A seed, a path, then the node's private key, chain code and key seed.
type Vector<'a> = (&'a [u8], &'a [u32], &'a str, &'a str, &'a str);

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
        ),
        (
            &one,
            &[0],
            "6d00b54eedfac86da354a5573b962bffe5bd03ff5fcf08b1d1fca2f86a515902",
            "6a9641b62d8a7ecf084a3ae1d906e965ad811e394825b65cb6f7792bee9c0b8a",
            "0df01699a25b5a432e98570ad9fa2d124f1188ae5787cdbfcece45ffb7ecb8cc",
        ),
        (
            &one,
            &[0, 1],
            "d64f0f29c286773b984229e6b03e4485eea1b16ff4aaa9caedeab673028ca934",
            "96b4dad1ce9887a70014c031cb0da09be556c887da10c3a26a9ac32aaef51b9f",
            "e2033cc94157be0a21aff40600bf2e30f420900d69bb0f39ee90eac3a6028fcd",
        ),
        (
            &one,
            &[0, 1, 2],
            "873dd58e4fd6dbe62cf9ac035d6f721d441c6b83c9402d9aa0d3e3327e631fa3",
            "6e89f17df4800aa7d8337487e13e03b3d9bf94502c8f0294d6f51f569d121787",
            "9f07aa1387375d13addd8748fdfae5b1fb95f156304381966ff0ae00ce627e23",
        ),
        (
            &two,
            &[],
            "276a8c4130aba34415d61901a6a68d128a952ed2b16d253d1df23f5aa1105383",
            "ecd24de9a9d883e0133e52bdd59dececd1b612c445cf707f9f9370ba85c8533a",
            "2e0fb108bf8fd981e8c176e5489eb9d1010714a3ff8094c3aaffe17e5472c4fd",
        ),
        (
            &two,
            &[0],
            "16f85a7994d1fd0bceaab76f20e8224f07fad035003447b2a408a67ccc031cf6",
            "f8c8a7bf379a53082a4723af8f59cc058a962ac33a94716ced7cd9f9342c6404",
            "680646d84341b48a05234b2e9a9cf6a9efaabc595f0ddc48d508436cd07855ae",
        ),
        (
            &two,
            &[0, MAX],
            "17853bce21d6a08cfb889881835a54c2869855decfc97cc754ffda45d4f6a3ca",
            "9948eb227ee6131eb81713fd415bb9456198e50834c0c3ba40f16ff38ae0f6e5",
            "286f17a7f8bb65e8eb4e356d1d500e6b2f927b4fc70159984e518028901f489f",
        ),
    ];
    for (seed, path, private, chain_code, seed_of_key) in vectors {
        let (key, chain) = node_of_seed(b"ML-DSA-44 seed", seed, path);
        assert_eq!(key, unhex(private), "private key at {path:?}");
        assert_eq!(chain, unhex(chain_code), "chain code at {path:?}");
        assert_eq!(key_seed(&key), unhex(seed_of_key), "key seed at {path:?}");
    }
}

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
