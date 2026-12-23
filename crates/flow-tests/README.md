# flow-tests

Nothing ships from this crate. Its tests run what `wallet-core` builds and the use cases of `wallet-flows` against something that executes them: the real on-chain programs in an in-process VM (`tests/integration`), and a node that takes v2 transactions (`tests/v2_live.rs`).

## The flows in litesvm are off

`tests/integration` (257 tests, and 3 that run only when asked) is not built and not run, here or in CI. The code is all in place.

- **Why.** v2 transactions with typed signatures (SIMD-0759) are on the Solana SDK's unreleased `transaction-v2` branch (blueshift-gg/solana-sdk), and the workspace takes `solana-address` 2.9 and `solana-hash` 4.7 from it, with the other SDK crates the root `Cargo.toml` lists under `[patch.crates-io]`. litesvm 0.18.4, the newest, requires `solana-address <2.9` and `solana-hash ~4.6`. Cargo keeps one copy of a crate at one major version for everything that asks crates.io for it, so with litesvm in the tree, behind a feature or not, every crate of the workspace is held to those two from crates.io, while the branch's crates use their own: `Address` and `Hash` become two types each and nothing builds. litesvm also runs `solana-transaction` 4 and `solana-keypair` 3, where the workspace is on 6 and 4.
- **What is off.** `litesvm` and `agave-feature-set` are commented out in `Cargo.toml`, and the `integration` test needs the feature `litesvm`, which nothing turns on. `cargo test -p flow-tests` and Clippy build the rest. Cargo.lock lost the 76 packages only litesvm brought (the SVM's programs and syscalls, `solana-zk-sdk`, the `ark-*` curves, `k256`).
- **What still covers it.** The unit tests of `wallet-core` and `wallet-flows` against their fake node, which run as before. Nothing else executes a built transaction in the real programs: until this is back, run the flows by hand against a local validator (`scripts/drive-desktop.mjs` with `DRIVE_RPC`, in [AGENTS.md](../../AGENTS.md#driving-the-desktop-app)) for a change to what a program is sent.
- **Turning it back on.** When a litesvm release takes `solana-address` 2.9 and `solana-hash` 4.7 or later (or the SDK revision is moved onto versions litesvm 0.18 takes):
  1. Uncomment `litesvm` and `agave-feature-set` in `Cargo.toml`, at the versions that release needs, and delete the `[features]` and `[[test]]` sections above them.
  2. `cargo metadata` must resolve, and Cargo.lock must name `solana-address` and `solana-hash` once each. The crates that come back are new to the lock, so the [seven-day rule](../../docs/releasing.md#updating-dependencies) applies to them.
  3. `tests/integration/support` hands litesvm a `solana_transaction::versioned::VersionedTransaction` read from a wire, and reads its `TransactionError`. If litesvm is still on `solana-transaction` 4 then, name that version beside the workspace's as `wallet-rpc` does (`solana-transaction-agave`) and use it in those three places (`support/mod.rs`, `support/node.rs`, `support/templates.rs`).
  4. In `.github/workflows/ci.yml`, uncomment the steps of the `flows` job that fetch the programs.
  5. `node scripts/fetch-programs.mjs`, then `cargo test -p flow-tests`: 257 pass.

## Against a node

`tests/v2_live.rs` sends v2 transactions to a node through the code the app sends and follows them with (`wallet-rpc`). It runs only when asked, and refuses mainnet-beta, devnet and testnet by their genesis hash:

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
