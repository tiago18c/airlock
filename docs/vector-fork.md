# Vector program fork

How Airlock pins the Vector program and its verifier programs, what we changed in the fork, how to rebase it, and the decisions and rules behind Vector wallets. How the app signs for Vector wallets is in [signing.md](signing.md).

## Pin

| What | Value |
| --- | --- |
| Upstream | [blueshift-gg/vector](https://github.com/blueshift-gg/vector), branch `feat/adapter` at `32c64b1` ("Initialize takes the verifier as an account"). Not merged into upstream's `master` when pinned (2026-12-11) |
| Fork | [tiago18c/vector](https://github.com/tiago18c/vector), branch `airlock/adapter` |
| Revision | `c196ab85e296180a0ad8463bbe049ccf5a4b8e94` (upstream `32c64b1` plus our three patches) |
| Dependencies | In `crates/wallet-core/Cargo.toml`, all by git at that revision: `vector-core` (the client crate), `vector-verifier`, and the verifier crates `vector-ed25519`, `vector-falcon512`, `vector-mldsa44`, `vector-winternitz` and `vector-xmss` with the feature `no-entrypoint` |
| Program IDs | Vector and five verifiers on devnet: see [Deployment](#deployment-devnet) |
| Binary pins | SHA-256 of each dumped program in `scripts/fetch-programs.mjs`; the `get-program-hash`, upgrade authority and IDL SHA-256 of each in `resources/program-builds.toml`; the on-chain IDL's SHA-256 of each in `crates/wallet-core/src/idl/builtin.rs` |

`deny.toml` allows that fork as the only git source. The libraries the verifiers build on (`brine-ed25519`, `solana-falcon512`, `solana-ml-dsa`, `solana-winternitz`, `solana-xmss`, `solana-shake`) come from crates.io. `vector-core` pins `ed25519-dalek` `=2.1.1`, so the lock holds 2.1.1. It also links the fork's secp256k1 and EIP-191 verifier crates, which bring `k256` 0.13; the app calls neither, and the advisory ignore for that `k256` stays in `deny.toml` until `vector-core` drops them.

Addresses under our program ID are not the addresses the same keys have under another deployment. A wallet made here does not move there. Upstream's branch declares the Vector ID `vectorcLBXJ2TuoKuUygkEi6FWqvBnbHDEDWoYamfjV` and placeholders for its verifiers. That ID was deployed on neither devnet nor mainnet on 2026-11-14; it was not checked again.

## Patches on the fork

Three commits on top of upstream `32c64b1`, each one thing, so they rebase and can be offered upstream on their own:

1. **Build as SBPF v3** (`82d22d8`). Devnet has SIMD-0500, which refuses to deploy SBPF v0, v1 and v2 programs, and a v3 build links static syscalls only. The dependencies that call syscalls take their `static-syscalls` features. `brine-ed25519` 0.7 declares `sol_curve_multiscalar_mul` the dynamic way, so the Ed25519 verifier moves to 1.0 and its `verify_strict`, which refuses a small-order key or R as 0.7's `verify` did, and hashes the challenge with the `sol_sha512` syscall (SIMD-0512). The fork's CI builds every program as v3, the default.
2. **Our program IDs** (`b7cf009`): `declare_id!` of Vector and of the Ed25519, Falcon-512, ML-DSA-44, Winternitz and XMSS verifiers, the TS SDK's IDs and the Readme. secp256k1 and EIP-191 keep upstream's placeholders and are not deployed. Addresses and messages follow from the IDs, so `fixtures/vectors.json` (the ignored `regenerate_vectors` test), `fixtures/program.json` and the PDAs, bumps and messages the Rust and TS tests pin change with them.
3. **Codama IDLs** (`c196ab8`) in `idl/`: `vector.json` (the seven instructions, the 112-byte header, the nonce account, the PDA and errors 0 to 6) and one file per deployed verifier (each `Verify`, told apart by the length of its data, ML-DSA-44's `Prepare` and `Close`, the Winternitz and XMSS errors), with display nodes. They are vendored unchanged as `crates/wallet-core/idls/vector.json` and `vector-<verifier>.json` (hyphens where the fork has underscores).

The fork's earlier patch, `verify_signature(scheme, identity, digest, signature)` in `vector-core`, is gone. The program it served checked signatures itself, and upstream's off-chain check rebuilt the message from every signer's key. Now each verifier program is also a library: its crate's `verify(identity, entry)` is the code the chain runs, and `wallets::vector::verify` calls it with what the account stores and the message the transaction names. There is nothing left to patch.

## Deployment (devnet)

Deployed on 2026-12-11 at new addresses. The deployments before it, `74mXFW7BSAAwc6zQC2uYKuDcWnz17HHXMWqLnEeg9BJv` (Vector 2.0) and `5N1aR1s42HnbnafoTcXR5sFRFqYAzqyp6aTZj4FQERDZ` (its SBPF v3 build, deployed on 2026-12-10 from fork revision `904c001`), are no longer the app's (see [Decisions](#decisions)).

| Program | ID | IDL account (program-metadata) | Last deploy slot | Bytes |
| --- | --- | --- | --- | --- |
| Vector | `DbtwJUKgyCDmYds6k1137Pq28hX9g12LtfCWLkDHAzib` | `AL1YwKAnjKr9pY7JBXHB72mUqL2S6PjopD6x1UaepZTF` | 531915609 | 28,200 |
| Ed25519 verifier | `HDNyTFV8Z7UKeyDiYbPGtcZu6GcpnXyhVvgDJ3tdvnEM` | `3YjzJSETg7NTLVT8z9UpMRz5udcNfAYg8JxjwbLkxPnw` | 531915704 | 12,096 |
| Falcon-512 verifier | `BaBGKiGZxNxfSfeRTFHyYWh15m11bqEj4Dj6eRhhFqfU` | `vCdKP82qKRKzjwpU6q5sAqQjqHJUkHM8KgkCB5C6XQ6` | 531918411 | 105,280 |
| ML-DSA-44 verifier | `6LoEpAAt7gL7o3QznFTBeCSAhMLWWhUShPsfvy1QjhFh` | `AJbzbfBXHLqTC6eqCMupBQvfaJL68qBB3a3uBVwHQKmV` | 531918472 | 279,480 |
| Winternitz verifier | `4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc` | `7aqjP8fvGVcRsrFHEkijgv653qehoRHUcj6WAie9EPKb` | 531918206 | 12,376 |
| XMSS verifier | `8g1iFffdk1rijdWT6dCTbnAdzB3FSc3bzeLAiUKcTrEp` | `FWKe5STKZDdkzEyhucnfvZDPRbPYQ1CeXo8MKZpwPqkW` | 531918304 | 14,248 |

| Claim | Result |
| --- | --- |
| Cluster | Devnet, upgradeable loader. All six are executable |
| Upgrade authority | `HfS8bGrFqfMCkh4wjUdTzqVQggx1eRc4V16SJycmVYJH`, for all six |
| Build | `cargo build-sbf --manifest-path programs/<name>/Cargo.toml` at the pinned revision, SBPF v3. Every deployed program is byte for byte that build (`solana program dump`), with no padding after it. The SHA-256 of each is in `scripts/fetch-programs.mjs`. The 4.x toolchain installed on the machine that built them is Agave 4.4.2 (`cargo-build-sbf` 4.5.0, platform-tools v1.57); the fork's CI uses Agave 4.4.1 |
| IDL | Each program publishes its IDL in a program-metadata account, byte for byte the fork's `idl/` file, and the vendored file is those bytes too. `builtin.rs` pins each to the chain's SHA-256 with `changes` saying the file is unchanged |
| Not deployed | The secp256k1 and EIP-191 verifiers. Their IDs are placeholders, and the app offers neither scheme |
| Reproducible build | Not checked on a second machine, nor in a container. Redeploy from a build anyone can repeat before mainnet |

Mainnet is in scope later ([D1](#decisions)): reproducible bytes, an audit of the deployed revision, and upgrade authorities that are not one hot key.

## What the adapter design changed for the app

Moving from Vector 2.0 (upstream `4b31a5d`, fork `904c001`, at `5N1aR1s4…`) to upstream's `feat/adapter` (2026-12-11):

- **Two programs check one signature.** Vector checks no signature. A scheme is a *verifier program*: the account names it in its header and in its address, and there is no scheme byte. Each signer of an advance has a `Verify` of its verifier, right before Vector's `Advance`, in the same transaction; neither calls the other. `SchemeId::verifier` and `SchemeId::from_verifier` map a scheme to its verifier and back, and a verifier this build does not know is refused (`UnknownVerifier`).
- **A `Verify` carries the signature.** Its accounts are the vector account and the message, both read-only; the message is 32 bytes used as an address, with no account there. Its data is `0 ‖ signature`, or `1 ‖ next key ‖ signature`. The `Advance`'s data is `[0, valid_until (u64 LE)]` and nothing else; its accounts are the vector accounts, each with a nonce account after it when it signs over one, then the instructions sysvar. Sizes of a `Verify`'s data, from `SchemeId::verify_len`: Ed25519 65, Falcon-512 667, ML-DSA-44 2,421, Winternitz 891, XMSS 1,083.
- **One message for every signer** (`vector::advance_message`). It is the SHA-256 of every instruction of the transaction but the `Verify`s, as the instructions sysvar holds them (each one's program, accounts with their signer and writable flags, and data), and the index of the `Advance`; then each signer is hashed in, in the `Advance`'s order: the nonce it signs over and what its `Verify` holds before the signature (the flag and any next key). Every key signs `"vector:" ‖ message`, 39 bytes; Winternitz and XMSS sign its SHA-256. The message is also every signer's next nonce.
- **What the message does not cover**: the blockhash, the transaction's compute and loaded-data limits (a v1 transaction keeps them in its header, not in instructions), the order of the message's keys, the fee payer unless an instruction names it, and the signatures in the `Verify`s. So a new blockhash keeps every Vector signature (`tx::renew`), and a relayer can pay for a transaction it did not build. A payer swap that puts the new payer into an instruction changes the message.
- **Every signer needs every signer's nonce**, since the message takes them all in. The context note carries each Vector signer's nonce. When any one moves before the transaction lands, every signature is void, and the `Verify`s name a message the transaction no longer makes: the app refuses to sign such a transaction (`MessageMismatch`). The `Verify`s name the message, so it is known before the transaction is compiled: a wrap is built with a placeholder (`PENDING_MESSAGE`), and the message computed and named (`name_message`) once every nonce is read.
- **The header is 112 bytes**: nonce, seed, verifier, the slot it was created in, its bump and its system PDA's bump, then the identity. The address is `["vector", sha256(verifier ‖ identity)]`. What an account stores is its *identity*, which is not always the key its holder has:

  | Scheme | Key (holder's) | Identity | Account |
  | --- | --- | --- | --- |
  | Ed25519 | 32 | the key, 32 | 144 |
  | Falcon-512 | 897 | the prepared key, 1,024 | 1,136 |
  | ML-DSA-44 | 1,312 | the expanded key, 20,544 | 20,656 |
  | Winternitz | 41 | the key that signs next, 41 | 153 |
  | XMSS | 41 | the key, then the lowest leaf that may sign (u32 LE), 45 | 157 |

- **ML-DSA-44 is created through a scratch account.** Its identity is too long for a transaction, so one transaction of six instructions creates it: `CreateAccount` of a scratch account of 20,544 bytes, the verifier's `Prepare` with the 1,312-byte key, three `Initialize`s (an account grows 10,240 bytes an instruction) and the verifier's `Close` of the scratch account back to the payer. The scratch account is a fresh keypair that signs the transaction, made and dropped inside `wallet_flows::vector::initialize`. The payer holds the rent for the scratch account as well as the account's until the transaction ends: `wallet_flows::vector::initialize_cost` gives both, and the create form shows the scratch account's as "Held while it is created", returned in the same transaction. Moved to a fresh blockhash (Rebuild, or Sign on an expired one), the transaction would need the dropped key again: `refresh_blockhash` takes the scratch account, which the chain has never seen, for a one-time key and puts a key made on the device in its place, so it stays signable. No other fee payer is offered for it, since `CreateAccount` names the payer. The transaction asks for 1,400,000 compute units and uses about 1.1M (see [Risks](#risks)).
- **Falcon-512 stores its prepared key**, computed off chain from the 897-byte wire key. Nothing checks it at `Initialize`, so the app refuses a key that does not prepare before an account is made for it.
- **An XMSS `Verify` names the next identity**: the same key at the leaf after the one that signs, or another key at leaf 0, and nothing else (`LeafUsed`, `TreeExhausted` otherwise). So whoever builds the transaction fixes the leaf the key signs with. See [Stateful keys](#stateful-keys-xmss-and-winternitz).
- **A Winternitz `Verify` always names the next 41-byte key**, and the verifier refuses the key that just signed (`KeyReused`, which the app's own check of a signature reports as `NextKeyIsCurrent`).
- **Winternitz and XMSS accounts may close again.** `KeyRotates` is gone. Closing gives up the address: anyone can create the account again for the first key, which then starts over at that key, and for XMSS at leaf 0. The app builds no `Close` for any Vector account, and what the device records keeps such an account from reusing a key or leaf (see [Stateful keys](#stateful-keys-xmss-and-winternitz)).
- **`Initialize` takes any identity.** The program no longer refuses an Ed25519 key of small order or in a second encoding; the verifier never verifies one, so an account made for it is stranded. The app still refuses such a key when one is pasted (`KeyRefused`).
- **Errors are renumbered.** Vector: 0 `NotTopLevel`, 1 `NotAdvanced`, 2 `ForeignNonce`, 3 `FreshNonce`, 4 `FreshVector`, 5 `Expired`, 6 `ListedTwice`. Winternitz: 0 `KeyReused`. XMSS: 0 `LeafUsed`, 1 `TreeExhausted`. The app's own check of a signature runs the verifier's code and reads its codes by scheme (`LeafUsed`, `TreeExhausted`, `NextKeyIsCurrent`).
- **Nonce accounts** stay: an `Advance` may list one after its vector, and that signer signs over `SHA256(nonce account's nonce ‖ vector's nonce)`. The app makes none. It reads such an `Advance` correctly (`read_advance` pairs each vector with its nonce account), and refuses to sign for a signer over one, since it does not read their nonces.
- **SBPF v3 programs, v1 transactions.** The programs read only the instructions sysvar, so any transaction format works where it fits. The app compiles every transaction it wraps as v1, which an ML-DSA-44 `Verify` needs.
- **Off-chain verification is the verifier's own code** (see [Patches on the fork](#patches-on-the-fork)).
- **An account trusts its verifier and whoever can upgrade it.** A verifier that accepts a bad signature gives its accounts away, and Vector cannot tell. The verifier is part of the address, so an account never changes verifier.

The expiry, the `vector:` prefix and the created slot came with Vector 2.0 (2026-11-14) and stay: an `Advance` fails with `Expired` past its `valid_until`, the Sign screen names that slot in its sentence, and `Close` refuses an account in the slot it was made in (`FreshVector`).

## Decisions

Taken on 2026-10-14 unless noted.

- **Target upstream's design**, in our fork, deployed by us: pull request 17 until 2026-11-14, Vector 2.0 (`master`) until 2026-12-11, upstream's `feat/adapter` branch since. Only `vector` is forked (D2); `deny.toml` allows that fork and no other git source.
- **D1: the maintainer deploys the programs** and holds their keys. Mainnet is in scope, later. Before it: a build anyone can repeat to the deployed bytes, an audit of the programs at the revision deployed, and upgrade authorities that are not one hot key.
- **Link `vector-core` and the verifier crates by git**, pinned by revision, behind one module boundary (below).
- **One wallet kind for both protocols**, `Programmatic { protocol, authority, fee_payer }`. One advance per transaction, any number of Vector signers in it, and one authorization protocol per transaction.
- **Vector is turned on by a run-time setting.** Every build holds every scheme; there are no cargo features for them. ML-DSA-44 is the post-quantum default on every build.
- **D3: `falcon-rust` may hold a key**, desktop and airgap only, labelled experimental. Its signatures are checked against the Falcon-512 verifier's own code (header rewritten `0x59`→`0x39`). It is unaudited, uses floating point, and makes no constant-time claim.
- **D4: names.** "Programmatic signer" stays the Ed25519 signer program. The new kind is "Vector wallet · Ed25519", "Vector wallet · ML-DSA-44" and so on, both under "Smart contract wallet".
- **D5: one Ed25519 key may back both a programmatic signer and a Vector wallet.** Both rows are shown.
- **D6: Winternitz is on, with a known risk** (on again 2026-10-25; turned off 2026-10-21; first offered 2026-10-14). A key signs once, and a transaction runs whole or not at all. When the `Passthrough` fails on chain (slippage, an account that moved), the `Verify` and `Advance` roll back with it, so the account still holds the key that already signed. Anything else it does needs a second signature from that key, which weakens it, so the app refuses: the account is stuck until a program lets the key be used up whether or not the action succeeds. The row says so. A key device that never reads the chain learns that a transaction landed from the account state (kind 7) the online device shows, then moves to its next key and shows the one after it (kind 4).
- **No backwards compatibility**: a stored format carries a version number and is refused whole when it is not the build's. The QR objects are at version 3 and refuse frames of an earlier one, so both devices of a pair need the same release. A vault that holds Vector wallets of an earlier program or of the removed schemes is not supported by this build: one with a secp256k1 or EIP-191 wallet does not unlock, since that scheme is no `SchemeId`, and one of an earlier program is listed at a new address and cannot sign. Remove them with an earlier version of Airlock first.
- **Moving to Vector 2.0 in place** (2026-11-14): the devnet program was upgraded at the same ID, and accounts made before it were left behind, since they were devnet only and held nothing of value. *Superseded on 2026-12-10*: the next build is a new deployment, not an upgrade.
- **A new program ID** (2026-12-10): the program was deployed again, as SBPF v3, at `5N1aR1s4…`. A record keeps the program it was made under, so a wallet made before stays at its old address and is refused when asked to sign; nothing converts it, and the same key added again is a new wallet at a new address. *Superseded on 2026-12-11*, a day later, by the adapter design.
- **Moving to the adapter design at new addresses** (2026-12-11): Vector and its verifiers are new programs, and `5N1aR1s4…` is abandoned. Wallets made under it, or under `74mXFW7B…` before it, do not move: they were devnet only, with nothing of value, the same call as for 2.0 and for the redeploy, and nothing in this build converts them. A wallet's record keeps the program it was made under, and one made under another program is refused when it would sign (`AdaptError::OtherProgram`).
- **D7: every authorization the app wraps expires** about an hour after it is made (`vector::AUTHORIZATION_SLOTS`, 9,000 slots), except when a Winternitz or XMSS account signs, which never expires (2026-11-14; unchanged on 2026-12-11). An hour carries it to a key on another device and back, and outlives a blockhash refresh, which its signature does not cover.
- **D8: a Vector wallet's address is its account's system PDA** (2026-11-17). The account belongs to the Vector program and holds data, so the System program will not take lamports from it: it could not pay rent, fund a `CreateAccount` or be the payer of a token account, and its SOL left only through a `Withdraw` the app rewrote transfers into. The system PDA is owned by the System program, so it does all of that unchanged, and every `Passthrough` the app builds signs as it (`PassthroughSigner::system`). Whether an instruction will take rent depends on chain state when it lands (an idempotent create, an `init_if_needed`), so it cannot be decided per transaction: the address the wallet hands out decides it. The account keeps the key and the nonce, and the `Advance` lists it. Neither address can pay the transaction fee, which needs a signature no PDA has. Wallets made before are at a new address; the decision on no backwards compatibility covers it. Kept on 2026-12-11: the `Verify`s, the `Advance`, nonces, leaf marks and rotations name the account (`WalletRecord::vector_account`), and screens show the wallet's address (`WalletRecord::address`).
- **Refuse unsignable Ed25519 keys** (2026-11-14; kept on 2026-12-11, though the program no longer refuses them): an Ed25519 key of small order or in a second encoding is refused when pasted, since its account could never sign, or anyone could.
- **No secp256k1 or EIP-191 Vector wallets** (2026-12-11). Their verifiers are not deployed, and the app no longer offers, signs for or reads those schemes, nor pastes an Ethereum `personal_sign` signature.

## Rules for the code

- **Nothing outside `wallet-core/src/wallets/vector` names `vector_core`, `vector_verifier` or a verifier crate** (`vector_ed25519`, `vector_falcon512`, `vector_mldsa44`, `vector_winternitz`, `vector_xmss`). Upstream's branch may still change before it merges; one module boundary keeps that cheap. `idl/builtin.rs` writes the verifier IDs out, and a test holds them equal to `SchemeId::verifier`.
- **Bytes and rules live in `wallet-core`.** UI code never hashes, derives an address, parses an account or decides whether something may be signed. A form previews a wallet's address by calling `vector::wallet_address`.
- **Anything that talks to a node is a function in `wallet-flows`** taking `&dyn SolanaRpc`, tested against the fake node.
- **Closed enums and exhaustive matches for protocols and schemes**, never `_ =>` arms on `WalletKind`, `RouteStep`, `AskedWallet`, `AdaptedStep` or `SchemeId`, so adding a variant lists every site. Nothing outside `wallets/vector` matches on `SchemeId` except the add form's picker and `summary`.
- **A scheme is persisted as its serde name or its verifier's address**, never as a number.
- **Never index the instructions for the `Advance`.** It follows the `Verify`s: take its position from `read_advance`.
- **Signing status types stay `Copy` and small.** Slots carry addresses; keys stay in records.
- **Secrets are `SecretBytes`** and never appear in `Debug`.

## Stateful keys (XMSS and Winternitz)

Both schemes sign through `hazmat`: `solana-winternitz`'s for Winternitz, `solana-xmss`'s for XMSS, each over the SHA-256 of `"vector:" ‖ message`. The chain sees what has landed; it does not see two signatures made off chain before either lands. Shared defences: desktop only (browser storage can be cleared or synced back), sign last, salt retry for the same message, no export of the secret, and a next public key held ahead of a rotating wrap.

- **The secret is a 32-byte seed**, expanded by a ChaCha20 stream into the hazmat key, so the key is rebuilt on unlock and the vault holds the seed and a counter rather than the full key. This construction is ours, not upstream's, and is pinned by a known-answer test: changing it changes every key. Signature salts come from the OS, never from the seed, with one exception: a wallet restored from its recovery phrase makes the salt of its rotation from the seed, the leaf and the message, so that restoring twice signs the same rotation once (also pinned by a known-answer test).
- **XMSS seeds come from a recovery phrase**, along Winterwallet's derivation path and through the key pair generation step of the [SLIP-0174 draft](https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md), so a lost device's keys can be made again and the account's current key found by scanning. See [signing.md](signing.md#recovery-phrases-xmss).
- **Ed25519, ML-DSA-44 and Falcon-512 keys come from a recovery phrase as well**, under the magic strings SLIP-0174 gives them, so the words bring the key back. Ed25519 and ML-DSA-44 follow the draft to the public key; Falcon-512's key generation is `falcon-rust`'s, not the draft's. See [signing.md](signing.md#recovery-phrases-ed25519-ml-dsa-44-falcon-512).
- **Reserve before signing.** What is about to be signed (an XMSS leaf with its message and salt, or the Winternitz message and salt) is written to `vector-leaves.json`, outside the vault, and synced before the signature is made: the file is replaced in one step, and the replacing itself is flushed, on Windows too. It keeps no older copy, since an older copy read in its place would lower a mark. One left by an earlier build is removed by the next save, and blocks signing if the file itself is gone. A save that fails means no signature. A `vector-leaves.json` that cannot be read is left as it is and blocks every hash-based signature until it reads again, rather than starting empty.
- **A retry does not spend a leaf.** The same message at the same leaf signs again with the same salt.
- **Sign last.** When several accounts sign one advance, a stateful one signs after every other signature is in and verified.
- **XMSS (256 leaves): the transaction names the leaf.** A `Verify` that keeps the key names it at the leaf after the one that signs, so the device that builds the transaction picks the leaf (`relay::xmss_keep`). It picks the lowest it knows of: the account's `next_leaf` on chain, raised to this device's own count when this device holds the key and the account still holds that key (`wallet_flows::adapt::raise_local_leaf_floors`, from `local_leaf_floor`, through `AdaptPlan::raise_leaf_floor_of_key`). The device that holds the key signs only with exactly the lowest leaf left by its own count, raised to the chain's floor when the chain gave it (`reserve_named_leaf`). A leaf below that may have signed already: it refuses with `LeafBelowFloor`, which names the leaf to build for, and nothing is signed or recorded. The online device then builds the same transaction for that leaf (Review and Sign, **Build for another XMSS leaf**; `wallet_flows::adapt::rebuild_for_leaf`, `relay::name_xmss_leaf`): it reads the accounts again, names the leaf in the account's `Verify` and the new message in every `Verify`, clears the signatures and moves to a fresh blockhash. It refuses a leaf the chain says is used (`LeafBelowChain`), one of the leaves kept for the rotation (`LeafKeptForRotation`), an account that moved to another key since (`KeyMoved`), and an account that does not keep its key in the transaction (`NoLeafNamed`). A leaf above it would pass leaves over on someone else's word: `FloorPastOwnCount`. A `Verify` that moves the account to another key names that key at leaf 0, and the device that holds the key picks the leaf it signs with, as before.
- **XMSS floors and limits.** A floor that only a context note gave is not taken when it is above this device's own count, so one lying note cannot spend the leaves below it: the device refuses, and scanning the account state takes that floor on purpose. When the mark is missing while the record says leaves were used, 16 leaves are skipped. Warn at 80% of leaves used; past 95%, only rotating transactions are built, and the device that holds the key signs nothing else (`MustRotate`): leaves 244 to 251 are kept for the rotation, as many as the nonces it may sign at. The last four, 252 to 255, are signed with only by a wallet restored from its recovery phrase, one for each attempt at its rotation, from the last one down ([signing.md](signing.md#recovery-phrases-xmss)). The verifier lets the last leaf sign only a move to another key. The device that holds the key signs a rotation by itself, at every nonce its own signatures may have left the account at, and installs the next key once a nonce shows the rotation landed (see [signing.md](signing.md#rotating-an-xmss-key)).
- **Winternitz (one leaf):** every `Verify` names the next key, and any message other than the recorded one is refused until the account has moved to its next key.
- **One nonce at a time.** A one-time key never signs over a nonce account, so it never has two nonces in flight.
- **An account closed and created again.** The app builds no `Close`, but anyone holding the key may close an account elsewhere, and anyone may then create it again for its first key. The device's records make that a stuck account, never a reused key or leaf: `vector-leaves.json` never deletes what a key signed; past the first key, the account holds a key the device no longer signs as (`NotCurrentKey`); on the first key, Winternitz refuses any message but the one it recorded, and XMSS signs only with the leaf its own count leaves, whatever the chain's leaf 0 says.
- **What cannot be defended:** a restored copy of the whole data directory, or a cloned virtual machine, signing again before the first signature lands. The row says a stateful key must live on one device and never be restored from a backup.

## Risks

- **Upstream keeps changing.** The design we deploy is on upstream's `feat/adapter` branch, not yet in a release. The fork pins what we deployed, so nothing breaks on its own. A later upstream change to the layout or the message means a new deployment and new addresses.
- **Unaudited programs that we operate.** Whoever holds the upgrade authority of Vector can replace the code behind every wallet. Whoever holds a verifier's can make it accept any signature, and so take every account of that scheme: an account trusts its verifier and cannot leave it. One key, `HfS8…`, holds all six today. The setting stays off by default, and the record pins the program ID.
- **A Winternitz or XMSS authorization never expires.** It stays valid until the nonce moves, so a relay can hold it back; one of any other scheme lapses at its `valid_until` (D7). The Ed25519 programmatic signer's authorizations have no expiry either.
- **A co-signer's nonce moving voids everyone's signature.** The message takes in every signer's nonce. With a one-time key among the signers, a nonce of another account that moves after that key signed spends its key or leaf on a transaction that can no longer land. Stateful keys sign last for that reason.
- **The builder picks an XMSS leaf.** A wrong pick (a node behind, or a note that lies) costs a round trip, not a leaf: the key device refuses any leaf but its own floor and names it, and the online device builds for it with **Build for another XMSS leaf**.
- **A message that is wrong by one flag fails only on chain.** That is why demotion cases are refused instead of modelled, and why the flow tests in LiteSVM are the proof.
- **Transaction size with ML-DSA.** One `Verify` is 2,421 bytes of data in a 4,096-byte transaction. Two ML-DSA signers do not fit in one transaction, and a Squads proposal behind one often will not. Measured on LiteSVM on 2026-12-11, against the deployed binaries, with the budget the app asks for (`SchemeId::advance_cu`). The payments were a `Withdraw` from the account: the flow tests have since paid with a System transfer out of the system PDA, so a figure there may differ slightly from these, which were not measured again. The budgets are the app's:

  | Transaction | Compute units | Bytes | Budget |
  | --- | --- | --- | --- |
  | `Verify`, `Advance` and `Withdraw`, Ed25519 | 6,854 | 449 | 16,400 |
  | The same, Falcon-512 | 176,215 | 1,051 | 216,000 |
  | The same, ML-DSA-44 | 262,204 | 2,805 | 314,400 |
  | The same, Winternitz | 38,263 | 1,275 | 46,500 |
  | The same, XMSS | 39,846 | 1,467 | 45,600 |
  | Ed25519, XMSS and Falcon-512 in one `Advance` | 221,247 | 2,375 | |
  | XMSS rotation | 37,799 | 1,410 | |
  | `Initialize`, ML-DSA-44 | about 1,121,700 | 1,781 | 1,400,000 |
  | `Initialize`, any other scheme | under 13,000 | | |

- **The Squads clear signing program knows one Vector program.** Its `verifyProposalCpi` takes a `Passthrough` of this Vector program alone as the driver of a Vector member's check (the devnet upgrade of 2026-12-11, slot 531951820), and refuses any other (6050, `UnsupportedSignerDriver`). Vector at new addresses needs that program upgraded too, or a check with a Vector member stops landing; the flow tests of a Vector member in `squads_checks.rs` fail until it is.
- **ML-DSA-44 accounts are large.** 20,656 bytes of rent, and 20,544 bytes' more for the scratch account during the transaction that creates it, which the create form shows.
- **SOL sent to a Vector account itself is not the wallet's.** The wallet's address is the account's system PDA (since 2026-11-17). Anything sent to the account's own address, by someone who derives it, is moved out only by a `Withdraw` inside a `Passthrough` that signs as the account, which the app does not build.
- **One level less of CPI depth** for what runs inside a `Passthrough`.

## Origins and credits

Most of what Airlock does with Vector accounts is built on Blueshift's work ([blueshift-gg](https://github.com/blueshift-gg)):

- **The Vector program and its verifier programs** ([blueshift-gg/vector](https://github.com/blueshift-gg/vector), the `feat/adapter` design), which we fork and deploy, and its client crate `vector-core` and verifier crates. Its README's guidance on rotation (generate and persist a fresh signer, retain and rebroadcast a signed authorization, never sign twice with one leaf) is what the rotation flow follows.
- **`solana-winternitz`**, `solana-xmss`, `solana-ml-dsa`, `solana-falcon512` and `solana-shake`, which sign and verify the hash-based and post-quantum keys, and [`brine-ed25519`](https://github.com/zfedoran/brine-ed25519), which the Ed25519 verifier verifies with.
- **Winterwallet** ([blueshift-gg/winterwallet](https://github.com/blueshift-gg/winterwallet/tree/672fc6789b1532ee680f24842d235e0be8737b61), at `672fc67`), whose design the recovery phrase follows: a BIP-39 phrase, a master node of `HMAC-SHA512(magic, seed)`, hardened-only SLIP-0010 style children along `wallet' / parent' / child'`, and recovery by deriving keys until one matches the key on chain. Its pattern of persisting the next signing position before anything is sent is the one `vector-leaves.json` follows. Our derivation reproduces its published test vector step for step; only the magic string and what a node becomes differ (see [signing.md](signing.md#recovery-phrases-xmss)).
- **SLIP-0174** ([draft](https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md), at `fcdc257`, by Jochen Hoenicke, Pavol Rusnak and Thomas M. DuBuisson), which extends SLIP-0010 to ML-DSA, SLH-DSA and Falcon. A recovery phrase's tree is the one it specifies for those schemes, and the seed of a key is made from its node as the draft's key pair generation step says. Our code reproduces its ML-DSA-44 test vectors. The draft has no XMSS, so its magic string is ours, and the path is ours except for Ed25519, which is at Solana's `m/44'/501'/0'/0'`. Ed25519 and ML-DSA-44 keys use the draft's magic strings and match its vectors to the public key.

## Rebase

When upstream's branch moves:

1. Fast-forward the fork's `master` to upstream's, branch from upstream's branch, and cherry-pick the three patches (`82d22d8`, `b7cf009`, `c196ab8`). The program ID patch changes the pinned PDAs, bumps and messages in the Rust and TS tests: update them to what the failing tests print, and run `cargo test -p vector-tests -- --ignored regenerate_vectors` for `fixtures/vectors.json`. Regenerate the IDLs if an instruction, account or error changed.
2. Build each program with `cargo build-sbf --manifest-path programs/<name>/Cargo.toml` (SBPF v3, `cargo-build-sbf` 4.4 or later): `vector`, `ed25519`, `falcon512`, `mldsa44`, `winternitz` and `xmss`. Run `cargo test --workspace` in the fork.
3. Upgrade each of the six devnet programs with the upgrade authority (`solana program deploy --program-id <ID> target/deploy/<name>.so`), check each dump against the build, and write each IDL with `program-metadata write idl <ID> idl/<file>.json`.
4. Copy the six `idl/` files to `crates/wallet-core/idls/` (`vector_<verifier>.json` becomes `vector-<verifier>.json`). Update the SHA-256 of each binary in `scripts/fetch-programs.mjs`, the six entries in `resources/program-builds.toml`, and the six on-chain IDL SHA-256s in `wallet-core/src/idl/builtin.rs`. Run `node scripts/third-party-notices.mjs` if the set of IDL files changed.
5. Bump the `rev` of `vector-core`, `vector-verifier` and the five verifier crates in `crates/wallet-core/Cargo.toml`, and refresh `Cargo.lock`.
6. Re-run `cargo test -p flow-tests` (after `node scripts/fetch-programs.mjs`) and the Vector unit tests in `wallet-core`.
7. If the account layout or the message changed, accounts made before the upgrade are unreadable or unsignable; decide whether that is acceptable before upgrading in place, or deploy at new addresses as on 2026-12-11. New addresses also need the Squads clear signing program upgraded to name the new Vector program (see Risks).

Do not point `vector-core` at crates.io: that name is an unrelated crate.
