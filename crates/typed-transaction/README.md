# typed-transaction

Solana v2 transactions with typed signatures, as proposed by SIMD-0759 "Typed Transaction Signers": build, serialize, parse, sign and verify them. A signer of a v2 transaction, the fee payer included, may be a key of a scheme other than Ed25519. The proposal enables one, ML-DSA-44 (FIPS 204).

The crate depends on no other crate of this workspace and on nothing that opens a connection. It builds for `wasm32-unknown-unknown`.

## Status

- It follows the proposal as it stood in [pull request 759](https://github.com/solana-foundation/solana-improvement-documents/pull/759) of solana-improvement-documents on 2026-12-16, whose status is **Idea**.
- **Nothing here has been run against a validator.** No validator, SDK, test validator or litesvm implements v2 transactions. The crate carries its own reference verifier, and its unit tests are the only check: transactions assembled by hand, ML-DSA-44 signatures verified with `solana-ml-dsa` (a second implementation), and a transaction made with OpenSSL and Python (a third) read back. The test to run once a node takes them is [below](#against-a-node).
- These parts are the least settled:
  - **The transaction id.** A v2 transaction cannot be named by its first signature, and the proposal leaves the replacement to [discussion 763](https://github.com/solana-foundation/solana-improvement-documents/discussions/763). `TransactionId` is that discussion's leading option, `sha256(message)` as 64 lowercase hexadecimal digits.
  - **The scheme list.** `0x00` Ed25519 and `0x01` ML-DSA-44. A transaction with any other scheme byte does not parse.
  - **The key derivation.** `MlDsa44Keypair::from_seed` is the one the proposal recommends, `KeyGen_internal(sha256("solana-ml-dsa-44-key-derive-v1" || seed))`. Validators do not enforce it, and `from_xi` and `from_expanded_bytes` take a key derived another way.

## The format

A v2 transaction is a v1 transaction (SIMD-0385) with the version byte 130 and typed signatures. It is at most 8,192 bytes.

```text
transaction = message || Signatures
message     = 0x82 || the body of a v1 message        (what every signer signs)
Signatures  = num_required_signatures entries, each
              scheme || bump || public_key || signature

  0x00 Ed25519    0 B bump     0 B key   64 B signature     65 B
  0x01 ML-DSA-44  1 B bump 1,312 B key 2,420 B signature 3,734 B
```

An Ed25519 entry is verified against the signer's address, as in v1. Any other entry must derive that address:

```text
create_program_address(
    &[b"typed-signer", &[scheme], &sha256(public_key), &[bump]],
    &system_program::ID,
)
```

which must be off the Ed25519 curve, and its signature must verify over the message with the inline public key.

An unsigned transaction already holds each signer's scheme, and for ML-DSA-44 its bump and public key, because they fix the entry's length. Only the signature bytes are zero until the signer signs.

## What it has

| | |
| --- | --- |
| `v2::Message` | A v1 message behind the version byte `0x82`: `try_compile`, `try_compile_with_config`, `serialize`, `deserialize`, `validate` |
| `Transaction` | `try_new`, `new_unsigned`, `try_partial_sign`, `replace_signature`, `serialize`, `deserialize`, `sanitize`, `message_data`, `verify_with_results`, `verify`, `id`, `uses_durable_nonce` |
| `TypedSignature`, `SignatureScheme`, `SignerDescription` | An entry, its scheme, and what an unsigned entry needs of its signer |
| `find_typed_signer_address`, `create_typed_signer_address` | The address of a key, at its canonical bump or at a given one |
| `verify_typed_signature` | The proposal's signature verification, for one entry |
| `TransactionView`, `write_signature` | The layout of a transaction's bytes, without copying its keys and signatures, and a signature written into them in place |
| `TypedSigner`, `MlDsa44Keypair` | Signers: every `solana_signer::Signer` is one, of scheme `0x00` |

The names are those of `solana_message::v1` and `solana_transaction::versioned::VersionedTransaction`, so that call sites move over if the SDK ships v2.

## What is reused and what is not

- **Reused from `solana-message`:** the whole message body. `v2::Message` wraps `v1::Message` and uses its compiler, encoder, decoder, `validate` and `TransactionConfig` unchanged, as the proposal says every field but `Signatures` is encoded and sanitized as in v1. `v2::Message::serialize` writes `0x82`. v1's `serialize`, which writes `0x81`, is reached only by asking for the v1 message by name (`as_v1`, `into_v1`).
- **Adapted from `solana-transaction` 4.3.0 (Apache-2.0):** the signer matching of `Transaction::try_new`, the signature count rules of `sanitize`, and `uses_durable_nonce`.
- **This crate's own:** the typed signature encoding, typed signer addresses, the transaction reader and writer, signature verification, `TransactionView` and the signers. ML-DSA-44 itself is `fips204`.

## Where the proposal leaves a choice

The crate's documentation says what was chosen at each. In short: v1's limit of 12 signatures is kept; a transaction is read (`deserialize`) and then checked (`sanitize`) in two steps, as in the SDK; Ed25519 entries are verified by the strict rules v1 uses today; an entry with no signature yet is written with zero signature bytes, as v1 writes 64 zero bytes.

## The golden transaction

`src/fixtures/openssl-ml-dsa-44.bin` is a transaction that none of this crate's code made: `src/fixtures/make-openssl-golden.py` derives its key and signs it with OpenSSL (3.5 or later) and writes its address and bytes in Python. The tests read it back.

## Against a node

`crates/flow-tests/tests/v2_live.rs` sends v2 transactions to a node through the code the app sends and follows them with (`wallet-rpc`). It runs only when asked, and refuses mainnet-beta, devnet and testnet by their genesis hash:

```bash
AIRLOCK_V2_RPC_URL=http://127.0.0.1:8899 \
  cargo test -p flow-tests --test v2_live -- --ignored --nocapture
```

- `AIRLOCK_V2_RPC_URL` (required): the node.
- `AIRLOCK_V2_FUNDER` (optional): an Ed25519 secret key in base58, or the path of a keypair file, that pays for the test's two wallets. Without it they are funded by airdrop.

It derives an ML-DSA-44 key and an Ed25519 key from seeds written in the test, **which are public: fund them only where SOL is worth nothing**. It gives each 0.1 SOL and sends:

1. a transfer paid and signed by the ML-DSA-44 typed signer alone;
2. one an Ed25519 key pays, with the ML-DSA-44 key as its second signer;
3. one with Ed25519 signers only;
4. two that must not land: the first with one bit of its ML-DSA-44 signature changed, and the first with another bump.

For each it prints the transaction in base64, the id the app follows it by in every form a node might name it by, what the node answered the send with, the form of lookup the node took, and what `getSignatureStatuses` and `getTransaction` answer to each form asked alone. It fails unless 1 to 3 are confirmed and neither of 4 lands.

What it prints is what `crates/wallet-rpc/src/naming.rs` is to be set from: that file holds every guess about how a node names a v2 transaction, and says what to change. Against a node that does not take v2 (`solana-test-validator` 3.1, for instance) the test funds its wallets and then fails at the first send, with the node's refusal.
