# Plan: accounts made from one recovery phrase

Status: **built** (2026-12-12), M1 to M3; M4 is [later](#later-choosing-by-account). F1, F2, P1, V1 and T0 are on `main` (#311, #312, #310, #313, #309). The rest is one stack of pull requests, each based on the one before it: C1 #315 (on `main`), C3 #314, V2 #316, X1 #317, C2 #318, U0 #319, U1 #320, U2 #321, U3 #322, U4 #323, X2 #324, then Z, which brought this file up to date and ran [the full pass](#what-the-full-pass-found), then U5 #327 (an account is one card) and K1 ([Keys of their own](#keys-of-their-own)). D1 to D15 were decided on 2026-12-12, D16 to D30 on 2026-12-13, D31 to D35 on 2026-12-14 ([Decisions](#decisions)). Where what was built differs from what was planned, an **As built** note says so in place. What the code does now is in [signing.md](signing.md#accounts), [vector-fork.md](vector-fork.md#decisions) and [architecture.md](architecture.md#accounts).

Today every wallet made from a recovery phrase keeps its own copy of the words. One phrase imported with five accounts is stored five times, a Vector wallet of each scheme needs the words typed again, and nothing in the vault says that two wallets share a phrase. This plan stores a phrase once, as an **account**, and lets every kind of wallet be made from it without typing it again.

Background: [signing.md](signing.md#recovery-phrases-xmss) for how keys are made from a phrase today, [vector-fork.md](vector-fork.md) for Vector's rules, [architecture.md](architecture.md) for where code goes.

## Words

| Word | Meaning | In code |
| --- | --- | --- |
| Account | One recovery phrase with its passphrase, kept once in the vault | `SeedRecord`, `SeedId` (the code says *seed*, since *account* already means an on-chain account) |
| Sub-account | A number `n` from 1 up under an account, with at most one key per scheme. Number 0 is the account itself, not a sub-account | `SubAccount`, `sub: u32` (0 for the account's own keys) |
| Key | A number's public key of one scheme: Ed25519 from the start, ML-DSA-44, Falcon-512, XMSS and (since 2026-12-14) MAYO-2 each once it is added (D16). A key is no wallet. A key that is not Ed25519 is shown as the SHA-256 of its public key (D19) | `SubAccount.ed25519`, `SubAccount.keys` |
| Kind | A wallet an account or a sub-account can have: its Ed25519 key's own wallet (chip "Ed25519", D20), that key's programmatic signer, or the Vector wallet of one of its keys | `SeedKind` |
| Standalone wallet | A wallet with no account, as all are today | a record with `source: None` |
| Default wallet | The kind that acts, and whose address is given, when an account or a sub-account is chosen. Always the default of its key (D27) | `SubAccount.default` |
| Key's default | Of a key's wallets, the one that stands for the key and heads its row: the one chosen, else the key's own wallet, else its first (D27) | `SubAccount.key_defaults` |

## What this adds

- An account is added once: new words shown once, or words and a passphrase typed in. After that, any kind at any sub-account is one click, with nothing typed.
- The Wallets screen lists an account's wallets together, by sub-account, and shows for each kind whether it exists on chain and what it holds.
- Wallets that share a phrase today are grouped into accounts the first time the new build opens the vault.
- A Vector wallet can be closed for its rent, after its funds are moved out.
- A key device exports a sub-account's public keys in one object, and the online device shows the same grouping.
- Everything that exists today still works with no account: a private key, a seed phrase kept in its own record, a Vector key made at random.

Left out, and why:

| Left out | Why |
| --- | --- |
| Showing a stored phrase again | No screen does today, and with D2 the words are not kept |
| Hardware wallets and the Seed Vault as accounts | The same shape (a device and a path, Ed25519 only), but they need no secret store. `SeedSource` leaves room. Later |
| Winternitz in an account | It has no phrase derivation. It stays standalone |
| Closing a programmatic signer's nonce account | 72 bytes of rent. The IDL has `closeNonce`, the app has no builder. Later |
| Token balances of kinds not added yet | Status reads SOL and existence only. A kind that is added gets the full balances every wallet has |

**As built:** Winternitz is gone from Airlock since 2026-12-14 ([D6](vector-fork.md#decisions)): it has no wallets, standalone or in an account. What this plan says of it is the plan as it was.

## How the keys are hashed

```text
words + passphrase
  └─ PBKDF2-HMAC-SHA512, 2048 rounds, salt "mnemonic" + passphrase      (BIP-39)
       └─ seed, 64 bytes  ◄── what an account keeps (D2)
            ├─ HMAC-SHA512("ed25519 seed", seed)     ─ m/44'/501'/n'/0'  → Ed25519 key of sub-account n
            ├─ HMAC-SHA512("ML-DSA-44 seed", seed)   ─ m/n'/0'/0'        → SLIP-0174 key seed → ML-DSA-44
            ├─ HMAC-SHA512("Falcon-512 seed", seed)  ─ m/n'/0'/0'        → SLIP-0174 key seed → Falcon-512
            ├─ HMAC-SHA512("Vector XMSS seed", seed) ─ m/n'/0'/k'        → SLIP-0174 key seed → XMSS key k
            └─ HMAC-SHA512("MAYO-2 seed", seed)      ─ m/n'/0'/0'        → the same step, 24 bytes → MAYO-2 (Airlock's own, 2026-12-14)
```

The 64-byte seed is the one value every scheme starts from, so it is the intermediate hash an account can keep in place of the words and the passphrase. It is as good as the words for every key above, so it is no weaker a secret to steal. What keeping it buys: the words and the passphrase are not at rest, and a stolen vault gives nothing about the same words under another passphrase. What it costs: the words cannot be shown again, and a backup is checked only by typing it in and comparing the account's mark.

A stricter form keeps one node per tree (the Ed25519 node at `m/44'/501'` and the three post-quantum masters) and not the seed. A stolen vault then gives no key of another chain made from the same words. It costs typing the words again for every scheme added later. The seed can be narrowed to those nodes at any time without the words, so it is left for later ([Open](#open)).

## Where things stood

Before this work, on 2026-12-12:


- **Derivation exists.** `wallet_core::vector::phrase_key` makes Ed25519, ML-DSA-44, Falcon-512 and XMSS keys from a phrase, with `WALLET = 0` and no passphrase. `keys::derive` makes Ed25519 keys at any path with a passphrase. #295, which added the first three schemes, is not released.
- **Each record holds its own words.** `WalletKind::Seed { mnemonic, passphrase, path }` once per derived account (`NewSigner::from_seed_accounts`), `KeyPhrase { words, index, restored }` in a Vector record. `signer()` runs PBKDF2 each time it builds a seed wallet's key.
- **The vault has no migrations.** `wallet_vault::Document` has a `FORMAT` number and `open()` refuses any other (`OtherFormat`). `VaultData` is at 3 and does not deny unknown fields. `crates/app-core/tests/integration/old_files.rs` asserts the format 3 fixture is byte-identical after an unlock.
- **`wallets.json`** is `VaultData::without_secrets()`, read while locked. Its change check compares `wallets` and `selected` only.
- **Leaf marks already outlive a wallet.** `vector-leaves.json` is keyed by account and key, not wallet, so removing a wallet and adding it again on the same device keeps its floors. The re-added wallet comes in `restored` and signs only a rotation. (As built since 2026-12-14, a wallet of words made here whose marks cover what the chain shows comes in fresh: see below.)
- **Close exists in the client crate, and nothing uses it.** `vector::instructions::close` is called by one flow test. It runs only in a `Passthrough` that signs as the account itself (flag 0); the app's wrap always signs as the system PDA (flag 1). A closed account strands what its system PDA holds until the account is created again.
- **Moving everything out exists.** Migrate wallet (`wallet_flows::migrate`) sweeps tokens, stake, nonces and SOL from any wallet with an address. It has no flow test with a Vector source.
- **Key sharing is per key.** `QrObject::WalletKeys` (kind 5) carries a role, a label and a key each. A 2.4 KB sub-account fits in the 32 KiB limit; nothing carries a grouping.
- **Vector and programmatic signers are devnet only.** On mainnet an account is its Ed25519 keys.

## Design

### An account is a seed and back-references

```rust
// ids.rs
pub struct SeedId(pub [u8; 16]);                    // as WalletId

// wallets/seeds.rs: unit `seeds`, in the layer of `record`
pub struct SeedRecord {
    pub id: SeedId,
    pub label: String,
    pub mark: SeedMark,                // [u8; 16], hex. Public: names the account, finds a phrase typed again
    pub secret: Option<SecretBytes>,   // the 64-byte BIP-39 seed. None: the seed is on another device
    pub made_here: bool,               // the words were made on this device, not typed in
    pub subs: Vec<SubAccount>,         // index 0 is the account itself, and is always there
}
pub struct SubAccount {
    pub index: u32,
    pub label: Option<String>,
    pub ed25519: Pubkey,
    pub keys: Vec<SchemeKey>,          // { scheme, key: PublicBytes }: the post-quantum keys added here (D16). Was `vector_keys`
    pub opened: Vec<SeedKind>,         // kinds ever added here on this device. Never shrinks
    pub closed: Vec<SeedKind>,         // kinds closed on chain from this device
    pub default: Option<SeedKind>,     // the default wallet. None, or a kind not added: its Ed25519 key's default (D27)
    pub key_defaults: Vec<SeedKind>,   // per key, the wallet chosen to stand for it (D27)
}
pub enum SeedKind { Key, Signer, Vector { scheme: SchemeId } }
pub struct SeedSource { pub seed: SeedId, pub sub: u32, pub path: Option<String> }

// record.rs
pub struct WalletRecord { /* id, label, tags, kind */ pub source: Option<SeedSource> }
// vault.rs
pub struct VaultData { /* wallets, selected */ pub seeds: Vec<SeedRecord> }
```

**A wallet record keeps its own key, as now** (D7). A wallet made from an account is an ordinary record with the key it signs with, plus `source`. So nothing on the signing path changes: `signer()`, `VectorSigner::from_record`, routing, adapt and review never look at `seeds`. The seed is read only to add a kind, to move an XMSS wallet to its next key, and to make public keys for status.

| Kind | Key | The record |
| --- | --- | --- |
| Key | Ed25519 at `m/44'/501'/n'/0'` | `Keypair { secret_seed, pubkey }` |
| Signer | The Key's, as authority | `programmatic(label, authority, Some(key wallet))`. Adds the Key first when it is not there |
| Vector · Ed25519 | The Key's | `vector(.., Authority::Wallet { key wallet })`. Adds the Key first |
| Vector · ML-DSA-44, Falcon-512, MAYO-2 | `tree_key(seed, scheme, n, 0)` | `vector(.., Authority::Held { secret, next_leaf: 0 })`, `phrase: None` |
| Vector · XMSS | `tree_key(seed, Xmss, n, k)` | `Held`, and `phrase: Some(KeyPhrase { words: empty, index: k, restored })` |

Which kind a record is follows from its `WalletKind` (`WalletRecord::seed_kind`). That is the tag: no free-text tag is used, and `tags` stays the user's.

A standalone wallet is a record with `source: None`. `WalletKind::Seed` and a `KeyPhrase` with words stay valid shapes for it.

With `secret: None` an account is a grouping only. Its wallets are what "From another device" makes today (an offline wallet, a Vector wallet or signer with its key elsewhere), each with a `source`.

**As built:** such an account may have no number 0, when only a sub-account's keys were sent to this device. A wallet at a path of its own (`SeedSource.path`, from the upgrade) is of its account and number but none of its kinds: `seed_kind()` is `None` for it, and the Key of a number is always the key at `m/44'/501'/n'/0'`, which can be added beside it. A wallet at a path outside the presets is of its account and of no number (D23): its `source` has `sub: 0` and its path, and `SeedSource::number()` is `None` for it, which every reader of a wallet's number goes through. It is listed on an "Other paths" card inside its account's, after the sub-accounts.

### The hierarchy

The Wallets screen is one list. Each entry is something the user can act as, with a chip that says what holds it. Two rules place everything:

- **Multisigs stand beside accounts**, in the same list, not in a group below them.
- **A wallet one key controls is listed under that key.**

```text
Treasury                                   an account: one phrase, and its keys at number 0
  ┌ EPS · Ed25519  9fQa…  default          the Ed25519 key's row (D27), headed by its default: here its EPS (D32)
  │ Ed25519        7xKp…                   the key's own wallet, inside the row (D20, D28)
  └ Vector · Ed25519  2bRt…                its Vector · Ed25519 wallet, inside the row
  ┌ Vector · Falcon-512  3mNz…             a post-quantum key's row, headed by its Vector wallet
  └ Falcon-512     SHA-256 b09a…c41e       the key itself, inside (D16, D19)
  ┌ ML-DSA-44      SHA-256 50e6…197b       a key with no wallet: its hash heads the row
  +                                        not added: the XMSS key
  Payroll                                  a sub-account, by its name (D31): the keys at number 1
    ┌ Ed25519      4hTe…  default
Ops multisig        multisig · 2 of 3      acts as Treasury
Ledger              hardware               a standalone key
  Signer              5cWd…                a PDA of that key
Hot key             key
```

- **Number 0 is the account.** Its kinds sit right under the account's row. Sub-accounts are numbers 1 and up, each nested once more. An account with no sub-account is two levels: itself and its wallets. In the records number 0 is `subs[0]` and `sub: 0`, and nothing treats it differently but the screens and the words.
- **The chip says what holds the entry**, not how its address is derived: `seed`, `multisig`, `key`, `offline`, `hardware`, `vector` (a Vector wallet whose key is in its own record or elsewhere). `pda` would not tell entries apart, since a Vector wallet inside a seed account is a PDA too. As built there is a `signer` chip as well, for a programmatic signer that is an entry of its own, and the filter narrows by the entry's chip, so a signer or Vector wallet listed under its key shows with that key.
- **A PDA wallet one key controls is that key's.** A programmatic signer and a Vector wallet sit under the account or sub-account whose key they come from. They are kinds, not entries. **As built (D27):** a number's card has one row per key, and a key's wallets are inside its row: the header shows the key's default, the others are lines under it.
- **A multisig is an entry**, since several keys control it and no phrase makes it. Its row names the entry that acts as its member.
- **Entries are in the order they were added**, of whatever sort. The class groups (Hot, Offline, Hardware, Smart contract) go.
- A sub-account is a sibling of the account, made from the same phrase. The account does not control it. The nesting says "same phrase".

### The default wallet

An account at number 0, and each sub-account, is one identity with several addresses. Its **default wallet** is the kind that acts when it is chosen and the address given when one is asked for. It is the Key until another is chosen (`SubAccount.default`). Choosing an account chooses its number 0.

This is `default_path` made general. Today an offline or hardware key can hand over to its programmatic signer when chosen, and `roster::acting_wallet` resolves it. The same function resolves an account and a sub-account.

**As built:** `roster::acting_wallet` was not changed. C1 keeps the default (`set_default`, `default_wallet`, `default_label`) and U1 shows and changes it, but choosing a wallet still acts as that wallet. Resolving an account or a sub-account to its default wallet belongs to M4, where something first chooses by account.

The default is for acting and receiving. A choice with a condition filters within the identity: a fee payer picker offers its Key, which is the only kind that pays.

F2 keeps the field, C1 sets it, U1 shows the default and changes it from a row's menu. **As built (D27):** the default is always its key's default, which a wallet's menu changes; the account's and the sub-account's **Make default** chooses which key's row gives it. The rule is `seed_rows` in `wallet-core`. What chooses by account (the switcher, pickers, sites) is [M4](#later-choosing-by-account).

### Rules

- **One seed per account.** Words and passphrase make one seed, and every scheme is made from it. The passphrase now applies to the post-quantum trees too; a Vector wallet made from a phrase before this is an account with an empty passphrase.
- **The same phrase twice is one account.** Adding words whose mark is already in the vault opens that account. It does not make a second.
- **Removing a wallet leaves its account.** Removing an account asks about its wallets: remove them too, or keep them as standalone wallets (their records hold their keys). An account with an XMSS wallet is not removed while that wallet stays, since its next keys come from the seed.
- **XMSS comes in fresh once, then the chain and the person decide.** An XMSS kind is added un-restored with no question only when the account was made here (`made_here`) and `opened` does not list it at that sub-account. **As built** (2026-12-14): wherever there is a node the chain is read first, and a key it shows in use (a later key, a used leaf this device's marks do not cover, a move), or an account there that this device's history did not set up, comes in `restored` with no question, even on the device that made the words. Then words made here come in fresh the first time, and when added again with marks that cover the chain. Otherwise the person is asked whether any other device or copy holds the wallet now or ever signed with it, the answer being `KeyPhrase.restored`; "No, only this device" binds this device to be the only one that signs, is not offered online when the chain could not be read, and is checked against the chain read again as it is given. See [signing.md](signing.md#accounts). Leaf marks are untouched.
- **A closed stateful kind is not offered again** at that sub-account. Use the next sub-account. A sub-account that notes a closed kind is not removed (D25).
- **A sub-account is removed only when empty** (D25), and the next one added is the lowest number free (D24).
- **Nothing derives on a publish.** Making a Falcon or XMSS key, or an ML-DSA-44 address, takes a moment. Public keys are made once, when the person adds the key (D16), and kept in `SubAccount`; addresses are computed once per session in the UI. `wallets_view_from` derives nothing.
- **Only the app's own close is wrapped as the account.** A site's request that names a Vector account itself as a signer stays refused.

### The vault's format

The shape of format 4 is format 3 with fields that default, so one shape reads both. `wallet_vault::Document` gains:

```rust
const READS: u32 = Self::FORMAT;          // the oldest format this shape still reads
fn upgrade(&mut self, _from: u32) {}      // typed, called by open() when READS <= found < FORMAT
```

`open()` answers whether it upgraded, and `finish_unlock` saves when it did, as it does for a vault recovered from its backup. Both unlock paths (`open`, `open_with_key`) go through it. An earlier build refuses a format 4 vault with the error it already has.

`VaultData::upgrade(3)` groups what is there (D6):

1. Every `WalletKind::Seed` record's words and passphrase make a seed; records with the same mark share one `SeedRecord`, labelled "Recovery phrase 1", "2" and so on, `made_here: false`.
2. For each record, the key at its path is made from the seed. **Only when its address is the record's** does the record become `Keypair` with a `source` (`sub` from the path, `path` kept when it is not `m/44'/501'/n'/0'`). Otherwise the record is left as it is.
3. A Vector record with a `KeyPhrase`: the seed of its words with no passphrase, checked by `tree_key(seed, scheme, 0, 0)` against the record's `key`. Then `source` is set, the words are emptied (XMSS) or `phrase` dropped (the others).
4. Wallet ids do not change, so fee payers, members, authorities, the selection and the address book hold.

**As built:**

- Step 2 takes in a path that `sub_account_of` reads, the three presets `m/44'/501'`, `m/44'/501'/n'` and `m/44'/501'/n'/0'`. Only the last makes the record its number's Key, and the first record at a Key wins. A record at either of the other two keeps its `path`, and is of its number but none of its kinds. A record at a path outside the presets whose key its words give at that path is taken in too, with its `path`, of its account and of no number (D23), and keeps no words. Only a record whose key its words do not give back is left standalone, with its words.
- Step 3 checks a Vector record at the key number it is at (`phrase.index`), with `tree_key(seed, scheme, 0, index)` against the key it holds, and also checks the key the account was created with at 0. Ed25519 is taken only at 0. Winternitz is never taken in.
- A step after them takes in a programmatic signer or a Vector · Ed25519 wallet whose authority is a wallet that became a Key, at the address the account gives that kind there.

It runs once, on format 3 only. A standalone seed wallet added afterwards stays standalone, with one exception (D23): Add wallet, with the words kept with each wallet, keeps a wallet at a preset standalone with its words, as before, and makes a wallet at a path outside the presets a wallet of the phrase's account, found by its mark or made, with number 0 open, and no words (`VaultData::add_phrase_wallets`). A vault upgraded by a build of this stack from before D23 keeps such a wallet standalone, with its words: format 4 is not released, so nothing takes it in on load.

### Status

`seeds::candidates(sub, program)` lists, per kind, the wallet address and for Vector the account address. `wallet_flows::seeds::read_status(rpc, &candidates)` reads them all in one request, each Vector account's first `HEAD_LEN` bytes only (`get_account_heads`), and answers per kind: absent, holds SOL, or a Vector account with its state: complete, part way through its own creation with the transactions still to come (`VectorState::PartWay`), or one nothing can be initialized over, such as an account being moved by `Migrate`. The UI calls it per sub-account through `use_network()`, so the offline build shows kinds with no status. Vector kinds are listed only while `vector_offered()` and for `scheme_offered` schemes.

### Closing a Vector wallet

Two transactions, in order:

1. **Move everything out**: Migrate wallet, with this wallet as the source.
2. **Close**: `Verify`, `Advance`, and a `Passthrough` signing as the account (flag 0) around `Close(vector, receiver)`. `wallet_flows::vector::close` builds it only when the chain says the wallet's address holds no SOL, no token account and no stake, and the account was not created in this slot.

Once the account is gone the dialog offers to remove the wallet, and a wallet of an account records the kind in `closed`. This reverses "The app builds no `Close`" in vector-fork.md, which the docs package records as a decision.

**As built:** `close(rpc, route, &CloseKeys, receiver)` also takes what the device knows of the wallet that the chain does not say (`CloseKeys`: the key the account was made with, its next key, and this device's XMSS floor), so the `Verify` names the right next key and leaf, and it refuses an account not created with that key. A System nonce account the address is the authority of blocks a close too; nonce accounts a node will not list do not. The receiver may be neither the account nor the wallet's address. The compute limit is `CLOSE_CU` (5,000) plus the signature's and the `Passthrough`'s; a whole close measured on LiteSVM used, of its limit, Ed25519 6,971 of 26,400, Winternitz 38,380 of 56,500, XMSS 39,966 of 55,600, Falcon-512 176,359 of 226,000 and ML-DSA-44 262,732 of 324,400. Only a stateful kind (XMSS) in `closed` is refused again at that number; a stateless one can be added again. A close is known to be this device's from History (`closed_from_here`), and the record is marked then.

### Sharing an account's keys

`QrObject` kind 8, `SeedKeys { label, mark: [u8; 16], sub: u32, keys: Vec<WalletKey> }`, with its JSON form. No `VERSION` bump, as for the roles #260 added: an earlier build refuses the unknown kind. The receiving device finds or makes the account by its mark with `secret: None`, and adds the keys as it does today, each with a `source`.

**As built:** on a device that holds the account's seed, a key that arrives is made from the seed (`open_kind`) in place of an offline wallet, so it signs there; an XMSS wallet made so comes in restored, with no chain read and no question: the device that sent it has the key. A wallet already at a key's address is taken into the account. The sub-account's own label is not carried.

**As built, K1:** a key with no wallet travels too, as `KeyRole::Key { verifier }` (wincode tag 4, JSON role `"key"`), in kind 8 only: kind 5 refuses it. `exportable_sub` adds one for each added key that no Vector entry already carries, and one for the Ed25519 key when no other entry names it. It arrives as an added key at its number. An earlier build refuses a kind 8 that carries one; an export with no such entry reads as before.

### Keys of their own

Added on 2026-12-13 (D16 to D22), on what the person asked: "Creating the pqc keys should be independent of vector. When creating those we should prompt the user about creating the respective vector. Why? Because the chain itself will end up supporting some of these schemes directly. We should also display these complex addresses as a 32 byte hash. Additionally, the key chip should be the scheme."

- **A key is an entry of its number, not a wallet.** `SubAccount.keys` lists the post-quantum keys added (`key`, `keep_key`, `drop_key`; it reads the earlier `vectorKeys`, so the format stays 4). `VaultData::add_key(seed, sub, scheme)` makes one from the seed and makes nothing on chain; `remove_key` drops it while no Vector wallet here is of it (`KeyInUse`). Ed25519 is neither added nor removed (`KeyAlwaysThere`). `open_sub` makes no post-quantum key. A key is not a `WalletRecord`, so it is in no picker, has no balance, sends nothing and is never a default.
- **A Vector wallet is of a key.** `open_kind` with a Vector kind adds its key first when it is not there, so the forms and the + need nothing more. The wallet keeps its own copy (D7).
- **Shown by its hash.** `SchemeId::key_hash` is the SHA-256 of the public key; `show_key` gives it as 64 hex digits for every scheme but Ed25519, whose key is its address. Where it is shown it is called "SHA-256 of its public key", never an address.
- **On Wallets** a number lists its Ed25519 key's wallet with the wallets of that key a step under it, then each added post-quantum key in `SEED_SCHEMES` order, as a row with its scheme chip, its hash and a copy button, its menu (Copy public key, Remove key) and **Add Vector wallet**, with its Vector wallet a step under it; then wallets at a path of their own and those the number controls. The + lists the keys not added first, then the wallets not added whose key is here. Adding a key asks, in a dialog, whether to add its Vector wallet too, with what the chain has at its address. **As built (D27):** the wallets of a key are inside its row, not a step under it, and once a post-quantum key's Vector wallet is here that wallet heads the row and the key's hash is a line inside it.
- **A vault written before K1 with Vector on** has every post-quantum key of each opened number, since `open_sub` made them all: they show as added keys.

## Work packages

Each is one pull request by one agent in its own worktree, branched from `main`. "Owns" lists the files it may change; anything else is read-only for it. Milestones: **M1** ends the retyping, **M2** adds status and sub-accounts, **M3** adds close and sharing.

| | Package | Needs | Milestone |
| --- | --- | --- | --- |
| F1 | Key tree | – | M1 |
| F2 | Records and the vault hook | – | M1 |
| P1 | QR kind 8 | – | M3 |
| V1 | Wrap a close | – | M3 |
| T0 | Screenshots of Wallets | – | M1 |
| C1 | Account operations | F1, F2 | M1 |
| C2 | Upgrade from format 3 | F1, F2 | M1 |
| C3 | Status | F1, F2 | M2 |
| V2 | Close flow | V1 | M3 |
| U0 | Core and session | C1 | M1 |
| X1 | Share an account's keys | C1, P1 | M3 |
| U1 | Wallets screen | U0, C3, T0 | M1, M2 |
| U2 | Add wallet | U0, T0 | M1 |
| U3 | Close dialog | V2, U0 | M3 |
| X2 | Share dialogs | X1, U0 | M3 |
| U4 | Standalone wallets under their key | U1 | M2 |
| R1–R4 | Choosing by account | U1 | M4, [later](#later-choosing-by-account) |
| Z | Docs and a full pass | all | – |

### F1. Key tree (`wallet-core`, no data types)

- **Owns:** `keys/derive.rs`, `keys/mod.rs`, `wallets/vector/phrase.rs`, `phrase_tests.rs`, `wallets/vector/mod.rs` and `lib.rs` re-exports.
- **Contract:**
  ```rust
  pub struct Bip39Seed(/* Zeroizing<[u8; 64]>, no Debug of its bytes */);
  impl Bip39Seed {
      pub fn from_phrase(phrase: &str, passphrase: &str) -> Result<Self, DeriveError>;
      pub fn from_bytes(bytes: &[u8]) -> Result<Self, DeriveError>;
      pub fn as_bytes(&self) -> &[u8; 64];
      pub fn mark(&self) -> [u8; 16];            // HMAC-SHA512("Airlock seed mark", seed), first 16 bytes
      pub fn ed25519_at(&self, path: &str) -> Result<([u8; 32], Pubkey), DeriveError>;
  }
  pub fn sub_account_path(sub: u32) -> String;          // m/44'/501'/{sub}'/0'
  pub fn sub_account_of(path: &str) -> Option<u32>;     // for the three path presets
  pub fn tree_key(seed: &Bip39Seed, scheme: SchemeId, sub: u32, index: u32)
      -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), VectorError>;
  pub fn find_tree_key(seed: &Bip39Seed, scheme: SchemeId, sub: u32, key: &[u8], upto: u32)
      -> Result<u32, VectorError>;
  ```
  `sub` is `wallet'` for the post-quantum trees and the account of `m/44'/501'/sub'/0'` for Ed25519. `phrase_key`, `find_phrase_key`, `derive_batch` and `keypair_at` become callers of these and answer what they did.
- **Tests:** every vector in `phrase_tests.rs` passes untouched. New known answers for sub-account 1 of each scheme, a passphrase changing every key, `ed25519_at` equal to `keypair_at`, the mark of a fixed seed.

### F2. Records and the vault hook (`wallet-core`, `wallet-vault`)

- **Owns:** `ids.rs`, new `wallets/seeds.rs`, `wallets/mod.rs`, `layers.rs`, `record.rs`, `record_keys.rs` (`without_secrets` only), `vault.rs`, `listing.rs`, `record_tests.rs`, `crates/wallet-vault/src/vault.rs`, every `VaultData { .. }` and `WalletRecord { .. }` literal in tests.
- **Contract:** the types under [Design](#an-account-is-a-seed-and-back-references), all new fields `#[serde(default)]` and skipped when empty; `KeyPhrase.words` skipped when empty; `SeedRecord::without_secret`; `VaultData::without_secrets` strips `secret` and keeps the rest; `WalletListStore::keep` compares `seeds` too; `Document::READS` and `upgrade` as above, with `open()` and both unlock paths saving after an upgrade. `VaultData::FORMAT` stays 3 here.
- **Tests:** a format 3 document reads as the new shape and writes back byte for byte when nothing was added; `wallets.json` holds no seed bytes; wallet-vault: a document with `READS` below `FORMAT` opens, upgrades once and is saved, and one below `READS` is refused.

### P1. QR kind 8 (`qr-protocol`)

- **Owns:** `crates/qr-protocol/src/{object,json,lib,tests}.rs`, and the new arm at `app-ui-kit/src/actions/sign_screen.rs` (turned away with the text `WalletKeys` gets) and `key_share.rs:308`.
- **Contract:** `QrObject::SeedKeys` as under [Sharing](#sharing-an-accounts-keys), tag 8, checked like `WalletKeys` with a label of at most 64 bytes; `encode_seed_keys`. No version bump.
- **Tests:** `every_kind()`, the JSON round trip and naming, refusals, and a sub-account with an ML-DSA-44 and a Falcon-512 key fitting one transfer.

### V1. Wrap a close (`wallet-core`)

- **Owns:** `wallets/vector/instructions.rs`, `wallets/relay/vector_wrap.rs`, `wallets/adapt/plan.rs` and `adapt/build.rs` where they pick signers, their tests, `review/explain` for the warning text.
- **Contract:** an instruction that is the Vector program's `Close` and names a wallet's *account* as signer is wrapped in a `Passthrough` of its own that signs as the account. Any other instruction naming the account as signer stays refused, and so does a close in a request that came from a site. Review says what closing gives up, and for XMSS and Winternitz that the key is not used again.
- **Tests:** the wrap's bytes against `vector_core`'s; refusals; the review text.

### T0. Screenshots of Wallets (`scripts`, label `no-changelog`)

- **Owns:** `scripts/drive-desktop.mjs`, the AGENTS.md paragraph about it.
- **Contract:** a `wallets` scenario: adds a wallet from a seed phrase and screenshots the Wallets screen and the open Add wallet dialog into `<outdir>/wallets.png` and `wallets-add.png`.

### C1. Account operations (`wallet-core`)

- **Owns:** new `wallets/seed_ops.rs` (above `vector_wallets` in `layers.rs`), `roster/mod.rs`, `roster/tests.rs`, `vector_wallets/rotation.rs`, `rotate.rs`, `rotation_tests.rs`, `record_kind.rs`.
- **Contract:**
  ```rust
  impl VaultData {
      pub fn add_seed(&mut self, label: &str, seed: &Bip39Seed, made_here: bool) -> Result<SeedId, RosterError>; // the one with that mark, when here
      pub fn open_sub(&mut self, seed: SeedId, sub: u32, vector: bool) -> Result<(), RosterError>;   // makes and keeps the public keys
      pub fn open_kind(&mut self, seed: SeedId, sub: u32, kind: SeedKind, label: &str) -> Result<Vec<WalletId>, RosterError>; // what was added, the Key first
      pub fn rename_seed(&mut self, seed: SeedId, label: &str);
      pub fn remove_seed(&mut self, seed: SeedId, wallets: SeedWallets /* Remove | Keep */) -> Result<(), RosterError>;
      pub fn mark_closed(&mut self, wallet: WalletId);
      pub fn set_default(&mut self, seed: SeedId, sub: u32, kind: Option<SeedKind>);
  }
  impl WalletRecord { pub fn seed_kind(&self) -> Option<SeedKind>; }
  ```
  `open_kind` follows the kinds table and the XMSS rule. `add_seed` makes `subs[0]`. `roster::acting_wallet` resolves a Key chosen in an account or a sub-account to its default wallet, beside what it does for `default_path` (as built, not done: see [The default wallet](#the-default-wallet)). `WalletSummary` gains `source` and `seed_kind`, and `summary()` names the account and sub-account. `prepare_vector_next_key` and `adopt_vector_key` take the tree (`&Bip39Seed`, `sub`) from the record's words when it has them, and from its account otherwise.
- **Tests:** each kind's record signs for the address `candidates` gives; the same phrase twice; Signer and Vector · Ed25519 adding the Key; XMSS fresh once, then restored; removing a wallet, an account with and without its wallets, and the XMSS refusal; an XMSS wallet of an account rotating to key 1 and found again by `adopt_vector_key`.

### C2. Upgrade from format 3 (`wallet-core`, `app-core` tests)

- **Owns:** new `wallets/seed_adopt.rs`, the `Document` impl in `vault.rs` (`FORMAT = 4`, `READS = 3`, `upgrade`), `crates/app-core/tests/integration/old_files.rs` and its fixtures, `locked_wallets.rs`.
- **Contract:** [The vault's format](#the-vaults-format), steps 1 to 4. A record whose check fails is left exactly as it was.
- **Tests:** the format 3 fixture opens, every address is what it was, and the saved vault is format 4 with no word of a phrase in it; a format 4 fixture is byte-identical after an unlock; two phrases and a passphrase make three accounts; a custom path keeps its `path`; a Seed record with a wrong `pubkey` is not touched; a Vector XMSS record at key 2 keeps key 2.

### C3. Status (`wallet-core`, `wallet-flows`)

- **Owns:** new `wallets/seed_status.rs`, new `crates/wallet-flows/src/seeds.rs`, `wallet-flows/src/lib.rs`.
- **Contract:** `candidates` and `read_status` as under [Status](#status).
- **Tests:** `FakeRpc`: absent, funded, an initialized Vector account of each scheme, a foreign owner; `candidates` equal to the addresses of the records C1 makes (a shared fixture phrase).

### V2. Close flow (`wallet-flows`, `flow-tests`)

- **Owns:** `crates/wallet-flows/src/vector.rs`, `crates/flow-tests/tests/integration/{vector.rs,migrate.rs,support/vector.rs}`.
- **Contract:** `vector::close(rpc, route, receiver) -> Result<Prepared, FlowError>` with the checks under [Closing](#closing-a-vector-wallet), and `close_ready(rpc, route) -> CloseReady` saying what still has to move. As built, `close` takes `&CloseKeys` before the receiver.
- **Tests:** on LiteSVM, with `node scripts/fetch-programs.mjs` run first: a Vector wallet of each scheme is emptied by Migrate, closed, and its rent arrives; a close with SOL or a token account left is refused; a close in the creation slot is refused; an XMSS wallet created again signs nothing it signed before.

### U0. Core and session (`app-core`, `app-ui-kit`)

- **Owns:** `crates/app-core/src/slices.rs`, `commands/vault.rs`, `crates/app-ui-kit/src/state/session/wallets.rs` and its tests.
- **Contract:** `WalletsView.seeds: Vec<SeedRecord>` (stripped); `Session::{add_seed, open_sub, open_kind, rename_seed, remove_seed, mark_closed, set_default}`, each through `enroll` so the address book names what was added (`Origin::Derived`). A phrase goes in as `&str` and is never kept in a signal by the session.
- **Tests:** the VirtualDom harness of `session/vault.rs`: add an account, add a kind, lock, and the locked view still groups them.

### X1. Share an account's keys (`wallet-core`)

- **Owns:** `wallets/shared_keys.rs`, `shared_keys_tests.rs`.
- **Contract:** `exportable_sub(vault, seed, sub) -> SeedKeys`; `VaultData::add_seed_keys(&SeedKeys, labels, fee_payer)`.
- **Tests:** the airgap round trip of `shared_keys_tests.rs` with an account, arriving twice, and arriving on the device that holds the seed.

### U1. Wallets screen (`app-ui-wallets`)

- **Owns:** `ui/wallets/mod.rs`, new `ui/wallets/seeds/`, a marked block of its own in `main.css`, `docs/design-system.html` if a component is new.
- **Contract:** [The hierarchy](#the-hierarchy): one list in place of the class groups, in the order entries were added. An account's row has its label, a `seed` chip and the first 8 hex digits of its mark, and a menu (Rename, Add sub-account, Export public keys, Remove). Under it, the rows its wallets at number 0 have today (`WalletRow`, `ContractWalletRow`, unchanged) and one line of the kinds not added, each with its status and a bare `.sm` Add; then each sub-account, the same once more. The default wallet carries a chip, and a row's menu has "Make default". (As built: the chip was dropped, D33.) A multisig and a standalone wallet are entries with their own chip and the row they have today. The header's filter narrows the list by chip.
- **Done when:** before and after screenshots from T0's scenario, desktop and phone width.

### U2. Add wallet (`app-ui-wallets`, `app-ui-kit` forms)

- **Owns:** `ui/wallets/add_modal.rs`, `add_state.rs`, `seed_import.rs`, `seed_new.rs`, `kinds/vector_form.rs`, `kinds/programmatic_form.rs`, `crates/app-ui-kit/src/state/forms/wallet.rs`, a marked block of its own in `main.css`.
- **Contract:** Seed phrase, new or typed, makes an account by default, with "Keep these words with each wallet instead" for today's records. The Vector and Programmatic forms gain a source "An account of this vault" (account, sub-account), which calls `open_kind` and asks for no words. A phrase whose account is already here says so and opens it. Every phrase field passes `secret_fields.rs`, and every signal that held words is wiped on drop and on lock.
- **As built:** Add wallet looks nothing up on chain. The numbers it offers to tick are derived on the device, and what the chain has at each is shown on Wallets once the account is added ([Open](#open)).

### U3. Close dialog (`app-ui-wallets`, `app-ui-kit` actions)

- **Owns:** `kinds/settings.rs` (a Vector wallet's section), `crates/app-ui-kit/src/actions/wallets.rs` (`close_vector`).
- **Contract:** in a Vector wallet's Settings: what it still holds, **Move everything out** (opens Migrate with this wallet as source), then **Close** (opens the transaction in Sign). When the account is gone: `mark_closed`, and Remove wallet.

### U4. Standalone wallets under their key (`app-ui-wallets`)

- **Owns:** `ui/wallets/mod.rs`, `ui/wallets/row.rs`, `kinds/contract_row.rs`.
- **Contract:** a programmatic signer or Vector wallet whose authority is a standalone wallet of this device is listed under that wallet's row, and is no entry of its own.

### X2. Share dialogs (`app-ui-wallets`)

- **Owns:** `kinds/key_share.rs`.
- **Contract:** Export public keys on an account's menu shows a sub-account as `SeedKeys`; "From another device" takes kind 8 and lists its keys under the account's label.

### Z. Docs and a full pass

- **Owns:** `docs/signing.md` (recovery phrases, moving wallets between devices, the kinds table), `docs/vector-fork.md` (decisions: the sub-account path, Close is built), `docs/architecture.md`, `README.md`, this file's status.
- **Does:** on a debug build, by `scripts/drive-desktop.mjs`: a format 3 vault upgraded, an account added, each kind added on devnet, a Vector wallet emptied and closed, a sub-account shared to a second instance. Lists what failed as issues.
- **As built:** the pass ran on a local `solana-test-validator` 4.4.2, not devnet, and what failed is listed [below](#what-the-full-pass-found) and in its pull request, not as issues.

## Later: choosing by account

M4, after M1 to M3 are in use. It is sketched here so that M1's records need no change for it; its packages get contracts of their own when it starts.

What is chosen, everywhere a wallet is chosen, becomes an entry of the Wallets list or a sub-account: an account, a sub-account, a standalone wallet, or a multisig. An account and a sub-account stand for their default wallet.

| | Package | What changes |
| --- | --- | --- |
| R1 | Choices (`wallet-core`) | `roster::choices(vault) -> Vec<Choice>`: accounts, sub-accounts, standalone wallets and multisigs, each with the wallet it resolves to and the kinds under it. `shareable_accounts` and `acting_wallet` are built on it |
| R2 | Switcher and pickers | `WalletSwitcher`, `PhoneWalletSwitcher` and `WalletPicker` list choices. An account or sub-account opens to its kinds for acting as another one this once. A picker with a condition (fee payer, member, authority) offers the kind that meets it |
| R3 | Sites | Connect lists choices in place of every wallet. Choosing an account or a sub-account shares its default wallet's address, with "Share another of its wallets" for the rest |
| R4 | Address inputs | `AddressPicker` and `AddressSelect` complete to accounts and sub-accounts by label, and fill the default wallet's address |

Rules to keep:

- **A grant stays an address.** `SiteGrant.accounts` is a list of addresses, and it stays one. Changing a default changes what the next Connect offers, never what a site already has.
- **A filled address is shown.** Completing a label to an address always shows the address and the kind it belongs to before anything is built with it.

## Order

```text
wave 1   F1   F2   P1   V1   T0          five agents, nothing shared
wave 2   C1   C2   C3   V2               after F1 and F2 merge (V2 after V1)
wave 3   U0   X1                         after C1 (X1 also after P1)
wave 4   U1   U2   U3   X2               after U0
wave 5   U4   Z
later    R1, then R2   R3   R4
```

**As it ran:** wave 1 merged to `main`. From wave 2 on, nothing waited for a merge: each package was branched from the one before it and its pull request based on it, so the rest is one stack, in this order:

```text
main ← C1 #315 ← C3 #314 ← V2 #316 ← X1 #317 ← C2 #318 ← U0 #319 ← U1 #320 ← U2 #321 ← U3 #322 ← U4 #323 ← X2 #324 ← Z
```

The stack merges from the bottom. Each pull request's diff is its own package only, against the one below it.

A wave starts when the packages it needs are on `main`. M1 is whole once U1 and U2 land; nothing before that changes a screen, and C2's format bump is the only thing a nightly build's user meets earlier.

Files more than one package touches, and who goes first:

| File | Packages | Rule |
| --- | --- | --- |
| `crates/wallet-core/src/layers.rs` | F2, C1, C2, C3 | One line each. F2 first |
| `crates/wallet-core/src/wallets/vault.rs` | F2, then C2 | C2 changes the `Document` impl only |
| `crates/wallet-core/src/lib.rs`, `wallets/mod.rs` | F1, F2, C1, C2, C3 | Re-export lines only |
| `crates/app-ui-kit/assets/main.css` | U1, U2 | Each in its own marked block |
| `crates/app-ui-wallets/src/ui/wallets/kinds/key_share.rs` | P1 (one arm), then X2 | – |
| `CHANGELOG.md` | every package but T0 | One line under Unreleased; rebase before merging |

### What every agent is told

- Read AGENTS.md, this plan and the package's section. Change only the files the package owns; when a contract cannot be met as written, stop and say why.
- `WalletKind`, `Protocol`, `SchemeId` and `SeedKind` are matched exhaustively, never with `_ =>`. `without_secrets` names every field.
- Bytes and rules live in `wallet-core`; a screen never derives a key or an address itself. What asks a node lives in `wallet-flows` over `SolanaRpc`.
- A phrase, a passphrase and a seed are `Zeroizing` or a `Secret*` type from the moment they are read, are never logged and never formatted with `Debug`.
- No new dependency.
- Before the pull request: `cargo fmt --all --check`, the Clippy step of `.github/workflows/ci.yml`, `cargo test` for the crates touched, a CHANGELOG line or `no-changelog`, and screenshots for anything seen.
- The last line of the report: the pull request's URL, its head commit, and the state of its checks.

## Decisions

| | Decision | Decided |
| --- | --- | --- |
| D1 | The sub-account is `wallet'` in the post-quantum trees and the account of `m/44'/501'/n'/0'` for Ed25519. Keys at 0 do not change | 2026-12-12 |
| D2 | One seed per account: the passphrase applies to every scheme. The vault keeps the 64-byte BIP-39 seed, not the words or the passphrase | 2026-12-12 |
| D3 | XMSS floors stay in the leaf marks. An XMSS kind comes in fresh only on the device that made the account, the first time; elsewhere the chain is read, and when it shows no use the person is asked | 2026-12-12, refined here; the chain and the question 2026-12-14 |
| D4 | A Vector wallet is closed only when empty, and the dialog moves its funds out first with Migrate | 2026-12-12 |
| D5 | Status is one read per sub-account, public keys are made once and kept, the offline build has none | 2026-12-12 |
| D6 | Format 4. Format 3 is read and grouped once, each record checked against its own address | 2026-12-12 |
| D7 | A wallet of an account keeps its own key in its record; the seed is read only to add, rotate and list | 2026-12-12 |
| D8 | The app says *account* and *sub-account*; the code says *seed* and *sub* | 2026-12-12 |
| D9 | The vault reads an older format through `Document::READS` and `upgrade`, only to bring it up to the current one. Nothing is written in an older shape | 2026-12-12 |
| D10 | Only the app's own close is wrapped as the account; a site's is refused | 2026-12-12 |
| D11 | A wallet one key controls is listed under that key: a signer or a Vector wallet under its account or sub-account | 2026-12-12 |
| D12 | The default wallet is an account's (at number 0) and each sub-account's. Sites, the switcher and address inputs choose accounts, sub-accounts, standalone wallets and multisigs (M4) | 2026-12-12 |
| D13 | Number 0 is the account itself, shown with no sub-account row. Sub-accounts are numbers 1 and up | 2026-12-12 |
| D14 | Multisigs are entries of the same list as accounts, told apart by a chip | 2026-12-12 |
| D15 | Standalone wallets are entries of that list too, so the class groups go. The chips are `seed`, `multisig`, `key`, `offline`, `hardware`, `vector`, not `seed` and `pda` | 2026-12-12 |
| D16 | A number's keys are entries of their own, one per scheme. Ed25519 is there from the start; ML-DSA-44, Falcon-512 and XMSS are each made only when the person adds that key, which makes nothing on chain and no wallet. A post-quantum key is no `WalletRecord`: not in pickers or the connect list, no balance, no Send, never a default | 2026-12-13 |
| D17 | Adding a post-quantum key asks whether to add its Vector wallet too, only where Vector wallets are on. "Not now" leaves the key alone; the wallet is added later from the + or the key's row | 2026-12-13 |
| D18 | A Vector wallet is of a key. Adding the Vector wallet of a scheme whose key is not added adds the key too. The wallet keeps its own copy of the key (D7), and its fee payer is set as before | 2026-12-13 |
| D19 | A key that is not Ed25519 is shown as the SHA-256 of its public key, 32 bytes in hex, in full: on its row, in a Vector wallet's Details and wherever `show_key` is used. Hex, not base58, which reads as an address. It is called "SHA-256 of its public key", never an address | 2026-12-13 |
| D20 | A key's chip is its scheme: "Ed25519", "ML-DSA-44", "Falcon-512", "XMSS". The Key kind is called "Ed25519" (`SeedKind::Key.label()`, `default_label`, "Acting as its Ed25519 key"); the variant keeps its name. Wallet chips are unchanged | 2026-12-13 |
| D21 | Post-quantum keys are offered whether or not Vector is on, and nothing makes them ahead of time: `open_sub` has no `vector` flag | 2026-12-13 |
| D22 | A key can be removed while no wallet here is of it, and added again from the same phrase it is the same key. A key whose Vector wallet is here is not removed until that wallet is | 2026-12-13 |
| D23 | A wallet at a path outside the presets is of its phrase's account, and of none of its numbers. Its record keeps the key it signs with (D7), names its account and its path in `source`, and drops the words and the passphrase, so the phrase is in the vault once. On Wallets the account's card has one more card inside it, after the sub-accounts, titled "Other paths", listing these wallets with their path as the chip; it has no number, no +, no sub-account menu and no default wallet, and folds like the others. The same holds wherever a wallet is made from a phrase at a path: the upgrade, and Add wallet | 2026-12-13 |
| D24 | A sub-account is named as it is added. "Add sub-account" opens a dialog titled for the number it adds ("Add sub-account 3"), with one field for its name, Cancel and Add; Enter adds, Escape cancels, and a name left empty shows as "Sub-account". The number is the lowest one from 1 not open, so a sub-account removed is the next added again, with the same keys. The number and its name are one change of the vault (`VaultData::add_sub`), and the name's rule (trimmed, empty is none) is `sub_label`'s, which naming it later applies too. The account's header shows its name with no `seed` chip and no mark; the mark is in the dialog that removes the account, the one place it still tells two accounts of one name apart | 2026-12-13 |
| D25 | An empty sub-account can be removed: number 1 and up, with no wallet of the vault of its number (of its kinds or at a path of the number), and no kind noted closed on chain there, since that note keeps a closed key from being added again. Its post-quantum keys go with it and come back from the phrase. It works without the account's seed too, dropping the record. "Remove" is last in its menu, in the danger style, disabled with its reason as its title when `VaultData::sub_removable` refuses. A public-key export of the numbers left is unchanged | 2026-12-13 |
| D26 | Each wallet says whether it is offered: one tick in its Settings, on by default, "Offer in the wallet picker and to sites". Off, it is not listed in the picker of the wallet the app acts as, nor in a site's connect (or sign-in) request. Everything else is unchanged: it stays on Wallets with its buttons, in Send's From, the fee payer pickers and Add wallet's forms, can pay fees, be an authority or a member, and is exported and shared as before. The field is `WalletRecord.offered` (missing reads as offered), kept in the vault, its backup and the copy kept while locked, and not in a public-key share: the other device decides for itself. One rule, `wallet_core::offer`, makes both lists. The wallet acting stays in the picker until another is picked, and turning the tick off never changes it. A site keeps what it was given: its reconnects, silent or not, are unchanged, and its next connect request lists what it was given, ticked, beside the wallets offered. With none offered, both say so and point to a wallet's Settings. Where a wallet is picked by itself (`acting_wallet`: the first after unlock, or after the one acting is removed) it is the first offered, or the first of all when none is. A hot key gets a Settings dialog that holds only this tick, and a row of a wallet not offered has a quiet note | 2026-12-13 |
| D27 | A number's card has one row per key, and a key's wallets are inside its row. The row's header, led by the scheme's chip, shows the key's **default**: the wallet chosen for it (`SubAccount.key_defaults`, one per key, `keyDefaults` in the vault, skipped when empty) while it is here, else the key's own wallet, else its first. For a post-quantum key that is its Vector wallet once added, and with none, the header is the key's SHA-256 (D19). The others are lines inside the row, each led by its own chip (`Key` for the key's own wallet or a post-quantum key's hash line, `EPS`, `Vector`), with everything a card of their own had; a signer or Vector wallet of no account whose authority is the Ed25519 key's own wallet is a line inside that row, never its default. A wallet's menu has **Make default** for a wallet that is not its key's default where the key has another wallet here. The number's default is always its key's default: choosing it makes it that key's default, and changing the default of the key that stands for the number moves the number's default with it; a number with none chosen, or whose choice is gone, is stood for by its Ed25519 key's default, then by the first post-quantum key's. So the account's and the sub-account's **Make default** chooses a key's row, not a wallet. A folded card shows only the header of the row that holds its default. A removed wallet's choice falls back as above; a closed one falls back once it is removed. A public-key export carries neither default, as it never carried the number's | 2026-12-13 |
| D28 | An account's programmatic signer is shown as `EPS`, "Ed25519 programmatic signer", where a few words name the account's kinds on Wallets: its chip, the + menu and the default dialog (`SeedKind::chip`). "Programmatic signer" stays its name in sentences, Details, Settings, Add wallet, From another device and standalone cards, and in a new wallet's name (`SeedKind::label`, `default_label`: "Treasury · Programmatic signer", which read "Treasury · Signer"). The `signer` filter pill is unchanged | 2026-12-13 |
| D29 | A fee payer can be refilled by the wallet it pays for. Every wallet that can pay fees (a hot key, of an account or not, an offline or a hardware wallet) has a tick in its Settings, off by default: "Refill the fees it pays", with the line "When this wallet pays the fee of another wallet's transaction, that wallet sends the fee back in the same transaction." A hot key had no Settings; it now has them, holding this tick alone. The field is `WalletRecord::refill_fees`, `#[serde(default)]` and left out when off, named by `without_secrets`, kept in the vault's backup and not carried by a public-key share. With it on, when the app rebuilds a transaction (`adapt::AdaptPlan::build`, which Send, Build, Review and Sign and a site's request all go through) whose fee payer is this wallet for one programmatic signer, one Vector wallet or one Squads vault, it adds one System transfer from that wallet to the fee payer at the end of what the wallet authorizes: inside the `Execute`, inside a `Passthrough`, or at the end of the vault's message. The amount is `wallet_core::refill`'s: for a programmatic signer, a Vector wallet and a smart account's run at once, the fee of the transaction as built, read from it (`DecodedTx::fee_lamports`: 5,000 lamports a signature, precompile signatures included, plus the priority fee, which a v1 transaction states in lamports, so refitting the limits later leaves it unchanged). For a vault's proposal (`squads_refill_lamports`): the fee of the transaction that stores it, which creates it and its proposal with the approvals it carries, and executes it too when it fits; when the execution is left for later, one more transaction at one signature for the fee payer, one for the acting member when it is a key other than the fee payer, and the same priority fee. Not covered: approvals other members send later with other fee payers, the rent the fee payer puts into the vault transaction's and proposal's accounts, and anything when a proposal is rejected or cancelled, since the vault's message never runs. Nothing is added when the wallet that acts is the fee payer, when several wallets without a key act in one transaction, when with it the transaction would be over 4,096 bytes (or the wrap could not carry it), when a vault's proposal would go less far with it (an approval or the execution held back) or its execution left for later would not fit a transaction of its own, or when the wallet's balance, read with the accounts the rebuild reads anyway, cannot pay it besides what the transaction already moves out of it and still leave either nothing or the rent of an empty account. The transaction then goes as it would have, and Review and Sign's note says why. Review names the transfer from the transaction alone (`refill::refill_lamports`: a System transfer to the fee payer of exactly its fee), with a "Fee refill" chip, so a device that signs offline shows the same; the QR round trip carries nothing new. Setup transactions (initializing a Vector wallet, creating a signer's nonce account), a vault transaction someone else created, and a transaction whose signatures exist or that the app only passes on are never changed | 2026-12-13 |
| D30 | Adding a wallet that needs an account on chain asks to set it up at once. When an account's programmatic signer (`EPS`) or Vector wallet has just been added on Wallets (from the + menu, from **Add Vector wallet** on a key's line, or from **Add Vector wallet** in the dialog that follows adding a key, D17, once the wallet is added), and it is not set up yet, a dialog (`InitAskModal`) names it as its row does ("EPS of Treasury", "Vector · Falcon-512 of sub-account 1 of Treasury") and says in two sentences what it needs and why, then who pays and that it is reviewed first, with **Not now** (also Escape) and **Create nonce account** or **Initialize**. The action runs what the wallet's own button runs (`create_nonce`, `initialize_vector`) and goes to Review and Sign; nothing is signed or sent from the dialog. A refusal, such as nothing to pay fees, shows in the dialog under its buttons, as it does under the wallet's own button. **Not now** leaves the wallet with its note and its button. Whether to ask is `init_answer`, over the kind, the read of its number made after the add (`SeedWork::read`, waited for), online, unlocked and the account's seed held here: a Vector wallet is asked about when that read says its account is absent, or part way through its own creation (begun here or on another device), when the dialog offers **Continue** with how many transactions are left; never when it is on chain or unusable; a signer when its record names no nonce account, since the read says nothing of nonce accounts; nothing is asked offline, locked, on a device without the seed, or when the read failed. Initializing a Vector wallet is signed only by its fee payer, so it uses none of an XMSS key's leaves, and the dialog says so. One dialog at a time: the key's dialog first; a newer setup ask takes the place of one still open. Add wallet's forms do not ask | 2026-12-13 |
| D31 | A sub-account is shown by its name alone, or by "Sub-account N" while it has none. Its number is the order it was made in and says nothing to the person once it is named, so it is never shown beside a name. Asked: "if named display only the name, otherwise do 'sub account N'. don't always show the index, it doesn't matter to the user". The card's header, its menu, the Name, Remove and default dialogs, the picker of Add wallet's account forms, and the sentences that name it (`sub_title`, `sub_phrase`, `number_name`: "Payroll of Treasury", "sub-account 2 of Treasury") follow it; a screen reader hears "Sub-account Payroll". The number stays where it is the point: the dialog that adds one ("Add sub-account 3"), what another device's keys say, and a new wallet's own name (`default_label`, "Treasury 1 · Ed25519"), which is kept in the vault and can be renamed. (As built: a named sub-account's wallets are named by its name instead, "Payroll of Treasury · Ed25519", and follow its renames, D35.) | 2026-12-14 |
| D32 | A line of an account's card has one kind chip, which says what it is and the scheme of its key: the scheme alone for a key or its own wallet (`Ed25519`, `Falcon-512`), `EPS · Ed25519` for the programmatic signer, `Vector · Falcon-512` for a Vector wallet (`SeedKind::chip`, `row_chip`). Asked: "Vector - scheme", "EPS - scheme" ("chances are in the future the EPS will be able to handle non ed25519 keys"), "scheme", "no key, no icons"; written with the " · " the app already puts between a kind and its scheme. It replaces the two chips of a row's header (D27: the scheme, then the wallet's) and the `Key`, `EPS` and `Vector` chips of the lines inside (D27, D28): no line has a `Key` chip. The + menu, the default dialog and the dialog that asks to set a wallet up name the kinds the same way, so the signer is "EPS · Ed25519" there too. Small icons in place of the chips (a key, a "V", a "P", with the name as a tip) were built first and dropped: they did not read well | 2026-12-14 |
| D33 | No chip marks the default wallet on Wallets. The `default` chip (U1) said only which row a folded card keeps, which the folded card shows by itself, and nothing else reads the default until M4 chooses by account. Asked: "go ahead with removing the default chip. keep the current make default wording". **Make default**, its tips, the dialog that chooses a number's default and `SubAccount.default` are unchanged, and a card still folds to the header of the row that holds its default wallet | 2026-12-14 |
| D34 | A wallet that cannot act yet says so in one way, whichever it is: a programmatic signer with no nonce account, or a Vector wallet whose account is not initialized on this cluster (`NotSetUp` in `kinds/contract_row.rs`). Its line, and its card when it is a wallet of its own, shows an info note beside its chips, no balance, and **Send** disabled with the reason; the note and the reason both say to make it in the wallet's Settings, where **Create nonce account** and **Initialize** are. Asked: "make EPS balance like vector when the nonce is not yet created -> don't display balance and disable send button" and "make vector like EPS on initialization of nonce -> if not created, only display the (i) icon with the tooltip that tells the user to initialize on the settings". Before it, a signer with no nonce account showed its balance and an enabled Send, and a Vector wallet's line had a line under it with the note and an **Initialize** button, and showed its balance once it was read. The dialog that asks as the wallet is added (D30) is unchanged, and so is Settings. A Vector wallet can already receive before it is initialized, so what it holds then is not on its line until it is initialized. *Since 2026-12-14 (V1)* a Vector wallet whose account the program's `Migrate` moved to another scheme or key is a third: the same note, no balance and Send disabled, saying the wallet can no longer act for the account, with no step to take. So is one whose address holds what no Initialize makes into its account (another owner's, or a key or data length the program would not have written): it read as not initialized before, and sent the person to an Initialize that refuses | 2026-12-14 |
| D35 | Renaming an account or a sub-account renames the wallets still under the default name it gave them, and keeps every other name. The name a wallet gets when none is typed (`default_label`) is kept as a plain string in the wallet's record and in its address-book entry, and before this a rename reached neither: after "first seed" became "Treasury", the address book still showed "first seed · Ed25519" over "Hot wallet · Treasury". The owner chose to rewrite default names at a rename and keep the rest, with no change to the vault's format. A wallet of the account (`source.seed`, no path of its own, a kind) whose name is exactly the default under the old names, " · ", and an ending its kind has had (today's `SeedKind::label`, or "Key" and "Signer", which #315 wrote until #329 and #333) takes the new names and keeps its ending (`VaultData::rename_seed`, `set_sub_label`, `seed_names.rs`). Its address-book entry follows where it still reads the old name, in the same save as the vault (`follow_in_book`, saved as adding a wallet is); an entry renamed by itself, and a contact, are left. For a sub-account's rename to reach its wallets, the default says the sub-account's name once it has one: "Payroll of Treasury · Ed25519", as a sentence names it (D31); one with no name keeps "Treasury 1 · Ed25519", so no default made before stops matching. One function makes both the name a wallet is added under and the one a rename compares against, so a wallet added after a rename is named as one added before it now is, and the renames compose. The line that says what a wallet is (`summary_of`) names the number the same way, "Payroll of Treasury". Limits kept: a name typed equal to the default's text follows too, since nothing tells it apart, and a name left behind by a rename made before this does not match and is not healed. Only this device's own address-book entries follow: an entry that is only in a group imported from another device keeps that device's name, while renaming one wallet by hand reaches it (`set_label` finds the address in whichever group holds it). A rename that changes no address-book entry saves the vault alone (`enroll_noting`), so an address book that cannot be written does not stop it. The other form weighed for a named sub-account was its name alone, "Payroll · Ed25519", as its card's header shows it; it was not chosen because the name is read away from the card, in pickers and the address book, where it would not say which account, and two accounts' sub-accounts of the same name would read the same | 2026-12-14 |
| D36 | An account's ML-DSA-44 key can be a wallet of its own: a typed signer, at the address SIMD-0759 gives the key, which it signs for itself in v2 transactions. It is one more kind of the number (`SeedKind::TypedSigner`), first among its key's wallets (D27), made from the key the account already keeps and the same one its Vector wallet signs with; what each signs cannot pass for the other. It pays fees wherever a hot key may, and is not offered where an Ed25519 key is needed: as an authority, a multisig member, a key to move a Vector wallet to, to sites, or in Export public keys. No public network takes v2, so there it cannot act and says so as D34 has it; on a custom network the app builds, signs and submits, following the transaction by the hash of its message, in a form that is provisional until a node runs v2. The proposal may change, the address included, which the dialog that adds it says. The vault goes to format 5, format 4 with this record, so that an earlier build refuses the vault whole. See [signing.md](signing.md#a-keys-own-wallet-the-typed-signer). |
| D37 | An account's ML-DSA-44 key and its typed signer (D36) are one thing, named by the wallet's Solana address. Asked: "an ML-DSA-44 wallet should display its Solana address only and wallet, and should remove the current row with SHA-256". Adding the key from the **+** adds its wallet in the same change, after the dialog that says the format is a proposal, and the Vector wallet is offered next; the **+** has one **ML-DSA-44** entry and no "own address" one. The key has no line: Copy public key and removing the key are in its wallet's menu, and Remove takes both, once the key's Vector wallet is gone. Wherever a key was named to a person by its hash (D19), an ML-DSA-44 key is named by that address; the wallet's Settings do not show the hash either (asked 2026-12-17: "fix the settings now"). A vault from before gets the wallets as it unlocks, with no change of format: the records are format 5's. A device without the account's seed has the key and no wallet, on a line named by the address. Falcon-512, XMSS and MAYO-2 are as D16 and D19 have them. See [signing.md](signing.md#a-keys-own-wallet-the-typed-signer). |

## Risks

- **An upgrade that changes key material.** Step 2 swaps words for a derived key. The check against the record's own address before each swap, the fixture test, and the store's backup of the format 3 file (kept until the second save) stand against a wrong key. A record that fails the check keeps its words.
- **XMSS on two devices.** An account makes typing a phrase into a second device ordinary. The XMSS rule and the existing restored path cover it; a device that loses `vector-leaves.json` is covered as today (16 leaves skipped, or a refusal).
- **Closing strands funds** sent to the wallet between the read and the close landing. The account can be created again for the same key to reach them, except that an XMSS or Winternitz account then signs nothing.
- **One phrase for everything.** Typing the words into another Solana wallet to reach the Ed25519 key exposes the post-quantum wallets too. Add wallet says so where the words are shown.
- **Derivation that changes every key.** F1 rewrites `phrase_key` over `tree_key`. The existing vectors pin it; F1 fails if one moves.
- **ML-DSA-44 addresses on a slow device.** Status for a sub-account expands one 20 KB key. Measured in U1 on the phone build before it is shown by default there.
- **Downgrades.** A format 4 vault does not open in 0.4.0. The release notes say so under "Before you update".

## Open

- Whether to narrow the kept seed to one node per tree (see [How the keys are hashed](#how-the-keys-are-hashed)). Possible later with no words typed.
- Whether a restored XMSS kind on the device that made the account, with its marks still there, may pick up at its recorded key in place of a rotation.
- Hardware wallets and the Seed Vault as accounts.
- A Squads multisig's vaults as its sub-accounts: vault 0 the multisig's own, the others nested, as for a phrase. Today each vault is a record of its own.
- M4: whether choosing a sub-account in the switcher may act as a kind other than its default for one transaction, or only by changing the default.
- Finding which sub-accounts of a typed-in phrase were used before: how far to look (10, as "Derive more" does), and whether to add what is found. Add wallet looks nothing up today.
- Resolving a chosen account or sub-account to its default wallet (`roster::acting_wallet`), with M4.
- Whether Export public keys should carry a sub-account's label. Today the receiving device names it "Sub-account".
- The smaller things the full pass found, below. Its failures A, B and C are fixed.

## What the full pass found

Package Z drove a debug build on Linux with `scripts/drive-desktop.mjs` and a scratch driver over the same helpers, against a local `solana-test-validator` 4.4.2 that ran the Vector program and its verifiers, with the public test phrases only. Passed: the format 3 fixture upgraded into one account, the same list locked and unlocked; accounts from new and typed words, the same words recognised, words kept with each wallet; every kind added from the list and from the Vector and Programmatic signer forms, XMSS fresh on the device that made the words and restored elsewhere; each Vector kind initialized and sending; sub-accounts, their name and the default wallet; an account's wallets moved out and closed, for Ed25519 and XMSS; a sub-account's public keys shared to a second instance, which holds the account with no seed and no number 0; an account removed with its wallets, and with them kept, which still sign; standalone wallets and the chips; a wallet at a path of its own beside its number's Key; and Airlock Offline, which adds accounts and kinds with no status.

What failed:

| | What was done | Expected | What happened | Where to look |
| --- | --- | --- | --- | --- |
| A | Add a Vector · ML-DSA-44, Falcon-512 or XMSS wallet from an account whose Key is a hot wallet here | A fee payer set, since the account's Key is a hot wallet that can pay | It has no fee payer: Settings says "Nothing on this device can pay fees for this wallet", and Initialize waits until one is chosen by hand | `open_kind_in` in `crates/wallet-core/src/wallets/seed_ops.rs` makes it with `WalletRecord::vector` and sets none; or the session's `open_kind` |
| B | Close a Vector wallet of an account (Ed25519, XMSS) from its Settings; the close lands | The section says the account is closed, links the close and offers Remove wallet | It reads "Not initialized" with Initialize, for minutes and after reopening, until the app is restarted; then it shows the closed section. History on disk had the entry, labelled, succeeded, with the wire `closed_from_here` matches. The `vector-close` scenario, a wallet of its own on a new vault, was recognised at once | `vector_close_state` and `closed_from_here` in `crates/app-ui-kit/src/actions/wallets.rs`, which read `session.history`; whether the history slice has the landed entry's wire and outcome before a restart |
| C | Move everything out on a second Vector wallet, after doing it on another | Migrate wallet opens with this wallet as its source | It opens with the first wallet as source ("No SOL is left to send"), even after the dialog was closed. Choosing the source by hand works | `Session::open_migrate` and the migrate form in `app-ui-kit`, which keep the earlier form |

- A is fixed in #326: a Vector kind that holds its own key is paid for by the account's Key when it is a hot wallet here.
- B is fixed in #328: reading the close no longer notes the kind. It did on every read, and each note gave every screen that reads the wallets a new list, whose render (seconds with a restored XMSS key in the vault) came before the answer while the section hid itself. The kind is noted once, after the answer is on screen.
- C is fixed in #326: Move everything out drops another wallet's move left on the Sign screen, so Migrate opens on this wallet.

Smaller things: a wallet at a path of its own, and a Key just added to an account, showed no SOL balance line while the pass looked at them; the line of kinds not added sits above a wallet at a path of its own at the same number; the `signer` chip leaves out a signer listed under its key (by design of the filter, above); `xdotool` finds no window titled "Airlock" in Airlock Offline, whose title is "Airlock Offline", which leaves its window at its default size; the format 3 upgrade was not driven on Airlock Offline.
