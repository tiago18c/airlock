# Signing

How a transaction gets from "something wants it signed" to the chain, for each kind of wallet and from each place a request can start. This describes the code as it is. Where the code falls short of what a flow needs, the gap is called out in place and listed again under [Known gaps](#known-gaps).

Browser requests and Sign-screen paste accept legacy, v0, v1 and v2. The QR handoff (QRS1) carries v1 and v2 ([below](#what-moves-between-devices)), and `decode_v1_transaction`, for what rebuilds a transaction as v1, stays v1 only. A scanned QR of a legacy or v0 transaction is refused; paste of legacy or v0 is accepted and routed as a browser request is (`wallet_flows::request::route`): signed as is when only hot keys are missing, otherwise converted to v1. Signing reads only the message bytes, so a v0 transaction is signed without its lookup tables; showing it needs them, and they are read over RPC.

A v2 transaction (SIMD-0759, a proposal no node runs: a v1 transaction behind the version byte `0x82`, whose signers each have a typed entry, Ed25519 or ML-DSA-44) is read, rebuilt and signed as a v1 one is (`TxFormat::is_v1_like`), and stays v2 through a rebuild with the same entries. The builder makes one only when a signer of the transaction is a typed signer it was told of (`TypedSigners`): the typed signer wallets of the vault ([below](#a-keys-own-wallet-the-typed-signer)), so every transaction none of them signs or pays for is the v1 one it was before, byte for byte. A v2 transaction is handed to another device as a v1 one is, its typed signatures coming back as their whole entries (`TxFormat::crosses_devices`, [below](#what-moves-between-devices)); only `decode_v1_transaction`, for what rebuilds a transaction as v1, refuses it. It is named by the hash of its message, not by a signature (`TxId::MessageHash`), and is sent and followed by that on a custom network ([below](#submitting-a-v2-transaction)). The format, the typed entries and their check are the Solana SDK's, from its unreleased `transaction-v2` branch (`VersionedMessage::V2`, `solana_typed_signature`); what the SDK leaves out is in `wallet-core`'s `typed_tx.rs`: an unsigned wire whose typed entries are laid out at their full length before anyone signs (the SDK lays out an empty Ed25519 entry for every signer, which grows when a typed key signs it, and Airlock signs either), and where each entry lies in a wire. The SDK does not hold a v2 transaction to 8,192 bytes, nor a v1 one to the 64 accounts, 64 instructions and 12 signatures that SDK 4 refused, or to accounts named once: `limits.rs` does, and the builder, the reader and every place a message is compiled check it (`limits::check_v1`).

## Concepts

### Wallet kinds

A wallet record (`wallet_core::wallets::record::WalletKind`) says where the key is, or whether there is one at all.

| Kind | Where the key is | What signs | Who pays the fee |
| --- | --- | --- | --- |
| Hot (`Keypair`, `Seed`) | In this device's vault | The key, over the transaction | The wallet itself |
| Offline (`Offline`) | On another device | That device, over the transaction it is shown | The wallet itself, or the wallet set as its fee payer |
| Programmatic signer | Nowhere. The address is derived from an authority key | The authority, over an *authorization message* whose instructions the transaction carries | The wallet set as its fee payer |
| Vector wallet | Held in the record, a hot wallet of this device, or elsewhere | The authority, over the *message* of the relay transaction's advance, which its scheme's verifier checks in a `Verify` | The wallet set as its fee payer |
| Squads multisig | Nowhere. The vault is a program-derived address | A member, by creating, approving and executing a *proposal* | The wallet set as its fee payer |
| Typed signer (`TypedSigner`) | In this device's vault: an ML-DSA-44 key of an account | The key, over a v2 transaction, for an address of its own ([below](#a-keys-own-wallet-the-typed-signer)) | The wallet itself |
| Hardware (`Hardware`) | On a Ledger, Trezor or Keystone the user holds. See [plan-hardware-wallets.md](plan-hardware-wallets.md) | The device, over the transaction, once the user confirms on it (`RouteStep::DeviceKey`) | The wallet itself, or the wallet set as its fee payer |

A Vector wallet and an Ed25519 programmatic signer share `WalletKind::Programmatic`; the protocol field says which. Schemes, the program deployment and the decisions behind them are in [vector-fork.md](vector-fork.md).

A hot key, a programmatic signer and a Vector wallet may also be made from an account, one recovery phrase kept once in the vault (below). Such a wallet is still a record of one of these kinds, with the key it signs with, so nothing on the signing path looks at the account.

### Accounts

An **account** (`wallet_core::SeedRecord`; the code says *seed*, since *account* means an on-chain account there) is a recovery phrase and its passphrase, kept once. Add wallet → Seed phrase makes one, from new words shown once or words typed in, unless **Keep these words with each wallet instead** is ticked, which adds wallets of their own with their words, as before accounts.

- **What is kept.** The words and the passphrase make the standard 64-byte BIP-39 seed (PBKDF2-HMAC-SHA512, 2,048 rounds), and the account keeps that seed (`secret`), not the words or the passphrase. Every key below starts from it, so it is as secret as the words, but the words and the passphrase are not at rest, and a stolen vault says nothing of the same words under another passphrase. The words cannot be shown again. A phrase typed in again is known by the account's *mark*, the first 16 bytes of `HMAC-SHA512("Airlock seed mark", seed)`, which is public: the same words and passphrase open the account that is here, never a second one, and Add wallet says so.
- **One passphrase for every scheme.** Every key of an account comes from that one seed, so the passphrase applies to the post-quantum keys too. A Vector wallet made from a phrase of its own (below) takes no passphrase.
- **Numbers.** Number 0 is the account itself; sub-accounts are numbers 1 and up (`SubAccount`, `sub` in the code), each with a label of its own. Each number has its Ed25519 key from the start, and at most one key of each post-quantum scheme, each made only when it is added (below). Its wallets are:

  | Kind (`SeedKind`) | Its key | The record |
  | --- | --- | --- |
  | Key, shown as "Ed25519" | Ed25519 at `m/44'/501'/n'/0'` (`Bip39Seed::ed25519_at`) | `Keypair`, a hot key |
  | Signer | The Key's, as authority | A programmatic signer whose authority is the Key. Adding it adds the Key first |
  | Vector · Ed25519 | The Key's | A Vector wallet signed for by the Key. Adding it adds the Key first |
  | Typed signer, shown as "ML-DSA-44" | The number's ML-DSA-44 key, `tree_key(seed, MlDsa44, n, 0)`: the one its Vector wallet has | A typed signer that holds its key. It is added as the key is, and removed with it |
  | Vector · ML-DSA-44, Falcon-512, MAYO-2 | `tree_key(seed, scheme, n, 0)`, at `m/n'/0'/0'` | A Vector wallet that holds its key. Adding it adds the key first |
  | Vector · XMSS | `tree_key(seed, Xmss, n, k)`, at `m/n'/0'/k'` | A Vector wallet that holds its key, and keeps the number `k` of the one it signs with now. Adding it adds the key first |

  The post-quantum keys come from the same trees as a phrase of their own (below): the number is the tree's `wallet'` step. Number 0 with no passphrase is the key a phrase of its own makes. The Ed25519 key of a number is made when it is opened (`open_sub`), and kept in the account, so listing it derives nothing.
- **Keys of their own.** A post-quantum key of a number is an entry of its own, not a wallet: **+** on Wallets adds it (`VaultData::add_key`), which makes the public key from the seed, keeps it in the account (`SubAccount.keys`) and makes nothing on chain. It is in no picker, holds nothing and sends nothing; the chain cannot check its signatures by itself yet, so a Vector wallet is what holds funds for it. The ML-DSA-44 key is the exception: it is added with a wallet of its own and has no line ([below](#a-keys-own-wallet-the-typed-signer)). Where Vector wallets are on, adding one asks whether to add its Vector wallet too, and **Not now** leaves it for later. Adding a Vector wallet of a key not added adds the key first. A key is removed (`remove_key`) only while no Vector wallet here is of it (`KeyInUse`), and added again it is the same key. The Ed25519 key is never added or removed (`KeyAlwaysThere`). A Falcon-512, XMSS or MAYO-2 key is shown as the SHA-256 of its public key, 64 hex digits (`SchemeId::key_hash`, `show_key`), and called that, never an address: its whole public key is kilobytes, and base58 of 32 bytes would read as an address. An ML-DSA-44 key has an address, its typed signer's (`SchemeId::key_address`), and `show_key` gives that: it is what names the key to a person everywhere but its wallet's Settings, which list the hash among the facts its address is made from. Its row's **Copy public key** copies the whole key in hex.
- **A wallet keeps its own key.** A wallet of an account is an ordinary record with the key it signs with, plus a `source` naming the account and the number (`SeedSource`). Signing, routing and rebuilding never read the seed. It is read only to add a wallet, to move an XMSS wallet to its next key, and to make a number's public keys.
- **A wallet at a path of its own.** A seed phrase wallet the upgrade (below) takes in at a path other than `m/44'/501'/n'/0'`, such as `m/44'/501'/n'`, keeps that path in its source: it is listed under its account and number, but is none of the number's kinds, so the number's Key can still be added beside it. A path outside the three presets is not taken in, and keeps its words.
- **XMSS: restored, or asked.** An XMSS wallet added from an account comes in fresh, signing from its first leaf, or restored, signing only a rotation ([below](#recovery-phrases-xmss)), as `KeyPhrase.restored` keeps it. Two fresh copies of one key both sign from leaf 0 and give it away, so a fresh XMSS wallet lives on one device only, and every other copy of the words comes in restored. The account's **+** and Add wallet's **An account of this vault** decide in two steps (`wallet_core::vector::xmss_arrival`, `check_xmss`), with nothing added until they have:
  1. **The chain first, wherever there is a node.** The account at the first key's address is read as the Wallets list reads it (`read_xmss_chain`). It shows use when it holds a later key (it was rotated), when fewer than its 256 leaves are left of the first key (a signature landed), or when `Migrate` moved it. It also shows a copy elsewhere when the account is there at all, complete or part way, and this device did not set it up: setting it up takes no signature of the key, so a device that has never signed may hold a fresh copy all the same, about to sign from leaf 0. Whether this device set it up is its history (`set_up_from_here`: a transaction sent from here that landed with an `Initialize` naming the account), which outlives a removed wallet. In each of these it comes in restored, with no question. A signature that landed is no sign of another copy when this device's leaf marks, kept by account and key so they outlive a removed wallet, cover every leaf the chain shows used: it goes on to the question. The one rotation that costs is no dead end: online, **Rotate key** reads the account itself. An airgapped device that holds the words never reads the chain, so an account an online device set up for it changes nothing there.
  2. **Then the person, on every device.** The device that made the words is asked too: nothing on it knows whether the words were typed into another device since, and this device may have set the account up for a wallet kept on another (setting up takes no signature of the key). Before this build, the device that made the words added its XMSS wallet fresh unasked, so typing the words into a second device and answering "No" there gave two fresh copies. The question asks whether another device holds the key, not whether the words were typed in elsewhere: on the second device the answer to that is always yes, and two copies that both come in restored rotate at one nonce with the same signature and cannot be told apart afterwards ([Whose move landed](#whose-move-landed)). Asked whether another holds it, the person answers "No" on the one device that keeps it, and that one alone signs from leaf 0.
  When the chain shows none of that, it proves nothing: a copy that holds the words and has not signed or set anything up, a signature that never landed, one on another cluster, and an account closed and created again leave nothing to see. So a dialog asks whether any other device or copy, in another app, a backup or one lost, holds this XMSS wallet now, or ever signed with it (`XmssAskModal`, [design system](design-system.md)). **Yes, or not sure**, the primary and focused, adds it restored: one rotation, paid by its fee payer, before it signs. **No, only this device** adds it fresh, and the dialog says what that binds: this device is the only one that ever signs with the key, and adding the words anywhere else later is answered **Yes** there. **Cancel** adds nothing. The dialog says what the chain showed: no account, something at the address the key signs for nothing in, or the account this device set up with every leaf left. With a node that does not answer, **No** is not offered: the wallet is added restored or not at all, and trying again once the node answers gives the choice. On a device with no node, an airgapped one, the chain is never checked, **No** is offered, and the dialog says only the person can tell. The answer is taken against the chain read again as it is given (`open_xmss`): if it now shows a copy elsewhere, the wallet comes in restored whatever was answered, and a note says so; if the node no longer answers, "No" adds nothing.

  Once added, the wallet takes the state the chain read (`adopt_account_state`), as a scanned one is taken: the key the account holds is found among the account's keys, away from the window (`VaultData::search_vector_key` on a copy of the vault), so a wallet whose account another copy rotated `n` times comes in holding key number `n`, with nobody saying how many. Nothing is signed. When the state cannot be taken, the wallet is added all the same and the note says why, on the list and on Add wallet's form, which stays open on it until closed. Keys that arrive from another device ([below](#accounts)) still come in restored without either step, since that device has the key.
- **Closed.** A stateful kind (XMSS) whose account was closed from this device (`SubAccount.closed`) is not added again at that number (`RosterError::Closed`): its key is not used again. A sub-account is for a new one. A stateless kind can be added again.
- **The default wallet.** Each number has one, the Key until another of its kinds is chosen (`SubAccount.default`; **Make default** in a wallet's menu, or in its account's or sub-account's). On Wallets no chip marks it (D33): a folded card shows its row's header. Nothing chooses by account yet, so choosing a wallet to act as still chooses that wallet: `VaultData::acting_wallet` goes by wallet, and with none chosen takes the first one offered (D26).
- **Names.** A wallet added from an account with no name typed is named for its number and its kind (`default_label`): "Treasury · Ed25519" at number 0, "Treasury 2 · Programmatic signer" at a sub-account with no name, and "Payroll of Treasury · Vector · XMSS" once it is named Payroll. Renaming the account or a sub-account renames each of its wallets whose name is still that default under the old names, in the vault and in the address book where the entry still reads it (`VaultData::rename_seed`, `set_sub_label`, `follow_in_book`; D35). The endings earlier builds wrote, "Key" and "Signer", count as defaults and are kept. A name typed is kept, unless it is exactly the default's text, which cannot be told apart. A name left behind by a rename made before this rule does not match, and stays as it is. A wallet at a path of its own has no default name.
- **Removing.** Removing a wallet leaves its account. Removing an account asks about its wallets: remove them too, or keep them as wallets of their own, which they can be since each holds its key. An account with an XMSS wallet is not removed while that wallet stays (`KeepsSeed`), since its next keys come from the seed.
- **An account whose seed is elsewhere.** Keys that arrive from another device (below) make the account with no seed (`secret: None`): a grouping of offline wallets, and Vector wallets and signers whose key is elsewhere. Nothing is added from it here (`SeedElsewhere`), and it may have no number 0, when only a sub-account was sent.

#### A key's own wallet: the typed signer

(D36.) SIMD-0759 proposes v2 transactions, in which a signer may be an ML-DSA-44 key: the signer's address is a program-derived address of the System program, from the seeds `"typed-signer"`, the scheme's byte (`0x01`), the SHA-256 of the public key and a bump (`solana_typed_signature::find_address`), and its entry in the transaction carries the scheme, the bump, the 1,312-byte public key and the 2,420-byte signature, 3,734 bytes in all, in a transaction of up to 8,192. A **typed signer** (`WalletKind::TypedSigner`, `SeedKind::TypedSigner`, `wallets/typed_signer.rs`) is that address as a wallet: it holds SOL and tokens, signs for itself, and can be the fee payer.

- **The same key as the Vector wallet.** Nothing new is derived: it is the ML-DSA-44 key of its number (`SubAccount.keys`), which `open_kind` makes again from the seed and refuses unless it is the one kept. The record holds the scheme, the public key, the bump and the expanded private key, as a Vector wallet that holds its key does. One key under two wallets is safe because what one signs never passes for the other: a Vector wallet's key signs the 39 bytes `"vector:" || digest` (`vector::signed_message`), and a typed signer signs a v2 message, which starts with `0x82` and is far longer. The two addresses differ too: the Vector wallet's comes from the Vector program, the typed signer's from the System program.
- **Its place in an account.** (D37.) It is its key's own wallet, so it comes first among the key's wallets and stands for the key on its row (D27: `key_kinds(MlDsa44)` is the typed signer, then Vector). On a device that holds the account's seed, the key and this wallet are one thing: a number keeps its ML-DSA-44 key exactly when it has this wallet. The **+** has one entry, **ML-DSA-44**, and a dialog says what it is, and that its format is a proposal, before anything is added (`TypedAsk`); then `VaultData::add_key` adds the key and the wallet in one change (`give_typed_signer`), and the dialog that offers the key's Vector wallet follows. Adding the Vector · ML-DSA-44 wallet of a key not added adds the key, and so this wallet, first. The key has no line of its own: this wallet's line, with its address, is the key's, its menu has **Copy public key**, and its **Remove** is `remove_key`, which removes the key and the wallet together and is refused while the key's Vector wallet is here (`KeyInUse`; the menu item is disabled and names that wallet). Its default name ends in "ML-DSA-44", and renaming follows as for every kind (D35).
- **Vaults from before.** A vault that holds an ML-DSA-44 key with no typed signer, one saved before D37 in format 3, 4 or 5, is given the wallets as it is unlocked (`VaultData::give_typed_signers`, from `finish_unlock` in `app-core`), saved at once and named in the address book. The format stays 5: the records are the ones format 5 already has, so there is nothing for `Document::upgrade` to rewrite, an upgrade would not run for a vault already at 5, and a build from before D37 still opens the result. A key the seed no longer makes is left as it is, and so is a key whose account's seed is on another device: that one keeps a line, named by the address, until the seed is added (`add_seed`), which gives it its wallet.
- **A key from another device.** Export public keys carries the key, not the wallet (the record holds a private key), with its Vector wallet or alone (`KeyRole::Key`). Read on a device without the account's seed, the key is listed by its typed signer address, never its hash, and is added with its wallet, whose key is elsewhere (`WalletKind::TypedSigner { elsewhere: true }`, `WalletRecord::typed_signer_elsewhere`, `VaultData::give_typed_signers_elsewhere`): the device derives the address itself, from the 1,312-byte key at its canonical bump, the one the device that holds the key signs at, and nothing that arrives states an address or a bump. Such a wallet is an offline wallet of its kind: it shows its balance and builds a send on a network that takes it (`RouteStep::OutsideKey`, the transaction v2 with its entry laid out), signs nothing here (`can_sign` is false, `typed_signer_key` refuses), and Review and Sign hands what it builds to the device that holds the key. Should the account's seed come to this device, the next unlock gives the wallet its key (`give_typed_signers`, `hold_typed_key`). The flag is written only when set, so a record of a key held here is byte for byte what it was, and the vault stays format 5. A build from before reads the keys as it always did, and makes no such wallet.
- **Signing and paying.** A transaction is v2 exactly when a typed signer is one of its required signers. Every place that compiles for a wallet of the vault passes the vault's typed signers (`VaultData::typed_signers`, `SigningRoute::typed`, `AdaptPlan::typed`, the `_for_signers` and `_for` builders), and a rebuild keeps the entries its transaction came with. It routes as a key (`RouteStep::Key`), and signs once the vault is unlocked (`WalletRecord::typed_signer_key`, `Session::typed_signers_for`). It may be the fee payer wherever a hot key may. Paying for the same account's Vector · ML-DSA-44 wallet, a transfer is one v2 transaction of 6,543 bytes, signed twice by the one key, once as the fee payer and once in the `Verify`, with no Ed25519 key in it. The account's creation paid that way is 5,283 bytes. Both are under the 8,192 bytes a v2 transaction holds, and no node is known to take them: the test network that takes v2 transactions (Agave 5.0.0-alpha.2) refuses over its RPC whatever is longer than 4,096 bytes, `decoded data too large: 6542 bytes (max: 4096 bytes)`, for a send and for a simulation alike, while the same creation and transfer paid by an Ed25519 key land there (1,613 and 2,840 bytes, about 1.12M and 264k CU). A refusal for size is told apart from a node that reads no v2 transaction (`wallet-rpc`'s `v2::unread`): Submit gives the size and the node's words. The `typed-signer` drive scenario runs all of it.
- **Where an Ed25519 key is needed, it is not offered.** It is no authority of a programmatic signer or a Vector wallet, no member of a multisig and no key a Vector wallet is moved to (`RouteError::NotEd25519`, `WalletKind::signs_ed25519`), it signs no message, and it has no durable nonce of its own.
- **Sites.** It is not listed to a site that connects, and no address-book entry tied to it is (`shareable_accounts`): the Wallet Standard's accounts sign messages and legacy, v0 or v1 transactions with an Ed25519 key, and a site would be handed an address that can do none of that.
- **Another device.** It has no entry of its own in Export public keys (kind 8): its key goes, with its Vector wallet or alone, and the other device derives the wallet from it (above). A v2 transaction it signs or pays for crosses to another device by QR or as text, an offline one included, and its signature comes back as its entry ([below](#what-moves-between-devices)).
- **Networks.** No public network takes v2 yet, so on mainnet, devnet and testnet the wallet cannot act (`Cluster::takes_typed_signers`): its row has a note ("This network does not take ML-DSA-44 signatures yet (SIMD-0759). Nothing sent to this address can be moved until it does."), no balance and Send disabled, as every wallet that cannot act (D34). On a custom network it builds, signs and submits ([below](#submitting-a-v2-transaction)). A typed signer is offered as a fee payer only where the network takes it (`payers`), and a wallet whose fee payer is one says so in its Settings and is refused before Review and Sign on a network that does not (`refuse_payer_not_taken`, `RouteError::PayerNotTaken`). The proposal may change, the address derivation included, and the dialog that adds the wallet and its Settings say so: what is sent to the address on a real network could stay there for good.
- **The vault's format.** Format 5 is format 4 with this kind of record. Format 4 is read as it is and saved as 5 at the next unlock, with nothing else changed, so that a build from before, which cannot read such a record, refuses the vault whole (`OtherFormat`) rather than fail on one wallet.

#### Submitting a v2 transaction

**Provisional.** No node runs v2, and the proposal does not say how a node's RPC names a v2 transaction (the Transaction ID discussion, solana-improvement-documents 763). Everything the app assumes about it is in one file, `crates/wallet-rpc/src/naming.rs`, and is to be set from what the first node that takes v2 does. `crates/flow-tests/tests/v2_live.rs` is the test to run against that node ([how](../crates/flow-tests/README.md#against-a-node)).

- **The id.** `TxId` is a signature (legacy, v0, v1) or a message hash (v2: the SDK's transaction id, BLAKE3 of `"solana-tx-message-v1"` then the message, `solana_transaction::txid`, `WireView::id`, which no signature is part of, so Review and Sign shows it before anyone signs; it is the message's, and changes when signing moves the transaction to a fresh blockhash). It is what Submit, the tracker, a notice, History and the explorer link carry. A v2 id is shown as **Message hash**, 64 lowercase hexadecimal digits as the SDK writes it (`txid::to_hex`), on Review and Sign, on Submit, in its notice and in History, and has no explorer link (`explorer::tx_url`).
- **Sending.** `wallet-rpc` sends a v2 transaction as its bytes in base64, with the options every other send has, and reads nothing into the answer: the id is the one computed here, and what the node answered is kept for the session and logged with it (`airlock::tx`). A node that cannot read the bytes is said to be one that does not take v2 transactions, with its own words after. `simulateTransaction` is asked the same way, and a node that cannot is said to be one that cannot simulate v2 transactions.
- **Asking about one.** `getSignatureStatuses`, `getTransaction` and the `before` of `getSignaturesForAddress` name a v2 transaction by, in order: what the node answered its send with, the form the node last took, then the id in hex (`txid::to_hex`), the SDK's index key in base58 (the id then 32 × `0xff`, `txid::index_key`), `base58(recent_blockhash || id)` and the id in base58 (`naming::CANDIDATES`, `TxNaming::lookups`). The first form the node answers with something is remembered for that node until the app closes (`TxNaming::of_node`). `getTransaction` asks with `maxSupportedTransactionVersion` 2 for a v2 id only, and its answer is read without the SDK's typed reader, which knows no version 2. A request about signatures alone is byte for byte what it was.
- **Lists.** A name in an address's history that reads as none of these is left out and logged, and the rest of the page is kept (`naming::read_name`).
- **What is kept.** `history.json` and `notices.json` keep a signature as they always did (base58 text in the first, 64 numbers in the second) and a message hash as 64 hexadecimal digits, so a file from before reads as it is and is written back the same; a build from before does not read a file that holds a message hash.
- **Sites.** `signAndSendTransaction` answers a site with a 64-byte signature, which a v2 transaction does not have: one is refused before it is sent (`site_send::not_named_by_a_signature`). No site is offered a typed signer, so none can ask for one of its own.
- **Other devices.** A v2 transaction crosses to another device and back as a v1 one does ([below](#what-moves-between-devices)). Airlock Offline reads it, shows it on Review as the online app does, with its Message hash and each signer's scheme, and signs it with a typed signer of its vault.

#### The upgrade from format 3

A vault of format 3 is brought to the current format the first time it is unlocked (`VaultData::upgrade`, `wallet_core::wallets::seed_adopt`), and saved at once; the store keeps the format 3 file as its backup until the next save. An earlier build does not open the format it is saved in. Nothing is taken on trust: a wallet is taken into an account only when the key the account makes for it is the key it has, and any other is left exactly as it was, words and all, and signs as before.

- **Seed phrase wallets.** Each one's words and passphrase make a seed, and wallets whose seeds share a mark share an account, labelled "Recovery phrase 1", "Recovery phrase 2" and so on in the order they are met, as not made here. A wallet whose key at its path is its address becomes a hot key with a source: the Key of its number at `m/44'/501'/n'/0'`, or a wallet of that number that keeps its path at another of the three presets. At a path outside the presets it is a wallet of the account and of no number, that keeps its path (`SeedSource::number()` is `None`). A second wallet at the same Key is left as it was.
- **Vector wallets with a phrase of their own** (Ed25519, ML-DSA-44, Falcon-512, MAYO-2, XMSS) are checked against the key the words make at the number of the key they sign with now, and against the key the account was created with. One that passes becomes a wallet of number 0. XMSS keeps its phrase with the words emptied, for the number of its key and whether it is restored; the others drop it.
- **A programmatic signer or Vector · Ed25519 wallet** whose authority is a wallet that became a Key, at the address the account gives that kind, is taken in beside it.
- **Left alone:** private keys, offline and hardware wallets, multisigs, a wallet whose words do not give its address back, and wallet ids, so fee payers, members, authorities, the selection and the address book hold.

It runs once. A seed phrase wallet added afterwards with **Keep these words with each wallet instead** stays a wallet of its own.

### The signing route

A wallet without a key is signed for by another wallet, which may itself have no key. `wallet_core::wallets::route::signing_route` follows that chain to the key at the end and picks the fee payer:

```mermaid
flowchart LR
  S["Squads multisig<br/>(vault acts)"] -->|member_wallet| P["Programmatic signer<br/>(derived address acts)"]
  S -->|member_wallet| V["Vector wallet<br/>(account acts)"]
  S -->|member_wallet| K
  S -->|member_wallet| O
  P -->|authority_wallet| K["Hot key<br/>(this vault)"]
  P -->|authority_wallet| O["Offline key<br/>(another device)"]
  P -.->|no authority_wallet| X["Outside key<br/>(not a wallet here)"]
  V -->|Held or Wallet| K
  V -.->|Outside| X
```

- The longest chain is Squads, then a programmatic signer or Vector wallet, then a key. A multisig cannot be a member of a multisig here.
- The fee payer is the first `fee_payer` set along the chain, starting at the wallet asked. When none is set, the key at the end pays, if this vault holds it. A fee payer must be a key: a hot wallet, or an offline wallet, whose signature then comes from the device that holds it (`WalletKind::can_pay`). The online app offers hot wallets as fee payers; Airlock Offline offers offline wallets beside them, so a key kept in the online app can pay for a wallet of the airgap device, which signs first.
- A Squads member must be in the multisig's member list, when that list was read from the chain.
- A Vector authority that is Held lives in the Vector record (not a separate hot wallet). Falcon-512 and XMSS sign on every build but the web one: desktop, airgap and Android.

### Two kinds of signature

- A **transaction signature** covers the whole message. It sits in the transaction's signature slots. The first slot is the fee payer's.
- An **authorization signature** covers either the message of a programmatic signer's `Execute` (Ed25519, 64 bytes in instruction data) or the message of a Vector advance (in the account's `Verify`, as long as the account's scheme makes it). Both change the message, so every transaction signature made before them is removed.

`wallet_core::review::signing::sign_locally` signs in one order: every authorization this device can make (Ed25519 `Execute` slots, then Vector `Verify`s), with a stateful Vector key (XMSS) last among them. A press that signs any authorization stops there. The transaction itself is signed on a later press, once none is outstanding. An authorization changes what runs: an unsigned one makes simulation fail early, so the compute it reports is far too low. Between the two presses the Sign screen simulates the authorized transaction at the highest compute limit and fits both limits to what it used. A simulation that fails leaves compute at the maximum. Online, the transaction press waits until the node has answered for the message on screen (`wallet_flows::offer::may_sign`, `simulating`), so the simulation is read before the last signature is made, even when one device holds both the authority and the fee payer. An authorization press does not wait: nothing simulates before it. The browser's quick Sign is not offered when this device signs an authorization; Review does it in two presses.

### Signer states

The Sign screen lists every signer with one state (`wallet_core::review::signing::SignerState`):

| State | Meaning |
| --- | --- |
| Signed | A valid signature is in place. |
| On this device | Not signed, and this vault holds the key. |
| Needed from elsewhere | Not signed, and the key is on another device. |
| Invalid | Something is in the slot and it does not verify. |

A transaction can be submitted once every line is Signed. While an authorization is still needed from elsewhere, a local fee payer is shown as waiting rather than signable.

A multisig's wallet holds three settings: the wallet that acts as its member, the wallets that approve together with it (`approves_with`), and the durable nonce account a combined approval uses when one of them is offline (`approval_nonce`). They are set in the multisig's Settings, the wheel on its card on Wallets, and written on Save. In the online app, Settings also proposes a change to the multisig itself, in a section of its own: see [Squads multisig](#squads-multisig). Its Details, the "i" beside it, shows them with the multisig's accounts, threshold and members. An offline wallet approves together with others only on that durable nonce. See [Squads multisig](#squads-multisig).

What the multisig itself holds is kept on its wallet as the chain last showed it: the members with what each may do, the threshold, the time lock, the config authority (settings authority on a smart account) and, on v4, the rent collector. It is read when the multisig is added, once each time the vault is unlocked in the online app (as soon as the node answers), whenever the Proposals modal opens, after any transaction that names the multisig lands from Review and Sign (an executed change to the multisig takes effect at once; `refresh_after_landing`), and by Refresh in Details (`app_ui_kit::actions::squads`). Every reading goes through `WalletKind::set_squad_config`, and the vault is written only when something changed. A multisig the node does not have, or a node that does not answer, leaves the wallet as it was. A wallet chosen to act or to approve together that the chain no longer lists as a member stays chosen and is marked "not a member" in Details and Settings, and the route refuses it, so nothing is signed for it in a member's place without the person choosing again. Only when the members were never read and no wallet acts yet is the first member on this device chosen.

A smart account's address comes from a number its program counts up on each network, so the same address is someone else's account on another network, or on the same one when they take the number first. Its wallet therefore records its network (`SquadNetwork`), and on any other it has no address: it is not read, offered or shown as yours, and no route starts from it (`VaultData::on`). A record from before this has no network and gets one when the node shows exactly the members and settings it kept, or, read again by hand in Details, at least one of its members; looked for and not recognised, it has no address until it is. A smart account created here is saved at once with the key that signs its creation, and has no address until the chain shows that creation landed (`Squad::is_created_by`): what the account holds is no proof, since anyone can create one with the same members. A v4 multisig's address comes from a key only its creation had, so it needs none of this.

`next_step` says what Sign is about to do: an *authorization* (intent) while any authority line is open, then the *outer transaction*, then nothing (Submit). The Sign button reads **Sign authorization** or **Sign transaction**, and **Sign transaction and submit** when that press leaves nothing missing on an online device. Signers with an authorization are grouped under "Authorization (intent)" and "Transaction".

`sign_steps` lays the same status out as the row of steps above the transaction, in the order signing has to happen:

| Step | Shown when | Behind once |
| --- | --- | --- |
| Rebuild | the transaction asks a keyless wallet to sign, or this screen rebuilt it | it is rebuilt |
| Sign authorization | an authority line's key is on this device | each of those is signed |
| Collect authorizations | an authority line's key is elsewhere | each of those is in |
| Simulate | always | the node answers; offline it is skipped |
| Sign transaction | a fee payer or signer key is on this device | each of those is signed |
| Collect signatures | a signer's key is elsewhere, other than a site's new account | each of those is in |
| Submit, Return to site, or Share to submit | always: a site's request goes back to it, and an offline device shares | the transaction went back to the site |

The first step not behind is the current one. A simulation runs once there is no rebuild left and every authorization is in, so Simulate sits after those steps; it runs by itself and is never the current step, and a failed one does not hold signing back. When a Vector key here signs after authorizations from elsewhere, Collect authorizations comes first. An expired blockhash holds the current step back when the transaction signature covers it.

Sign shows the row for every transaction, even when its steps are only Simulate and Sign transaction, then Submit or Return to site, so the screen reads the same from one transaction to the next. In a batch the row of transactions stays, and the steps of the one on screen are left out when they are only those (`only_simulate_and_sign`).

### Rebuilding for a wallet without a key

A transaction that names a programmatic signer's address, a Vector wallet's address or a Squads vault as an ordinary signer cannot be completed: no key signs as those addresses. `wallet_core::wallets::adapt` rebuilds it. The plan (`plan_adaptation`) is made offline. Carrying it out (`wallet_flows::adapt::rebuild`) reads the chain for the multisig's next transaction number, the signer's nonce or each Vector account's data, and a fresh blockhash, so it needs a connection. The rebuild probes at the highest compute limit, then sets both the compute and loaded-accounts limits from what that simulation used plus 10%. Sign does the same again once every authorization is signed, so the inner instructions are included in the measure.

- **Programmatic signer.** The instructions move into an authorization ordered by the signer's nonce. A hot wallet pays and relays.
- **Several programmatic signers.** They share one authorization, with a place for each authority's signature. It is ordered by the nonce of one of them: the first, in the vault's order, that has a nonce account. The others need none. Each authority signs the same message, on its own device and in any order.
- **Vector wallet.** A Vector wallet's address is its account's system PDA (`vector::wallet_address`), which the System program owns, so what it signs runs as the site built it: a transfer, rent for a new account, a token account it owns. Each Vector account that signs gets a `Verify` of its scheme's verifier program, and one `Advance` right after them lists the accounts themselves (`vector_account`, not the wallet's address), then each run of instructions next to each other that Vector wallets sign becomes one `Passthrough` that runs as the system PDA of every account the run names (at most 16), whichever of them signs each instruction. A hot wallet pays and relays. The wrap names each account by the key it was initialized with; the context carries each account's nonce, read from the chain with the key it holds now, and for XMSS its leaf floor. Every `Verify` names the message the accounts sign, which takes in every nonce, so the wrap is built with a placeholder and the message named once it is computed. The `Advance` expires: its `valid_until` is the slot the node was at when the plan read its accounts (the Clock sysvar is read with them) plus `vector::AUTHORIZATION_SLOTS`, 9,000 slots or about an hour, and every signature covers it, so neither the relay nor one signer can extend it. When an XMSS account signs it never expires (`vector::valid_until`): one that lapsed before landing could only be replaced by a second signature from the same leaf, which gives the key away. The `Advance`'s sentence on the Sign screen names the slot ("authorizes this transaction until slot …"), and Inspect shows it as **Valid until slot**. One that never expires (`NEVER_EXPIRES`) reads "…authorizes this transaction, and the authorization never expires", its field **Valid until slot · Never expires** (`review::explain`; the IDL file is unchanged).
- **Several Vector accounts.** They share one `Advance`, each with its own `Verify` before it, in the same order. They all sign one message (`vector::advance_message`): the transaction's instructions sysvar without each `Verify`'s digest and signature, the `Advance` with what each account holds next included, then each account's nonce, so each signer needs every signer's nonce. A key signs `"vector:" ‖ message`, never the message bare (`vector::signed_message`); XMSS signs its SHA-256. Stateless schemes sign in any order; XMSS signs last.
- **Squads vault.** The instructions are stored as a vault transaction with the multisig's next number. The new transaction creates it and its proposal. The acting member approves it if it may vote, and executes it if one approval is enough, there is no time lock, the member may execute and the result fits in one transaction.
- **Squads smart account, at once.** When the acting member and the wallets that approve together with it can cast every vote the threshold asks, one of them may execute, there is no time lock and the result fits, nothing is stored. One `executeTransactionSync` runs the instructions as the vault, and those members sign it in place of votes. The program checks that they are members, that together they may initiate, vote and execute, and that enough of them may vote. Otherwise, or when the execution does not fit or cannot be wrapped for a member without a key, the proposal is built as above. v4 has no such instruction. Review opens it as it opens a stored transaction (`InnerKind::SquadsSync`), and Build edits what it runs (`CarrierKind::SquadsSync`). Both also open its second version, `executeTransactionSyncV2`, which other apps may send and this one does not build, when it carries instructions. When it carries an action for a policy to check, it is not read.
- **Squads with a programmatic or Vector member.** The proposal is built for the member, then wrapped in that member's authorization (Execute or Advance), in the order `adapt` already uses. The approvals are ordered so every programmatic member's instructions sit together in one `Execute` (required) and every Vector member's sit together in one `Passthrough` (when some order and executor allow it), as in `[Verify…, Advance, Execute, Passthrough]`. The same order applies to a combined approval of an open proposal.

- **A fee payer refilled by the wallet it pays for (D29).** When the fee payer the rebuild uses has its refill on (`WalletRecord::refill_fees`, "Refill the fees it pays" in its Settings) and one programmatic signer, Vector wallet or Squads vault acts, the rebuild adds a System transfer from that wallet to the fee payer at the end of what the wallet authorizes, so its key signs it as it signs the rest: inside the `Execute`, inside a `Passthrough`, or at the end of the vault's stored or run-at-once message. The amount is the fee the transaction pays, read from it (`DecodedTx::fee_lamports`); a vault's proposal whose execution is left for later also pays back an execution's fee (`refill::squads_refill_lamports`). It is left out, and the transaction built as it would have been, when the acting wallet is the fee payer, when it would not fit, when a proposal would go less far with it, or when the balance read for the rebuild says the wallet cannot pay it; the note above the transaction says it was added or why it was not. Review names it with a "Fee refill" chip from the transaction alone (`refill::refill_lamports`), so the device that signs offline shows the same. The fee payer signs nothing new.

The rebuilt transaction is what gets reviewed and signed. Signatures the original carried are void.

### Transaction lifetime

A transaction built on a recent blockhash is accepted for roughly 30 to 45 seconds. A round trip through another device often takes longer.

- In Build, Advanced lets a transaction use a durable nonce instead. It then stays valid until the nonce advances.
- An offline wallet can have a durable nonce of its own, with its key as the authority (see [Offline wallet](#offline-wallet)). What that key signs for itself is compiled on it: Send, Stake and Build's default, and a site's request the key alone still has to sign.
- A programmatic signer's authorization and a Vector advance's message cover no blockhash. Before the local fee payer signs a relayed transaction, the Sign screen moves it to a fresh blockhash when it is online and nothing has signed the transaction yet. A Vector authorization still lapses at its `valid_until`, whatever the blockhash.
- Online, the press that signs the transaction fetches the blockhash itself; there is no button for it. A transaction this app made or relays, that nothing has signed yet, is moved to a fresh blockhash first, so it gets the whole time a blockhash is accepted. A site's or another device's transaction keeps its blockhash until it expires. Once it has, any transaction on a blockhash is moved and its old signatures are cleared (`BlockhashOnSign` in `actions::sign_screen`). If the node does not answer, a transaction whose blockhash is still valid is signed as it is, and an expired one is not signed. The note after signing says it was moved.
- A transaction a site built carries the site's blockhash. It is moved onto a durable nonce only when it waits on one offline key alone and that key's wallet has one.

The browser request modal shows how long the blockhash has left. The Sign screen keeps the same clock without showing it: its steps say what comes next, and mark the step an expired blockhash holds back. When this app chose the blockhash (Build, rebuild, refresh), the countdown is exact from `lastValidBlockHeight`. A site's blockhash gets an estimated countdown from when the request arrived (150 blocks at about 200 ms each); Review hands the modal's estimate to the Sign screen. Both poll the node, about every 10 seconds for the height and every 5 for `isBlockhashValid`, in one shared loop (`ui::clock`). Expiry is only what the node says: the hash is no longer valid, or, for an exact countdown, the height is past `lastValidBlockHeight`; an estimate running out on wall time alone shows 0:00 without disabling anything (`wallet_core::read_clock`). Once it has expired, Submit is disabled, and so is signing the transaction offline. Online, Sign moves it as above. With nothing left on this device to sign, **Rebuild on a fresh blockhash** moves it, and the signatures have to be made again. One that was sent and landed, or may have, is not offered that: made again, it could do the same thing twice.

## The pipeline

Every flow ends on the Sign screen. Other screens and the browser modal hand a transaction in through `Session::open_in_sign`, and the Sign screen's inbox takes pasted or scanned objects.

The screen holds one transaction, and much of what it does waits on the node, during which another can take its place. So each task notes `SignForm::generation` when it starts, and does nothing to the screen afterwards if it has changed. One a button starts is a `Job` (`app_ui_kit::actions::job`), which also holds the button's busy flag, so a second press does nothing, and knows the bytes and the network it was started for. Signing and sending go on when the screen is left, and hold `SignForm::signing`, so the button is still busy on the way back and no signature is taken in from another device meanwhile. A signature made for a transaction no longer on screen is not used, and no site is told about it, since the request answered is always the one on screen. A request that loses a signature this way stays waiting. Changing network keeps the transaction and forgets what the chain said of it (`SignForm::leave_network`); a task that asked the old node goes by `SignForm::asked` and drops its answer.

```mermaid
flowchart TD
  subgraph Sources
    B[Build]
    W["Wallets<br/>(create multisig, create nonce)"]
    St[Stake]
    Pr[Proposals]
    In["Inbox<br/>(paste or scan)"]
    Br["Browser request modal"]
  end
  B & W & St & Pr & Br -->|open_in_sign| D
  In -->|accept| D
  D["Decode v1 and explain with stored IDLs"] --> R{"Names a keyless<br/>wallet as signer?"}
  R -->|"yes, from another screen"| RB["Rebuild on arrival<br/>(needs connection)"] --> D
  R -->|"yes, from the browser, paste or scan"| RU["Rebuild when the user asks<br/>(needs connection)"] --> D
  R -->|no| Sim["Simulate<br/>(online only)"]
  Sim --> Sig["Sign: authorizations on one press,<br/>simulate again, then the transaction"]
  Sig --> C{"Every signer<br/>Signed?"}
  C -->|no| Sh["Share the transaction by QR or text,<br/>add returned signatures in the inbox"]
  Sh --> C
  C -->|yes, browser request| Ret["Return to the site"]
  C -->|yes, otherwise| Sub["Submit<br/>(online only)"]
```

Review and Sign also has **Edit on Build**, which reads the transaction back into Build's blocks (`wallet_core::edit`): an instruction a stored IDL reads becomes that IDL's form, filled in, any other its program, accounts and hex data, and a Squads stored transaction, a Vector `Passthrough` or a programmatic `Execute` opens to the blocks it carries. Compiling there makes a new transaction, which is signed again.

#### What moves between devices

What moves between devices is a QRS1 payload (`qr-protocol`): one to 64 typed objects, written with wincode. A transaction and its context note travel as one payload from Share, or each on its own. Share opens on its Everything tab, which sends the transaction, its note and every signature together. Its Signatures tab opens on the signatures made by keys on this device, in one payload, and also offers every signature in one payload or each on its own. In a payload of several, the receiver passes over a signature the transaction on screen already holds:

| Object | Carries | Used for |
| --- | --- | --- |
| Transaction (kind 1) | The full v1 wire (`0x81`, at most 4,096 bytes) or v2 wire (`0x82`, at most 8,192 bytes), with every signature it has so far | Handing the transaction to a device that signs |
| Signature (kind 2) | What it signs, then the signer and the signature: the transaction (a pubkey and 64 bytes: an Ed25519 signer's, of a v2 transaction too), a programmatic signer's authorization (the authority and 64 bytes), a Vector account authorization (the account, the nonce it was signed at, and a signature as long as the account's scheme makes it), or a v2 transaction's typed entry (`TypedTransaction`, tag 3: the scheme byte, bump, public key and signature, 3,734 bytes for ML-DSA-44, and no address) | Bringing one signature back. The receiver puts it where it says it belongs, and verifies it there before writing it in. A typed entry's address is derived from its bump and key (`insert_typed_entry`); it must be a required signer of the transaction on screen, the signature must verify for that address over the message, and the entry laid out there must be of the same scheme, bump and key, or each is refused with a sentence that says which |
| Context note (kind 3) | The message hash, the checksum of each IDL used to read it, and for each Vector account that authorizes, its nonce and leaf floor. Every Vector signer of the transaction needs every signer's nonce. The scheme is not in the note: it is the verifier of the account's `Verify` | Letting the other device compare IDLs, and sign for a Vector account. It is never signed. For a Vector transaction the note is required on Share. A transaction that names another verifier for an account than its wallet's scheme on the receiving device, or than a rebuild read, is refused with its note |
| Public key (kind 4) | A scheme's verifier program and a key | Handing over an account's next public key; Sign stores it on the matching Vector wallet. The app makes none since Winternitz wallets were removed (2026-12-14): XMSS uses a key rotation (kind 6) instead |
| Key rotation (kind 6) | An account, its scheme's verifier, the next public key, and a signature of the rotation at each nonce the account may be at | Sending a rotation the airgap device signed. Sign builds the transaction around the signature made at the account's nonce. See [Rotating an XMSS key](#rotating-an-xmss-key) |
| Account state (kind 7) | An account, its scheme's verifier, its nonce, its leaf floor and the key it holds | Telling the key device what the chain says, when it has to rotate without a transaction from here: a restored wallet, or one whose nonce it has not seen. See [Recovery phrases (XMSS)](#recovery-phrases-xmss) |
| Move proof (kind 9) | An account, the nonce a move to its next key left, and the SHA-256 of the XMSS signature of the transaction that made the move | Sent beside an account state when the account moved and its key has not signed since, so the key device can tell whether the move was its own ([Whose move landed](#whose-move-landed)). Between builds before and after it, two cases. A key device on a build before it, shown the state with the proof, refuses the whole payload, state included, as an unknown kind, and installs the next key from the nonce in the next context note, as builds before it do. A key device on this build, shown a state from an online device on a build before it, gets no proof: it takes the next key as a restored copy, and says to update Airlock on the online device, then scan its account state again |
| Wallet keys (kind 5) | 1 to 32 entries, each with its label: the address of a key, a Vector account's verifier and key, a programmatic signer's authority, or a Squads multisig account with its program and vault number. More keys than fit in one object are split into several | Adding wallets whose keys stay on another device. See [Moving wallets between devices](#moving-wallets-between-devices) |

A payload is at most 32 KiB, which is 43 codes. Each frame names its transfer by the first 8 bytes of the payload's SHA-256, which the receiver checks once every frame is in, beside a CRC32; a frame that claims a place already filled with other bytes starts the transfer over. That catches a code of another transfer or a misread one, not a forged payload: the device that signs decides from its own reading. Every frame carries the same 768-byte chunk, the last one padded with zeros, so every code is QR version 23 whatever it carries. As text, a payload is JSON: one object, or an array of several, each with a `"type"`. Addresses and Ed25519 signatures are base58, SHA-256 digests and nonces are hex, and other bytes (a wire, a long key or signature, account data) are base64:

```json
{
  "type": "signature",
  "signs": "transaction",
  "pubkey": "<base58>",
  "signature": "<base58>"
}
```

The Transaction tab's text is the wire alone in base64, as other tools read one. Paste takes JSON, or a transaction alone in base64 or base58, legacy, v0, v1 or v2. Both devices of a pair run the same build.

A v2 transaction takes more codes: at the 768-byte chunk, an unsigned 6,543-byte one (a send its ML-DSA-44 key pays to its own Vector wallet) is 9 codes, a full 8,192-byte one 11, and an ML-DSA-44 signature on its own 5. Nothing about it bumped the payload's version (still 3) or the vault's format (still 5). A build from before refuses, whole, a payload that holds a v2 wire (its check takes `0x81` and 4,096 bytes only) or a typed entry (a tag it does not know), with its sentence that the payload is not a transaction, a signature, and so on; nothing in such a payload is read as something else, and everything it read before reads as before. Its paste box refuses a v2 wire as no transaction it reads. An account's keys (kind 8) carry nothing new for the typed signer, so a build from before reads them exactly as it did.

## Device roles

The same binary plays every role. Settings decides which.

- **Online.** Reads the chain, rebuilds, simulates, submits, and answers the browser bridge.
- **Offline (airgap).** Opens no connection of its own, and only the device having no network makes that certain. It decodes and explains the transaction with its own IDLs, those of the network chosen in Settings → **Read transactions for** (mainnet until one is chosen; Review and Sign names it), signs with its own keys, and exports signatures. It cannot rebuild, simulate or submit, and it has no browser bridge.

An offline wallet record on the online device holds only the pubkey. The secret lives in the vault of the offline device, as a hot wallet there.

## Flows that start in the app

### Hot wallet

```mermaid
sequenceDiagram
  actor U as User
  participant A as Online app
  participant N as RPC node
  U->>A: Build, Stake or Wallets
  A->>N: latest blockhash
  A->>A: open_in_sign
  A->>N: simulate
  U->>A: Sign transaction and submit
  A->>N: sendTransaction
```

Everything happens on one device. Sign is enabled once a local key has something to sign and, online, the simulation of what is on screen has answered. The press that signs the transaction and leaves every signer Signed submits it straight away (`wallet_flows::offer::submits_on_sign`). A site's transaction is never submitted by that press: it goes back to the site, which sends it, or this app sends it when the site asked for that. Submit stays for a transaction completed some other way, such as a signature added from another device, and for sending again after a failure.

### Offline wallet

The online device prepares and submits. The offline device reviews and signs.

```mermaid
sequenceDiagram
  actor U as User
  participant A as Online app
  participant O as Offline app (airgap)
  participant N as RPC node
  U->>A: Build for the offline wallet<br/>(durable nonce recommended)
  A->>N: blockhash or nonce, simulate
  opt A hot wallet is set as fee payer
    U->>A: Sign (fee payer)
  end
  A-->>O: Transaction QR (and optionally a context note)
  O->>O: decode, explain, compare IDL checksums
  U->>O: Sign
  O-->>A: Signature QR
  A->>A: verify and insert the signature
  U->>A: Submit
  A->>N: sendTransaction
```

- The offline device decides on its own reading of the transaction. The context note only says which IDLs the online device used, and what a node said is stored behind what the transaction approves. See [What a transaction does not hold](#what-a-transaction-does-not-hold).
- Transaction signatures can be added in any order, so the fee payer may sign before or after the offline key.
- With a recent blockhash, the whole round trip has to fit in about 30 seconds. Use a durable nonce for anything slower.
- Approving a Squads proposal for an offline member, the online device can add what the proposal holds to the approval, so the offline device reads it from the transaction. That approval cannot live on a durable nonce. See [Adding what the proposal holds](#adding-what-the-proposal-holds).

#### Two paths that do not expire

An offline wallet's Settings, the wheel on its card, offers two paths, side by side:

- **Programmatic signer.** **Set up** adds the signer whose authority is this key. It is a wallet of its own, at another address (a PDA). What targets that address is rebuilt into an authorization the key signs, ordered by the signer's nonce. See [Programmatic signer](#programmatic-signer).
- **Durable nonce.** **Create nonce account** opens a transaction that creates a system nonce account at an address derived from the fee payer (`airlock-dn:` and the first 16 characters of the key), paid by the fee payer, with the offline key as its authority, so only that key can advance it. A transaction from the key's own address is then compiled on it: `AdvanceNonce` first, the nonce's value as its lifetime, no expiry. A nonce account belongs to the network it was made on: the wallet records that network (`nonce_network`, a public cluster's name or a custom RPC's URL without credentials) and uses the nonce there only. On another network the wallet's Settings and Send say where its nonce is, what it signs goes out on a recent blockhash, and **Create nonce account** makes one for the network in use. The address comes from the fee payer and the key, so it is often the same on every network: when this key's account is already on the network in use, it is used from then on and nothing is created. A record from before networks were recorded keeps its nonce, used wherever the chain has it; its Settings read the chain and say when it is not on the network in use. This path is deprecated once the programmatic signer or Vector is on mainnet.

Neither is a default. The wallet the app acts as is picked in the top bar, where the key and its programmatic signer are separate entries: pick the signer to act through it, or the key to act as itself, on its durable nonce when it has one and on a fresh blockhash when it has not. A wallet's record still carries the default path an earlier version set (`default_path`, `wallet_core::acting_wallet`), which only steered the **Use** button a row had; nothing reads it now.

The nonce holds one value at a time. Two transactions made on it are both valid until one lands; the other is then void. Nothing tracks a transaction that was prepared but not sent, so the wallet's Settings and the Sign screen say this instead.

#### What a transaction does not hold

Approving a Squads proposal, running one, and voting on a Realms proposal sign the address of something stored on chain. What it would do is in another account, so nothing in the signed bytes says what it is, and a device with no network cannot go and look (`wallet_core::review::blind`). Anything the same list of instructions stores and opens is not one of these: the transaction then holds what it approves. That needs what is stored to be read there: a stored transaction that reads accounts from lookup tables does not show what it runs, so its approval is one of these. Only these programs are known. Another program can keep what it approves elsewhere too.

- The request modal and the Sign screen say so, and the modal does not offer Sign for it.
- Online, the Sign screen asks the node what the proposal holds and shows it under **Proposal contents**, with no line saying where it came from. Sign waits for the answer.
- The online device passes that on in the context note, as the raw account. The offline device checks that the account fits the proposal being approved and shows it as what the other device says. It cannot check that this is what the chain holds, since anything can be written for an address, so it never takes the place of the checkbox below.
- When no node has said what it holds, which is always so on a device with no network, Sign waits until the user ticks that they have checked what it does somewhere they trust. That is for one message, and a new note unticks it.
- A change to the multisig itself (a v4 config transaction, a smart account settings transaction) is read like a vault transaction, for an approval and for its execution (`stored_content_in`), and shown in the same words as in the Proposals modal. The node also returns the multisig's own account beside it, and the context note carries it as raw bytes like any other, so what the multisig would be after the change and the warnings about it show on the offline device too, as what the other device says. An older version reads neither and shows nothing for it, as before; the note's format did not change.
- What is stored for a batch or a Realms proposal is not read. Those get the warning and the checkbox with nothing to show.

A Squads v4 vote, or the execution of a v4 proposal, is not one of these when a Squads clear signing check pins it (`checked_in` in `wallet_core::review::checked`). A check carries every instruction the proposal stores, with each account's flags and the data byte for byte, and whenever it runs it compares them with the stored transaction and aborts the whole transaction unless the proposal holds exactly that. It comes in two forms with the same content: `verifyProposal`, for a member that signs the transaction with its own key, and `verifyProposalCpi`, for a member that signs through a program (a programmatic signer, or a Vector account or its system PDA), which runs inside what that program runs and which the member signs too. So if a transaction lands with the check in it, the proposal holds what the check carries, whatever else the transaction does. What the vote says yes to is then in the signed bytes, and the device reads it from them alone, with no node, no context note and no IDL for the check: review opens it like a stored transaction (`InnerKind::SquadsCheck`), and each instruction inside reads with its own IDL and its own risks. A vote is pinned when the check runs when the vote does, and the check cannot be taken out of what the vote's member signs:

- **Where the check runs.** It is one of the transaction's own instructions, or it is carried in one that runs what it carries now: a programmatic signer's `Execute`, or a Vector `Passthrough`. A list that is only stored (a Squads vault transaction, a transaction added to a Realms proposal, the instructions inside a check) runs some other time: a check or a vote in it pins nothing and is pinned by nothing.
- **What the member signs.** A key that signs the transaction signs every byte of it, so any check that runs counts. A Vector wallet's key signs a message of every instruction of the transaction, each one's program, accounts with their flags, and data, as the instructions sysvar holds them, but for the digest and the signature of the signers' `Verify`s (`wallet_core::vector::advance_message`), so for a vote in its `Passthrough` any check that runs counts too. A programmatic signer's authority signs only the message its `Execute` carries. Whoever sends the transaction could drop a check beside the `Execute` after the authority signed, so for a vote inside a `Execute` only a check inside that same `Execute` counts.
- **Which check.** It reads to its last byte and expects an approval, by the vote's member, on the vote's multisig, which is v4. The vote's proposal and the check's are the proposal derived from the multisig and the check's number, and the check's transaction is the one derived for that number. Every check of the proposal in the transaction carries the same, or none of them counts: they cannot all hold. A `vaultTransactionExecute` on the derived proposal and transaction is pinned the same way, by any approving check of the proposal in its list that its member's signature covers.
- **A pairing the program can run.** On top of the two rules above, a check pins only a vote it can ever run beside. A `verifyProposal` looks among the transaction's own instructions, so it pins a vote there, and only when it is one of them itself. A `verifyProposalCpi` runs only in what a top-level `Execute` of a programmatic signer runs, or in a top-level `Passthrough` that is the transaction's only Vector instruction besides `Advance`s, and only when its member account is its member and an address that carrier signs as. It pins a vote in that same list. So a `verifyProposal` beside a Vector vote or inside a carrier, and a `verifyProposalCpi` at the top or for a vote in another list, pin nothing.

Each vote is judged on its own: one transaction can hold votes that are pinned and votes that stay blind, and those keep the node's reading, the context note and the checkbox above. Nothing else in the transaction unpins a vote, apart from a second Vector `Passthrough` beside one that holds a check by CPI. A nonce advance, another member's vote, a payment: each is a row of its own, read like any instruction. That is sound because the device reads everything it signs, and the chain does the content diff whatever else the transaction holds. Whether the deployed program takes the transaction does not change what it means if it lands, and one it refuses does not land, so beyond where each form runs the reader never asks what the program takes; only the offer below does.

It covers v4 votes on vault transactions and their execution only: not smart accounts, not config changes or batches, not Realms. The deployed program's `verifyProposal` refuses any account that is not a v4 vault transaction (`notAVaultTransaction`), so a change to the multisig cannot be carried; its `assertAccountHash` could pin a change's account by hash, which this app does not build. The program id is known on every network. Where no program is at that address the transaction cannot land, so knowing it there vouches for nothing; the IDL for the check's own row ships for devnet only, and elsewhere that row reads raw while what it carries still opens.

- The Sign screen shows a card, **What the proposal holds**, with a paragraph for each proposal: who approves it (each member, when several do), whether this transaction executes it too, and where the instructions are shown, "under instruction 1 inside instruction 2" when the check is carried inside a programmatic signer's `Execute`. There is no checkbox for what it pins, and Sign is not held back for it. The check holds when the vote is cast: what the proposal runs is what is shown, but accounts it uses can still change before it runs, and the card says so unless the same transaction executes it.
- A loader-v3 `Upgrade` among those instructions names its buffer, not what the buffer holds. When a `verifyBufferHash` for that buffer runs where every pinned member's signature covers it, the card shows the hash in full with a copy button, the value `solana-verify get-buffer-hash` prints, and the vote lands only if the buffer holds that build. Otherwise the card warns that the buffer's contents are not checked.
- It is still a vote, so it counts among what hands over control, and the request modal leaves it to Review and Sign. No warning strip says so: the check's row says what it pins.

##### Adding what the proposal holds

The online device can add those instructions to votes that have none, so the device that signs reads what it approves. Review and Sign offers it, as a callout above **Proposal contents**, only when all of these hold (`check_offer` in `wallet_flows::offer`, its facts gathered in `app_ui_sign`'s `checks_on_screen`):

- The app is online, and the clear signing program runs on the cluster in use: a network its IDL ships for (devnet), or a local cluster whose catalog holds an IDL for it (`wallet_core::squads::clear_signing_on`). Airlock Offline shows nothing new.
- The transaction is v1, and it is votes on one v4 proposal, with at most its execution and a leading `AdvanceNonceAccount` beside them, nothing else. A vote may run through a programmatic signer's `Execute` or a Vector `Passthrough` that signs as its member (`ApprovalShape::Open` in `wallet_core::review::checked`); one inside a carrier that does not sign as its member, or beside a Vector `Advance` outside any `Passthrough`, gets nothing, since no check could reach it. When checks pin every vote already, nothing is offered. Nothing has to be rebuilt for a wallet without a key first: a site's transaction that names one is rebuilt on the user's press before anything is offered.
- The node returned the vault transaction the proposal stores, the one **Proposal contents** shows.
- A vote's signature is not made yet and has to come from off this device: another device, or a hardware wallet (`SignerState::Missing` or `Device` on a member's line, or on the authority's line of a member that votes through one). When every member is a hot key here, this device reads the proposal from its node already, and nothing is offered.
- The deployed clear signing program takes the shape (`ClearSigningAccepts::DEPLOYED` in `wallet_core::squads`). Today that is one member's vote, on a recent blockhash, with nothing else beside it, signed by the member's own key, through a programmatic signer, or through a Vector account.

The offer says that the device that signs cannot see what the proposal runs, that the instructions carry what it holds (and the hash of each upgrade's buffer), that the chain checks them before the vote counts, and that this changes the transaction and costs more compute, and when signatures were made over it already, that they have to be made again. Declining is doing nothing: the votes stay blind, with the node's reading, the context note and the checkbox on the other device, and Sign is never held back by the offer.

**Add what the proposal holds** rebuilds it (`wallet_flows::proposal_checks`):

1. It reads the transaction as it was first written (`wallet_core::plain_approval`): what a programmatic signer's `Execute` or a Vector `Passthrough` carries is opened in its place, as Build's editor opens a carrier, and the Vector `Advance` and its `Verify`s, compute budget and any checks already there are left out. A leading `AdvanceNonceAccount` is kept.
2. It reads the proposal and its vault transaction from the node again, as `squads::read_stored` does: both owned by the Squads program, the proposal derived from the multisig and its own number, the transaction derived from that number. What the node holds has to be what the screen showed, or nothing is added. A stored message that reads lookup tables, a config change or a batch is refused, and Review and Sign does not offer it for one.
3. A check is built for each voting member from the stored account, expanded as the program compares it: each instruction's program, its accounts with signer and writable flags as Squads' header gives them, and its data byte for byte, with the vault index and the number of ephemeral signers the account holds (`checks_for`, `ProposalCheck::approving`). A member whose vote ran in a `Execute` or a `Passthrough` gets a `verifyProposalCpi`, with the member as a signer after the instructions sysvar; any other a `verifyProposal`.
4. For each loader-v3 `Upgrade` among those instructions, each buffer once, it reads the buffer, which has to be a buffer of the upgradeable loader, hashes it away from the window (`CheckPlan::hash`) and adds a `verifyBufferHash`. A buffer that is missing or is not one refuses the rebuild: the proposal could not run as it stands either.
5. The new list is `[AdvanceNonceAccount?, verifyBufferHash*, a check per member, the votes and the execution as they were]` (`place_checks`), with the same votes, memo and all, the same fee payer and priority fee. On a recent blockhash it moves to a fresh one; on a durable nonce it stays on it, the advance first. It is probed at the highest compute limit, and both limits are set from what that used plus 10%, as a rebuild for a keyless wallet does. A buffer costs about 0.5 compute units a byte to hash and counts toward the loaded accounts. A probe the node says fails refuses the rebuild with the node's reason, and one that does not fit in a transaction refuses it with the size.
6. When a member votes through a wallet without a key, the list is rebuilt for that wallet again, as Sign rebuilt it when it arrived (`wallet_flows::adapt::rebuild`, from the plan `plan_adaptation` makes for it). The buffer hashes and the check by CPI go in with the vote (`moves_into_authorization`): a programmatic signer's transaction becomes `Execute{[ConsumeNonce, verifyBufferHash*, verifyProposalCpi, proposalApprove]}`, the member's address a signer of the authorization message, and a Vector account's becomes `[Verify, Advance, Passthrough{[verifyBufferHash*, verifyProposalCpi, proposalApprove]}]`, the account's key signing the message of those final instructions. Compute budget stays in the transaction's own limits, never inside the `Execute` or the `Passthrough`. The `Execute` or the `Advance` makes the transaction larger (an approval of a one-payment proposal through a programmatic signer takes about 800 bytes), and one that no longer fits is refused with the size. The press is the user's, so a site's transaction is only rebuilt when asked, as always.
7. What was built has to read with every vote and the execution pinned, by the rules above, and a hash for every upgrade, or nothing is shown.

It replaces the transaction on screen as a rebuild does, logged as `transformed` with `transform=squads_checks`. The screen then shows **What the proposal holds**, the offer is gone, and a note says what was added. Signatures made before are void. The steps do not change: the offer is not a step. A site's request takes it the same way, and the site gets back what was reviewed, as with any other change on this screen.

When the votes would be offered this but for what the deployed program does not take, **Proposal contents** says why in one line instead: the transaction lives on a durable nonce, it executes the proposal too, or several members vote in it. Anything else gets nothing.

What the deployed program takes is written in one place, `ClearSigningAccepts` in `wallet_core::squads` (`clear_sign.rs`), which only the offer and the builder read. It takes a check in three shapes, one vote in each: `[verifyBufferHash*, verifyProposal, proposalApprove]` and compute budget at the top of the transaction, for a member's own key; that list with `verifyProposalCpi` as the whole of what a top-level `Execute` runs after its `ConsumeNonce`, for a programmatic signer; and the same as the whole of a top-level `Passthrough` beside the `Advance` and no other Vector instruction, for a Vector account or its system PDA. The builder also makes the shapes it refuses, and its tests run with all of them allowed; a flow test for each against the real programs stays ignored, saying why the program refuses it. What the app assumes of a program that would take several votes sits beside it: several members each get a check of their own with the same content (`checks_for`, the one place that knows it). Not supported:

- No durable nonce: the program refuses a System instruction beside a top-level check, and a wallet without a key takes no durable nonce. The round trip to the other device has to fit a blockhash's lifetime, about 30 seconds.
- No combined approval of several members, and no approve and execute in one transaction: each check expects one member's vote and nothing else of Squads, at the top or in a `Execute` or `Passthrough`.
- No vote of a Vector account itself, rather than its system PDA, can be built here: the app's Vector wallets sign as the system PDA. A transaction that carries one with its check reads as pinned.
- No stored message that reads lookup tables, though the check takes the tables after its own accounts: this app reads such a proposal, but does not build a check for one yet.
- Devnet only, until the program is on mainnet.

### Hardware wallet

Hardware wallets are offered while **Pre-release hardware wallets** is on in Settings. Ledger's Solana app reads v1 from 1.18 and Trezor from its next firmware, both pre-release builds so far. Keystone reads it from 3.0.6, but Airlock's support for it has not been checked on a device yet.

**Adding.** Add wallet → Hardware reads a Ledger's or a Trezor's keys for a path scheme, ten at a time, and stores the ticked ones with their paths. **Check on device**, and **Show on device** on the row, show the address on the device to compare with the screen. A Keystone's accounts come from its `crypto-multi-accounts` export (Connect Software Wallet, Solflare), scanned with the camera; its master fingerprint goes on the record. Its Show on device says to open the account's Receive screen.

**Signing.** On Sign, the vault's keys sign first. Then each key on a device that has not signed is asked in turn, fee payer first, in the device dialog:

- A Ledger: connect and unlock it, open the Solana app (Airlock asks the Ledger to open it), check that the key at the path is this wallet's, confirm on the device. The dialog shows the hash a Ledger shows when it signs blind.
- A Trezor: the same over a session that answers each button and the passphrase on the device. Close Trezor Suite first, since it holds the device. A Safe 7 speaks THP, and is refused.
- A Keystone: the dialog shows the `sol-sign-request` codes, the Keystone signs, and the dialog scans the `sol-signature` back. Its request id must match.

The signature is checked against the key and the message before it goes in. A rejection, a locked device, another app holding it or a version below the minimum each stop the press with their own sentence, and nothing the device did not sign is changed. Sign reads **Sign on Ledger** (or Trezor, or Keystone) when only the device signs. A Keystone wallet with a durable nonce takes a site's request as an offline wallet does.

**An authority.** A key on a device can be a programmatic signer's authority. The Authorization press asks the device to sign `relay::authorization_to_sign`, a v1 message with the signer's nonce where a blockhash would be, blind, and the relay transaction is signed on the next press. A hardware wallet's Settings has **Set up** for its programmatic signer, and a durable nonce.

**Messages.** A Ledger or Trezor signs a site's message inside an offchain message, version 1, that names the account (`site_message::device_message`), and the site gets that whole message back as `signedMessage`. They sign only text, and cannot sign in: a site would read the header as the sign-in's text, so the bridge refuses a sign-in for them and the sign-in modal does not list them. A Keystone signs a message, and a sign-in, as a hot key does: the bytes as they are.

**In a browser.** The web build opens a Ledger over WebHID and a Trezor over WebUSB, in Chromium on a secure page. The page sees a device only once the user chose it, from **Choose your Ledger** in the dialog. A Keystone works in any browser with a camera.

### Programmatic signer

Before the first use, the signer needs a nonce account, which the signer program holds: Wallets offers to create it, and that transaction goes through the Sign screen like any other. Rebuilding refuses a signer without one.

A screen builds instructions for the signer's derived address. The Sign screen sees that address as a signer and rebuilds the transaction as soon as it arrives. A transaction from outside the app (a browser request, or pasted or scanned text) keeps the rebuild banner instead and waits for the user to press Rebuild, so a change to something made elsewhere is never silent. Offline, or when the rebuild fails, the banner stays with its button.

```mermaid
sequenceDiagram
  actor U as User
  participant A as Online app (holds the fee payer)
  participant O as Device with the authority key
  participant N as RPC node
  U->>A: Build for the programmatic signer
  A->>A: Review and Sign: rebuilds on arrival
  A->>N: signer nonce, blockhash
  A->>A: wrap into Execute, fee payer = hot wallet
  alt Authority is a hot wallet here
    U->>A: Sign authorization
    A->>N: simulate, fit compute and loaded accounts
    U->>A: Sign transaction
  else Authority is on another device
    A-->>O: Transaction QR
    U->>O: Sign (authorization only)
    O-->>A: Signature QR
    A->>A: insert authorization signature
    A->>N: fresh blockhash (automatic, before the payer signs)
    U->>A: Sign (fee payer)
  end
  A->>N: simulate, then Submit
```

- One program does it, `Ed255nx6SsXdu34c2k3tJV8qcitpg2CHbW1bmPNLpsDm` on devnet. Its `Execute` checks each authority's signature, consumes the nonce and runs the instructions, signing as each authority's derived address.
- The authority signs a v1 message that is never a transaction: its first instruction is the `ConsumeNonce` marker, which names the program, the nonce account and its authority, then come the instructions, and the nonce's value stands where a blockhash would. It names no fee payer, so the authority can sign at any time. The nonce stops the same authorization from running twice.
- The next nonce value follows from the current one and the hash of the message that ran. So the authorizations of a chain signed ahead only become valid one after another, by the program running each.
- The `Execute` carries the message's header and instructions and takes its account keys from its own accounts, so no key is written twice.
- Simulation waits until the authorization is signed.
- The authority needs no funds. Only the fee payer does.

### Squads multisig

A screen builds instructions for the vault address. The Sign screen rebuilds them into a proposal as soon as they arrive.

```mermaid
sequenceDiagram
  actor M1 as Acting member
  participant A as Online app
  participant N as RPC node
  actor M2 as Other members
  M1->>A: Build for the Squads vault
  A->>A: Review and Sign: rebuilds on arrival
  A->>N: multisig: threshold, permissions, next index
  A->>A: create vault transaction and proposal,<br/>approve and execute as far as allowed
  M1->>A: Sign (member, fee payer)
  A->>N: Submit
  opt Threshold above 1, or a time lock
    M2->>A: Proposals screen: Approve
    A->>N: Submit each approval
    M2->>A: Proposals screen: Execute
    A->>N: Submit
  end
```

- The acting member can be a hot wallet, an offline wallet (its signature comes back by QR, as in the offline flow) or a programmatic signer (the proposal is then wrapped in its authorization, as in the programmatic flow).
- When the multisig's row names other wallets that approve together with the acting member, and a proposal still needs more than one approval that they can give, the Proposals screen also offers **Together**: one transaction that approves as each of them and executes. See [Approving together](#approving-together).
- The Proposals screen reads a page of the multisig's transactions by address, and offers Open for votes on a draft, Approve, Execute, or both, Reject, Vote to cancel, and Close accounts, according to the proposal's status, the member's permissions, the threshold and the time lock. Each action compiles a fresh transaction and opens it on the Sign screen, where the same rules about the member's kind apply (`wallet_flows::squads::compile_request`).
- **Executing.** An approved proposal is executed by any member with the execute permission, whoever approved it and whenever: the acting member, or, when it may not execute, another wallet the row names that may and that signs in time (not an offline key; `proposals::executor_instead`). Both programs still execute an approved vault transaction that went stale since; a stale open one can no longer be voted on. While the time lock holds it, the row says for how long, and the screen renders again when it ends. An execution asks for the most heap (256 KiB): both programs build every stored instruction on the heap before running them, and past about fifty the default 32 KiB runs out. Review and Sign fits its compute limit to what the simulation used, as for any transaction this app makes. What the execution would have to list is checked first: more accounts than one transaction holds is refused in those words, since a v1 transaction lists every account itself. An acting member that signs through QR codes executes on its own durable nonce, or else on the row's.
- **Changes to the multisig.** What a proposal stores may be a change to the multisig itself: a v4 config transaction or a smart account settings transaction, a list of actions run in order (`squads::ConfigTransaction`, read from the shipped IDLs). The row lists each action as a sentence ("Add Erin as a member that may vote", "Change the threshold from 2 to 3 out of 4 members", spending limits with amount, period, who may use them and where to), each on a card in the colour of a warning (`squads::change_words`, `MultisigChange`). The cards are the warning: nothing beside them says again what the change does or what the multisig would be after it, since a second telling of the same thing is one more thing to read wrongly. A threshold is said against the members that may vote once the whole change has run. Both programs check the result before keeping it (a member that may propose, one that may vote and one that may execute, a threshold from 1 to the number of voters, no member twice, a time lock of at most three months), and a change that would fail that, removes a non-member, or sets the smart account's archival authority (which the program does not run yet) is said to be refused and never offered for approval or execution; Reject still is. Read, a change is approved, executed, approved and executed, and approved together as for a vault transaction (`configTransactionExecute`, `executeSettingsTransaction`), with the fee payer as the rent payer: it signs anyway, and pays when the multisig account grows for a new member or for a spending limit's account, and gets a removed spending limit's rent back, so a programmatic signer or Vector wallet executes with nothing at its own address. The spending limits a change creates or removes follow the execution's own accounts. Executing a change to the members, threshold or time lock makes every proposal made so far stale; unlike a vault transaction, an approved change that went stale can never be executed (both programs refuse it), and the row offers only the vote to cancel. A smart account change that creates, updates or removes a policy is read by name and fields and can be approved, but this app does not execute it. A multisig with a config or settings authority takes no change by proposal: both programs refuse to store one.
- **Proposing a change.** The multisig's Settings, in the online app, has a section of its own, apart from what this device keeps, that proposes a change to the multisig: a member added with what it may do (propose, vote, execute; all three unless unticked), a member removed, the threshold, and on v4 the rent collector (an address, or none to turn closing off; the smart account program has no such setting, so the field is not there). The fields go in one change, in that order, so a member added and the threshold raised to count it are one proposal: two would make the second stale once the first executes. The form is fields and one button, **Propose**. The multisig is read again as the section opens and again on the press, and the change is vetted on it (`proposals::vet_change`, layer 6's `change_outcome`): what the program would refuse (a threshold above the members that may vote, nobody left that may propose or execute, removing a non-member, adding a member twice), a change that changes nothing, and anything at all on a controlled multisig are not proposed. What cannot be proposed is one sentence, and Propose stays disabled; the form says nothing else about the change, which is read on Review and Sign. A controlled multisig, and an acting member that may not propose (or a programmatic signer without its nonce account), get one sentence and no form. The press builds the transaction and opens it on Review and Sign; nothing is signed in Settings. The transaction takes the shape a payment from the vault takes (`proposals::change_proposal`, over `proposal_shapes` and `keyless_together`): the change is stored as the multisig's next transaction (`configTransactionCreate`, `createSettingsTransaction`) by the acting member, opened for votes, approved by it and by the wallets set to approve together with it as far as they may vote, and executed in the same transaction when that reaches the threshold and there is no time lock. The fee payer pays the rent of the new accounts and the growth. A programmatic signer or Vector wallet is wrapped on Review and Sign as for any transaction it signs; an offline acting member signs on its own durable nonce or the row's, and an offline wallet votes beside it only on the row's nonce, never beside a member without a key. Review and Sign lists the stored change's actions under the instruction that stores it, in the same words as the Proposals modal, and nothing in the transaction is a blind approval, since it holds what it approves. The number is the next one as read when the transaction is built: a proposal that lands first takes it, and this one then fails. An executed change updates the wallet's record as soon as it lands; one only proposed waits in Proposals. Smart account changes are not run at once through `executeSettingsTransactionSync`: they are stored and executed like v4's. The time lock and spending limits are not offered.
- **Lookup tables.** A stored transaction may read accounts from address lookup tables, as other apps store swaps. The page reads every table its transactions name in one more request (`proposals::page_tables`), and such a transaction then reads, and is approved and executed, like any other; the execution lists the tables, then the message's own accounts, then each table's writable and read-only addresses, as both programs read them. A table's entries never change once written, and its address cannot be used again once closed, so what is read is what runs. A table that is gone, or that holds fewer entries than the message names, leaves the transaction unread, with nothing offered but Reject (`squads::TableProblem`); a deactivated one is still read and executed. A transaction that was read says nothing of its tables: what it runs is on the screen, and how its accounts were named is not something a member decides on. Review and Sign reads the tables with the transaction (`squads::read_stored`), and a context note carries them.
- **Simulating.** A vault transaction that can still run (a draft or open proposal that is not stale, or an approved one, stale or not) has a quiet **Simulate** button under its instructions. Simulating the Squads transaction around a proposal says nothing of what it runs, so the stored instructions are put in a transaction of their own (`squads::VaultRun`): the vault, the transaction's ephemeral signers and any other signer of the stored message in its signer section, as the stored instructions mark them, and the wallet that pays the row's fees in front of them (the vault itself when there is none). The node simulates it with signature verification off, as this app always asks, and so takes the vault, a program-derived address, as having signed, as the Squads program would sign for it. The answer is shown as Review and Sign shows a simulation (the kit's `SimulationStrip`), with every balance it changes listed; the fee payer's fee is taken out of that, since the real execution does not charge it. It asks for the most compute and heap a transaction may have, as this app's executions do, and leaves out a compute budget instruction stored among the others, which does nothing run inside the program. It is a v1 transaction when it fits (4,096 bytes, 64 accounts, 12 signatures), else a v0 transaction reading the stored transaction's own lookup tables; one that fits neither says it is too large to simulate. What still differs from the execution: the instructions run one call shallower, outside the Squads program, which only a program that checks its call depth or reads the instructions sysvar can tell; the fee payer is another account; the Squads program's own compute is not counted; and the chain may change before it is executed. Review and Sign does the same for a transaction that stores a vault transaction (`vaultTransactionCreate`, `createTransaction` with a transaction payload) and does not execute it in the same transaction, wherever it is wrapped for a member without a key (`stored_for_later`): a second result headed "What the proposal would do", after the transaction's own, simulated whenever that one is, with the transaction's fee payer paying. Not covered: a change to the multisig (actions, not instructions), a transaction stored through a buffer, a batch, a creation whose stored message reads lookup tables, a transaction storing more than one, and the offline app, which never connects.
- **Ephemeral signers.** Addresses the program derives for a stored transaction and signs as (`Squad::ephemeral_signer`) are listed as not signing in its execution, like the vault. Any other signer of the stored message has to sign the execution, and the row says so.
- **Rejecting.** Beside Approve, an open proposal that is not stale offers **Reject** to an acting member that may vote and has not rejected it yet (`proposals::member_choices`). Both programs read only the proposal for a rejection, so it is offered for what the app cannot read too, and for a proposal whose stored transaction is gone: saying no needs no reading. A member that approved may reject, which takes its approval back, and a member that rejected may still approve. The button's tooltip says what the rejection does: that it takes back the member's approval, how many more reject the proposal, or that it is the last one needed and rejects it for good, after which nothing can approve or execute it and its transaction would have to be proposed again. Reject is a danger-outlined secondary button beside the primary, and, like the others, only opens a transaction in Review and Sign, where it reads as its IDL words it ("rejects proposal ..."), never as a blind approval. It goes through the same routes as an approval: an offline member alone on its durable nonce, a programmatic signer inside its authorization, a Vector wallet inside its `Passthrough`. No clear signing check is added to a rejection. Rejecting as several members at once is not offered: each member rejects on its own.
- **Drafts.** A draft is a proposal no one can vote on yet. Both programs let any member with the initiate permission open it for votes (`proposalActivate`, `activateProposal`), not only the member that made it, while it is not stale; the row offers **Open for votes** to such a member, and tells any other who can. Opening a draft approves nothing, so it needs no reading and is offered whatever the draft holds. Neither program rejects or cancels a draft, so its row offers neither. A draft goes stale when the multisig's members, threshold or time lock change, and a stale draft can no longer be opened. The app makes no drafts of its own: what it proposes is open for votes at once.
- **Cancelling.** Beside Execute, an approved proposal offers **Vote to cancel** to an acting member that may vote and has not voted to cancel it yet (`proposals::available_cancel`): a member that approved it may, the proposal may be stale, and its time lock may still be holding Execute, which is what the lock leaves time for. Both programs read only the proposal for it, so it needs no reading. It is cancelled for good once the cancel votes of current members reach the threshold (the programs drop a former member's vote before counting), and then nothing can execute it. The button's tooltip says how many more votes cancel it, or that this one does. On v4 the vote is `proposalCancelV2` and on the smart account `cancelProposal`, each with the system program: when the multisig has more members than when the proposal was made, the vote grows the proposal account to fit every member's vote, and the member that casts it pays the rent of the growth from its own address (a programmatic signer's or Vector wallet's address must then hold that much). Like Reject, it is a danger-outlined secondary button, reads on Review and Sign as its IDL words it ("votes to cancel proposal ..."), is never a blind approval, gets no clear signing check, and goes through the same routes as an approval.
- **Closing.** A proposal's two accounts, its stored transaction and the proposal itself, hold rent, and both programs close them together to return it (`proposals::available_close`): executed, rejected and cancelled proposals always; a draft, an open proposal and a stored transaction that was never opened once a change to the multisig made them stale; an approved change to the multisig once stale, since it can then never be executed; an approved vault transaction never, since it can still be executed, stale or not. On v4 the rent of both goes to the multisig's rent collector (`vaultTransactionAccountsClose`, `configTransactionAccountsClose`), and a multisig without one cannot have its accounts closed (`RentReclamationDisabled`); setting one is a change its members can propose. The smart account program keeps no such setting and returns each account's rent to whoever paid it, as the account records (`closeTransaction`, `closeSettingsTransaction`). No member signs a close: whoever pays the fee may send it, so the app builds it with the fee payer alone, whatever kind of wallet the acting member is, and nothing is rebuilt for a member without a key. The row offers **Close accounts**, a quiet secondary button; where the rent goes is read on Review and Sign. A row that cannot be closed says nothing about closing, except a finished one of a v4 multisig without a rent collector: its button is there, disabled, with a tooltip that says to set a rent collector (`NoClose::worth_saying`); the other reasons stay in the code and its tests. When two or more of the proposals read so far can be closed, the modal's header has one button with a count that closes them in one transaction, up to `CLOSES_PER_TRANSACTION` (20) at a time, newest first. Closing removes the record of what was proposed and who voted from the chain; the screen does not say so. A batch is not closed: the programs close its stored transactions one by one first. On Review and Sign a close reads as its IDL words it ("Close proposal ... of multisig ... and its stored transaction, returning their rent to ..."), never as an approval or a vote. Once closed, a number reads as closed, and a run of closed numbers as one line; Older still goes further back.
- An open proposal lists who approved, who rejected, who voted to cancel and which members that may vote have yet to. Both programs count the same way: approvals against the threshold; rejections against the cutoff, the members that may vote less the threshold plus one, at which the threshold can no longer be reached; cancel votes of current members against the threshold. A member's approval and rejection take each other back. The counting is `proposals::vote_counts` and `proposals::standing`.
- Threshold, permissions and the next number are read from the chain, not taken from the wallet record.
- An approval waiting on a member's key on another device or a hardware wallet can carry what the proposal holds, on devnet, when Review and Sign is asked to add it, whether the member is that key, a programmatic signer it is the authority of, or a Vector account it controls. See [Adding what the proposal holds](#adding-what-the-proposal-holds).

#### Approving together

A device often holds wallets for several members of one multisig. Voting as each in a transaction of its own takes one trip through Sign per member, and with keys on other devices one QR round trip each, every one against its own blockhash. Together does it in one.

```mermaid
sequenceDiagram
  participant Live as Online app (holds the fee payer)
  participant Off1 as Device with authority 1
  participant Off2 as Device with authority 2
  participant N as RPC node
  Live->>Live: Proposals: Together. Compile approve, approve, execute
  Live->>N: signer nonce, blockhash
  Live->>Live: Sign: rebuild into one Execute with room for both signatures
  Live-->>Off1: Transaction QR
  Live-->>Off2: The same transaction QR
  Off1-->>Live: Authorization signature QR
  Off2-->>Live: Authorization signature QR
  Live->>Live: Insert programmatic authorities first, then Vector
  Live->>N: fresh blockhash (automatic, before the payer signs)
  Live->>Live: Sign (fee payer)
  Live->>N: simulate, then Submit
```

- Who votes is the row's choice, in its order: the acting member, then the wallets ticked under "Approves together with". `wallet_core::proposals::combined_approval` takes the first of them that may vote and have not, as many as the proposal still needs and no more, because the program refuses a vote past the threshold. The executor is the first voter that may execute, or else another chosen member that may.
- It is offered only when the proposal is open for votes, the stored transaction can be read here, there is no time lock and more than one approval is missing. With one missing, Approve and execute already does it.
- A member takes part when its signature cannot stall the transaction. A hot key always does. A programmatic signer always does: its authority signs an authorization with no blockhash, and the fee payer moves the transaction to a fresh one at the end. A Vector member does the same: its key signs a message that does not cover the blockhash. An offline wallet signs the transaction itself, so it takes part only when the row names a durable nonce. The transaction then advances that nonce and stays valid until it does. Without one, the offline wallet is passed over and votes through Separate.
- Programmatic and Vector members may share one transaction: the programmatic authorities sign first (the Vector message covers those signatures), then the Vector keys. Inserting a programmatic signature clears any Vector signature already written, and when every Vector signer's nonce is known the `Verify`s are made to name the new message.
- An offline wallet and a programmatic or Vector member never share one, because the rebuild refuses a transaction on a durable nonce.
- The durable nonce's authority has to be the fee payer or one of the plain keys that vote. That is checked against the chain when the transaction is compiled (`wallet_flows::compile::compile_on_nonce`).
- A transaction on the durable nonce can be submitted by whoever holds a fully signed copy, as long as the proposal is still open and nothing else has advanced the nonce.
- Review and Sign does not offer to add what the proposal holds to a transaction that approves together: the deployed clear signing program takes one vote. It would build one, with a check for each member, for a program that took it, and reads one that carries them already. See [Adding what the proposal holds](#adding-what-the-proposal-holds).

### Vector wallet

Offered on devnet, with nothing to turn on. The row's address is the system PDA of an account of the Vector program: the account keeps the key and the nonce, and the PDA, which the System program owns, holds the SOL and the tokens and pays rent like any wallet. The row also holds a scheme, and how the authority is kept: Held (material in the record), Wallet (another hot wallet of this device), or Outside (another device or a key not stored here). Creating the account on chain, or importing an existing one, is on the Wallets screen.

```mermaid
sequenceDiagram
  actor U as User
  participant A as Online app (holds the fee payer)
  participant O as Device with the authority
  participant N as RPC node
  U->>A: Build for the Vector account
  A->>A: Review and Sign: rebuilds on arrival
  A->>N: account data, blockhash
  A->>A: wrap into Verify, Advance and Passthrough, fee payer = hot wallet
  alt Authority is Held or a hot wallet here
    U->>A: Sign authorization
    A->>N: simulate, fit compute and loaded accounts
    U->>A: Sign transaction
  else Authority is outside
    A-->>O: Transaction QR and context note
    U->>O: Sign (authorization only)
    O-->>A: Signature QR
    A->>A: insert authorization signature
    A->>N: fresh blockhash (automatic, before the payer signs)
    U->>A: Sign (fee payer)
  end
  A->>N: simulate, then Submit
```

- The key signs the message of the advance: the instructions sysvar, every top-level instruction with message-level account flags, but for each `Verify`'s digest and signature (its state update and the length of its data stay in); then each signer's nonce. Blockhash, fee payer (unless an instruction names it) and `TransactionConfig` are not covered, so a refresh after signing still works. A payer swap that puts the new payer into an instruction changes the message, which is then computed and named again before anyone signs.
- Each signer needs every signer's nonce: the context note carries them. When the `Verify`s name another message than the transaction and those nonces make, because a nonce moved or the transaction changed, the device refuses to sign (`MessageMismatch`). An account that signs over a nonce account of its own is refused: the app makes none and does not read them.
- Simulation waits until every `Verify` is signed.
- What the wallet holds is at its address, the system PDA, and every `Passthrough` signs as it. It sends SOL with a System transfer and pays rent for the accounts it creates, its own token accounts included. The fee is still paid by a key wallet: no transaction signature can be made for a PDA. The account itself holds only its own rent, and its nonce, leaf marks and rotations are keyed by the account, not by the wallet's address. **Build for another XMSS leaf** names the wallet by its address.
- One outstanding signed transaction per account: a second one at the same nonce is orphaned when the first lands. With several Vector signers, any one's nonce moving voids every signature.
- An XMSS key has 256 leaves. The wallet's Settings shows how many are left: online from the chain, and on an airgap device from its own count. Both warn at 80% used, on the wallet's card. Past 95%, a send or close is refused, saying to press **Rotate key** and send that first. The device that holds the key refuses the same by its own count, whatever floor a note tells it: the leaves past 95% sign only a move of the account, so a key can always rotate. A transaction that hands the account to any other key is refused before a leaf is recorded.
- An XMSS account keeps its lowest leaf and its key in the clear. Its `Verify` carries the leaf after the one that signs as its update, so the transaction fixes the leaf. The rebuild names the lowest leaf it knows of: the chain's, raised to this device's own count when it holds the key, the vault is unlocked and the account still holds that key (`wallet_flows::adapt::raise_local_leaf_floors`, called from `Session::plan_rebuild`). The device that holds the key signs only with the lowest leaf its own count leaves (`reserve_named_leaf`). A lower one may have signed already: it refuses with `LeafBelowFloor`, which names the leaf to build the transaction again for, and records nothing. A higher one would skip leaves on another device's word, and is refused too.
- **Build for another XMSS leaf**, folded away on Review and Sign, lists each XMSS account that keeps its key with the leaf the transaction has it sign with. Typed into **Leaf the key device named**, **Build for leaf** builds the same transaction for that leaf (`wallet_flows::adapt::rebuild_for_leaf`): the accounts of the advance are read again, the account's `Verify` names the leaf and every `Verify` the new message (`relay::name_xmss_leaf`), signatures made before are cleared, and it moves to a fresh blockhash. The context note then carries that leaf as the floor. It refuses a leaf the chain says is used, one of the leaves kept for the rotation unless the transaction moves the account, and an account that does not carry its update in the transaction.
- The device that holds the key rotates it: **Rotate key** in its Settings (see [Rotating an XMSS key](#rotating-an-xmss-key)). Online, that device sends the rotation itself. On an airgap device it shows a key rotation object (kind 6), which the online device scans or pastes on Sign and sends, paid by the wallet's fee payer.
- The device that holds the key signs a rotation only into the next key it made itself, and signs only as the key the account holds now. The next seed replaces the current one once the account is seen holding it, never before: until then the current seed is the only key that controls the account. The replaced seed stays in the record and never signs.
- Before a hash-based key signs, what it signs is recorded in `vector-leaves.json`, outside the vault: an XMSS leaf with its message and salt (then the record's counter in the vault). A leaf is spent for the key, whichever account it signed for: marks are kept by account and key, and a key signs from the highest it has under any account (`LeafMarks::lowest_unused`), its leaves kept for recovery too. Two accounts can share a key when the same words made a wallet under two deployments of the Vector program, or when an account was moved to an XMSS key. The marks are this device's alone: another device with the same words does not see them, so Move to another key warns before a move to an XMSS key. A new key that never signed starts at its first leaf. Only an account that signs the transaction in this press records anything. An XMSS retry over the same message at the same leaf reuses its salt.
- A hash-based key signs last: it waits until every other account of the `Advance` has signed, or signs in the same press.
- Falcon-512 and XMSS do not sign on the web build.
- Winternitz wallets are gone (2026-12-14, [D6](vector-fork.md#decisions)). A vault that holds one opens without it: the wallet is left out as the vault is read, along with what named it (the selection, a fee payer, an authority), every other wallet opens as before, and the next save writes the vault without it. Its SOL stays at its address, which only that key reaches; this build cannot sign for it.

#### Rotating an XMSS key

A rotation takes two transactions. The first is the account's `Verify`, an `Advance` and a `Passthrough` that signs as the account around its `Migrate` to the next key, which names the next key's commitment, `sha256(verifier ‖ next key at leaf 0)`, and as its payer the account itself, which the program never draws on for an XMSS account (`vector::rotation`). What the key signs (`vector::rotation_message`) covers all of it: the leaf it signs with (its update is the leaf after), the account's nonce and the next key's commitment. It does not cover the fee payer, the blockhash or the compute limits, and it never expires. So the device that holds the key can sign one without a node, as long as it knows the nonce. The second is the next key's `Initialize`, which checks the key against the commitment and gives it to the account, starting at leaf 0; it needs only a fee payer, anyone holding the next key may send it, and until it lands nothing signs for the account. It cannot ride in the first: the signature would cover its payer.

- **Where the nonce is.** Only that device signs for the account, so the account's nonce is the one it last signed at, or a message it signed there (that message is the nonce once it lands). Each signature records both in `vector-leaves.json` before it is made.
- **Signed at each.** **Rotate key** makes the next key when there is none, then signs the rotation once per possible nonce (up to 8), a leaf each. It records the rotation's messages first, and keeps each signature in `vector-leaves.json` once made: pressing again shows the same signatures and signs only at a nonce it has not signed at, so a lost QR costs no leaf. The object carries the account, the next public key and those signatures, never a secret.
- **Sent online.** `wallet_flows::vector::rotate` reads the account, takes the signature made at its nonce, reads the leaf it signed with from the signature, and checks it against the account's key before writing it in. A rotation made at nonces the account is no longer at is refused, and so is one that has landed. The fee payer signs, and the transaction is submitted. Once the move landed and the account holds the next key's commitment, the same rotation sent again gives the next key's `Initialize` instead (`finish_rotation`): the wallet's Settings say the rotation is part way and offer **Finish rotation**, on the device that signed it and on the one it was given to, and **Rotate key** on the device that signed it sends it too.
- **Installed offline.** The next key's `Initialize` leaves a nonce no one can tell in advance, so a rotation is known to have landed when the account holds the next key (`LeafMarks::rotation_landed_holding`), which a context note or a scanned state says. A wallet of its own with no phrase (a random key) has no other copy, so when the key device signs a transaction and sees its account holding the next key, it installs the next seed first and signs with it. A context note carries nonces and no keys, so it cannot show the move: an airgapped key device is shown the account state instead. A transaction that names a leaf it already used while a rotation of its own is waiting is refused saying the rotation may have landed and to scan the account state (`LeafError::RotationMayHaveLanded`), rather than to build for another leaf. A wallet made from words does not: every copy of the words that rotated at that nonce signed the same message, so the nonce cannot say whose signature landed. It signs nothing and installs nothing (`LeafError::MoveUnseen`), and says to press **Show account state** on the online device and scan it, the proof coming with it from a build that makes one ([Whose move landed](#whose-move-landed)). Online, the row installs it from the chain, through the same rule, and so does Sign before it chooses keys.
- **What a lying note can do.** A note that names the next key before the rotation lands makes the key device install the next seed too early, and what it signs then fails on chain. The seed it replaced is kept in the record (`retired_secret`) for that case. Nothing restores it from the screens yet.
- A key that has not signed anything here has no recorded nonce. Scanning the account's state (below) gives it one.
- **Online, the device reads the state itself.** On a device with a node, **Rotate key** first reads the account twice, a moment apart, and signs nothing unless both reads agree on the nonce, the key and the leaves used (`wallet_flows::vector::read_account_state_steady`, the same read and the same `account_state` the online device shows as a QR): an account that changes as it is read, or a node that answers one thing then another, would have it sign at a state that does not hold. The key the read names is looked for among the phrase's keys away from the window (`Session::find_vector_key`), and the button says "Reading the account and finding its key…" meanwhile. It takes the read exactly as a scanned state is taken (`adopt_account_state`, from `sign_rotation_from_read`), when the device knows no better: a wallet restored from its recovery phrase, one with no recorded nonce, and one whose rotation the read shows landed, whose next key is then installed with nothing signed (`RotationFromRead::Landed`). Any other wallet signs at the nonces its own signatures left, as with no node: one read is a moment, and a node a little behind this device's last transaction would narrow the rotation to a nonce the account is about to leave. The rotation then opens on Review and Sign (`actions::wallets::rotate_online`). Nothing is signed and no leaf reserved before the read succeeded and was taken; taking it spends no attempt of a restored wallet. An account not on the cluster yet, part way created, moved by `Migrate` or not one the wallet can use is refused, saying what to do: Initialize needs only the fee payer's signature, so an account not created yet is initialized first, then rotated.
- Each press signs only at the nonces the account may be at before it moves. Once the move lands the account's nonce is cleared until the next key's `Initialize`, which leaves one no one can tell in advance, so no press signs past the move.
- **Until it has landed.** The key device keeps the rotation with its signatures until it is shown that it landed. Its card says so, and both its Settings (**Show rotation again**) and Sign, while nothing is loaded, show it again as the same codes: that signs nothing. The online device keeps what it scanned while it runs. Its card says when the account still holds its old key, and its Settings has **Send rotation again**, which builds the transaction again on a new blockhash, and says when the account's nonce moved first, so that the rotation can no longer land and the key device has to sign another.
- **The last four leaves are not for this.** A device that kept its key signs with leaves up to 251. Leaves 252 to 255 are kept for a wallet restored from its recovery phrase (below), which can count on them only if no other copy ever signs with them.

#### Whose move landed

A move to the next key is signed over the account's nonce, the leaf and that key's commitment, and nothing of who signs it (`rotation_message`). So every copy of a key's words that signs a move at one nonce signs the same message, the account's nonce after it is the same whichever copy's lands, and the next key it names is the one every copy makes from the words. Neither the nonce nor the key says which copy moved the account. A copy that took "the account holds the next key I made" as "my rotation landed" would come in fresh on the next key beside the copy whose signature did land, and the two would sign with the same leaves of it.

- **The rule** (`wallet_core::vector::moved_by_own_signature`, which every path that takes a moved account goes through: `install_landed_rotations`, `adopt_account_state_found`, `sign_rotation_from_read`). Each device keeps the SHA-256 of every signature it makes that moves an account to its next key, in `vector-leaves.json` before the signature is made (`LeafMarks::note_move`, the last 64 an account). A wallet made from words takes the next key as the only copy that signs with it when the transaction that moved the account carried one of those signatures, and the next key has not signed since (its leaf floor is still 0). Otherwise it takes the key restored: it signs only a move to the key after it, with a leaf kept for recovery. A wallet of its own with no phrase has no other copy, and takes it as before.
- **Online,** the device looks for the transaction whose XMSS `Verify` signs the account's `Migrate` to the commitment of the key it holds, and hashes that signature (`wallet_flows::vector::read_move_proof`, `move_signature_sha256`), with calls any node answers: no archive. It asks first for each move it sent itself, by signature, from History (`moves_sent_here`, the last 8 that did not fail): a move sent here is found however many transactions name the account after it. Then it pages back through the account's history, 50 at a time (`get_address_history` with `before`), reading the transactions that succeeded (`get_landed_transaction`), up to 100 of them (`MOVE_SEARCH`) and 1,000 listed (`MOVE_LISTED`): failed transactions cost a line of the listing, not a read. The Wallets row does this as soon as it sees the account moved (`take_landed_move`), and so do **Rotate key** and **Sign**, on Review and Sign and in a site's request: before it chooses keys, Sign takes a move of a rotation signed here that landed (`read_for_signing`, `take_moves_before_signing`), so a send right after a move is not refused when the node shows the move was this device's. When it does not, the key comes in restored and Sign gives that reason (`ReadForSigning::refusal`), not that a lost copy may have signed. A node that cannot list them is an error, and nothing is taken: Sign then refuses as offline does, and says to open Wallets.
- **For an airgapped key device,** the online companion that reads the chain for it looks the same way, from its own History: it is the device that sent the move.
- **Airgapped,** the online device reads the same proof and shows it beside the account state, as a move proof (kind 9) in the same payload, whenever the account moved and its key has not signed since. Sign on the key device takes the two together (`accept_state`), and refuses a proof alone.
- **What it costs.** The copy whose move landed, online or shown the proof, carries on with the next key from leaf 0 with nothing more to do. A copy whose move did not land, or that did not move it, takes the key restored and rotates once more, with one of its four recovery leaves, and says why (`taken_restored_text`): another copy moved it; the new key has signed since, and not here; the node did not show the move among the transactions sent from this device and the account's last 100 that succeeded; or the state scanned did not carry the proof, from an online device too old to make one. A key taken restored for want of a proof becomes this device's alone again, with no rotation, once a proof shows its own move (`adopt_vector_key_found`, `own_move`): update the online device and scan its account state again. Online, **Rotate key** reads the proof again first, and when it now shows the move was signed here it says the key is this device's and signs nothing (`RotationFromRead::Yours`). A move signed on a build before this one and landing after the update has no record of its signature here, so it comes in restored once, and one more rotation settles it. So an old companion costs an update, not a rotation, and a wallet never rotates because it was not told.
- **No endless rotations.** A restored copy's own move, once it lands and is shown, makes it the only holder of the next key. Two devices that each keep rotating would take turns, each landing what the other then takes restored, and the second press of each is asked about ([below](#recovery-phrases-xmss)).
- **What it cannot tell apart.** Two copies that are both restored and both rotate at the same nonce before either move lands make the same signature, leaf, salt and all, by design ([The same signature every time](#recovery-phrases-xmss)), so both see their own signature landed and both come in fresh on the next key. Telling them apart would need something in the signature that differs between copies, and then two restored copies shown one state would sign that state twice with one leaf, which is worse: it gives the old key away while the account still holds it. So this is left to the person. It takes two devices that both hold the words and both answered "Yes, or not sure", or that the chain sent in restored, and both pressing **Rotate key** at one state. A restored wallet's row says not to type the words into another device until its move has landed. A copy added, or pressing **Rotate key**, after the move landed reads that it was not its own and takes the next key restored.
- **What the node can do.** A node that lies about the account can name any key or nonce, as for any read ([What the state is worth](#recovery-phrases-xmss)). About the move, a lying node, or a lying online companion, can make this device take the next key as its own by showing a signature this device made to move the account to that key, whatever nonce it was made at: the marks bind the account and the next key, not the nonce, and this device sent those bytes itself. That does harm only when another copy of the words moved the account to the same key and holds it too: then both sign with its first leaves. Without another copy it changes nothing. A node that hides the move costs a rotation, never a leaf. Anyone who floods the account's history can hide a move only from a device that did not send it: past 100 transactions that succeeded, or 1,000 listed, that device takes the key restored, which also costs a rotation.

#### Recovery phrases (XMSS)

An XMSS key made here comes from a 24-word recovery phrase, after Blueshift's Winterwallet (credits in [vector-fork.md](vector-fork.md#origins-and-credits)). A wallet of its own keeps the phrase and the number of the key that signs now, so every key the account will hold can be made again, and the one it holds found again. Only the words are secret: a summary shows the number and nothing else. An XMSS wallet of an [account](#accounts) keeps only the number, and makes its next keys from the account's seed.

- **Derivation** (`wallet_core::vector::tree_key`, which `phrase_key` calls). The standard BIP-39 seed, with no passphrase for a phrase of its own, then a master node of `HMAC-SHA512("Vector XMSS seed", seed)` and hardened-only children along Winterwallet's path `wallet' / parent' / child'`. Child is the key's number and parent is 0. Wallet is 0 for a phrase of its own, and an account's number for a wallet of an account. This is SLIP-0010's tree for a key that is a byte sequence, which the [SLIP-0174 draft](https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md) carries over to post-quantum schemes. The node's 32-byte key then goes through SLIP-0174's key pair generation step, the counter mode KDF of NIST SP 800-108 with HMAC-SHA512 and an empty label and context: `HMAC-SHA512(node key, ser32(1) || 0x00 || ser32(256))`, cut to 32 bytes. Those 32 bytes are the seed of the same ChaCha20 stream a random XMSS seed feeds. Tests run SLIP-0174's ML-DSA-44 vectors and Winterwallet's own vector through the same code under their magic strings, and a known-answer test pins ours.
- **What is ours, not SLIP-0174's.** The draft covers ML-DSA, SLH-DSA and Falcon, and no stateful hash-based scheme, so the magic string is our own in its `"<algorithm> seed"` form, and so is everything from the 32-byte seed to the XMSS key. It names no path either. A phrase typed into another SLIP-0174 wallet makes none of these keys unless that wallet adopts both.
- **Wallets made by Airlock 0.4.0 and earlier** used the node's key as the seed, without the last step, and this build no longer makes those keys: typed in again, the same words make another key. Those wallets were also made under an earlier deployment of the Vector program, which this build does not sign for ([vector-fork.md](vector-fork.md#decisions)), so they are removed before updating, and the words typed in again make a new wallet.
- **Not the same keys as Winterwallet.** It derives the scalars of its own Winternitz key from the node; a Vector account verifies `solana-winternitz` XMSS keys. With a magic string of our own, one phrase used in both shares no node.
- **Making one.** Add wallet → Vector → XMSS → "A new key made here from a new recovery phrase" shows the words once, and asks that they were written down. It is a wallet of its own. **An account of this vault**, on the same form, adds one from an account with nothing typed.
- **Rotating** moves to the phrase's next key, and installing it moves the number on. No retired seed is kept: the phrase makes it again.
- **Restoring.** "A recovery phrase written down before" makes key 0, the one the account was made with, and marks the wallet restored. A restored wallet signs nothing but a rotation, since a lost copy may have signed with leaves of the current key that never landed. On a device with a node, steps 1 and 2 are what **Rotate key** does first, from its own read (see [Rotating an XMSS key](#rotating-an-xmss-key)): nothing is scanned. On an airgap device:
  1. On the online device, **Show account state** in the wallet's Settings shows an account state object (kind 7): the nonce, the leaf floor and the key the account holds now. When the account moved to its next key and that key has not signed since, the move proof (kind 9) goes beside it, read from the node; when the node does not show the move, the dialog says so.
  2. Scanned or pasted on Sign on the key device, it finds that key among the phrase's keys (from key 0 up to 256 past the number it holds, `PHRASE_SEARCH_AHEAD`, stopping at the one it finds, as Winterwallet's `recover` does with 64), signs with it from then on, and takes the nonce and leaf floor. The device that reads the chain itself does the same search. An XMSS key takes about 40 ms to make in a release build on a desktop, so finding key `n` costs `n` keys, and a key the phrase does not make is refused after about ten seconds there, longer on a phone. A key more than 256 past cannot be found: an account rotated that often has signed some 64,000 times.
  3. **Rotate key** then signs once, at that nonce, with the key's last leaf: no device that kept its key signs with one of the last four, so it is one a lost copy cannot have used.
  4. Sent online like any rotation, and at once. Once it landed, the account state shown with its move proof installs the next key and the wallet is whole again ([Whose move landed](#whose-move-landed)); a context note's nonce alone does not.
- **Four attempts.** The rotation is good at one nonce. Something the lost copy signed and never sent can still land, since an authorization does not expire, and that moves the nonce. The online device's row then says the rotation can no longer land. Scanning the account's state again and pressing **Rotate key** again (online, pressing it again reads the new nonce itself) signs at the new nonce with the leaf below: 255, then 254, 253 and 252 (`reserve_recovery_leaf`). The row says how many attempts are left. After the fourth nothing more is signed, since a fifth would have to use a leaf twice. A leaf the chain says is used is not given either. The attempts are counted twice, in `vector-leaves.json` and in the vault record (`KeyPhrase::recovery_spent`, the key's number and how many it spent), and the vault's count is saved before each signature. Signing goes by the higher of the two, so either file lost, or put back from an older copy, leaves the other's count: the next attempt takes the leaf below, or none is left. Only both lost, or both put back together from a copy older than the attempt (a backup of the data folder holds both), loses the count. Then a press at another nonce signs the last leaf again, over another message, and two signatures with one leaf give the key away while the account still holds it. Pressed at the same nonce, the salt made from the message (below) makes the same signature again, which gives nothing away. The wallet's Settings say to keep its key on this device only and never to sign with a copy restored from a backup, and a data folder put back is such a copy: Airlock cannot tell it from the original. A vault from before the count reads as none spent, which leaves the marks to say. A build before it opens such a vault, ignores the count and drops it the next time it saves; its marks still count. A vault saved and a signature not made costs an attempt, never a leaf. So send or let go of anything signed before the key was lost before rotating.
- **A second attempt is asked about.** A node that is wrong, or one that lies, could give a new nonce on every press and spend all four by itself. So once a restored wallet has an attempt out, a recovery leaf spent or a rotation kept that has not landed, a press that reads anything it has not signed at signs nothing and takes nothing of the read (`RotationFromRead::Another`), whatever key the read names: a node that names the next key, or a later one, gets no signature without the person either. The row shows that an earlier rotation is still out, the nonce it was signed at and the one the node gives now, the key the node names when it is not the one held (its SHA-256, and the leaves it says are used), how many attempts are left, and that a wrong node can waste them, with **Send the earlier rotation again**, **Sign another attempt** (`.danger`) and **Cancel**. **Sign another attempt** reads the account twice again and signs only if both reads are what the panel showed, nonce, key and leaf floor (`AnotherAttempt::shows`); if the node now says anything else, nothing is signed and the panel shows the new values to confirm. **Send the earlier rotation again** reuses the kept signature and spends nothing: it reads the account twice, sends only while the account is at a nonce the rotation was signed at, and otherwise says that the account moved on, that only another attempt moves it now, and that the node may be wrong or behind (`kept_rotation_can_land`). The first attempt needs no confirmation, and a press at a nonce already signed at shows the same signature again. A read of another nonce or key never drops a kept rotation; it goes only once the account is seen at the nonce the move leaves (`settle_rotation`). When none are left, the refusal (`LeafError::RecoverySpent`) says not to type the phrase into another device as a way out, since a rotation signed here may still land and the other device would sign the same leaves at another nonce, but to send the kept rotations again and check the node.
- **The same signature every time.** A restored wallet's salt is made from the key's seed, the leaf and the message (`VectorSigner::recovery_salt`), not drawn from the OS. The phrase typed in again on another device, shown the same state, makes the same signature and not a second one with the same leaf. That covers the same rotation only: a second copy shown another nonce would sign another message with a leaf the first one used. The row says not to type the phrase in anywhere else until a rotation has landed: two restored copies that both rotate at one nonce cannot be told apart once it lands ([Whose move landed](#whose-move-landed)).
- **A key it did not expect.** Taking an account state on any wallet made from a phrase, a key other than the next one this device made means another copy of the phrase moved the account, or this device was told of a move that never happened. Leaves of that key may have signed elsewhere, so the wallet is marked restored, as above: it signs only a move to the key after it, at its last leaf.
- **What the state is worth.** It is read by the online device. A wrong key or nonce makes the key device sign what fails on chain. It cannot make a leaf sign twice, and a key made from the phrase can always be made again. A wrong nonce shown to a restored wallet costs it one of its four attempts, and only once the person confirmed it, above. A leaf floor at or above 252, among the leaves kept for recovery, is refused before anything is taken (`LeafError::FloorInRecovery`), scanned or read online alike: no device of this app leaves a key there, since the one signature with such a leaf moves the account to a key at leaf 0, so it is a key used up on chain or a wrong read, and taken it would end recovery for good. One below is taken as it is, and a wrong one counts leaves as used that were not. A floor read never lowers what this device has used itself (`LeafMarks::raise` only rises). A read that names another of the phrase's keys marks a wallet restored, even one made fresh here, unless a move proof shows the move was its own: that is the safe direction, and costs one rotation. Online it takes two reads that agree.

#### Recovery phrases (Ed25519, ML-DSA-44, Falcon-512, MAYO-2)

A key of these schemes made here comes from a 24-word recovery phrase too, through the same tree as XMSS under the magic string the [SLIP-0174 draft](https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md) gives the scheme. The key never moves, so it is always key number 0: at `m/0'/0'/0'` for ML-DSA-44, Falcon-512 and MAYO-2, and at Solana's usual `m/44'/501'/0'/0'` for Ed25519. A wallet of its own keeps the words beside the key; one of an account keeps the key alone, at `m/n'/0'/0'` for number `n` (see [Accounts](#accounts)).

| Scheme | Magic string | The key |
| --- | --- | --- |
| Ed25519 | `"ed25519 seed"` | The node's key is the private key, as in SLIP-0010. It is the key a seed phrase wallet has at its first account: the same words in any Solana wallet hold the key that controls the Vector account. |
| ML-DSA-44 | `"ML-DSA-44 seed"` | The node's key through the key pair generation step is ξ of FIPS 204's `ML-DSA.KeyGen_internal`. |
| Falcon-512 | `"Falcon-512 seed"` | The node's key through the same step seeds `falcon-rust`'s key generation. |
| MAYO-2 | `"MAYO-2 seed"` (Airlock's own) | The node's key through the same step with L = 192, `HMAC-SHA512(node key, ser32(1) ‖ 0x00 ‖ ser32(192))` cut to 24 bytes, is MAYO-2's compact secret key, its seed, which `mayo2::keypair_from_seed` expands. Those 24 bytes are what the vault keeps. |

- **Ed25519 and ML-DSA-44 are the draft's to the last byte.** Tests run its vectors down to the public key, so another wallet that follows the draft makes the same keys from the same words at that path.
- **Falcon-512 is this library's.** The draft feeds key generation from a SHAKE256 stream, as Falcon's reference code does, and `falcon-rust` seeds a generator of its own. The words bring the key back in Airlock, and a known-answer test pins it. They do not make the same key in another wallet, and a change to `falcon-rust`'s key generation would change it here.
- **A Falcon-512 key is checked each time it is read.** `falcon-rust` 0.3.1 writes about 1 key in 1,400 with a coefficient cut short, and signing with those bytes never ends. `vector/falcon.rs` writes every new key so that it fits, mends one an earlier version kept, with nothing but the key and its public key, and refuses any other that does not hold Falcon's equation. The key and its address do not change.
- **MAYO-2 is Airlock's own.** The draft has no MAYO. The magic string, and the length 192 its seed is made at, are ours: another wallet makes the same key from the same words only if it copies them. A known-answer test pins the seed and the public key of the public test phrase.
- **Restoring** makes the same key, which signs as it did: there are no leaves a lost copy could have spent, so nothing has to rotate first and the wallet is not marked restored.

#### Moving wallets between devices

A key made on the airgap device reaches the online device by its public key alone. Nothing secret is exported.

- **Export.** Each row has **Export public key** in its **More actions** menu, but a Vector wallet of a scheme that is not offered. **Export public keys**, in the menu at the end of the Wallets header, picks several. Both show a wallet keys object (kind 5) as a QR carousel and JSON. More keys than fit in one object are shown as parts, and each part is scanned or pasted on its own.
- **What each becomes.** A hot, offline or hardware key becomes an offline wallet on the other device. A Vector wallet becomes a Vector wallet with its key Outside, and a programmatic signer a programmatic signer with its authority Outside, each at the same address. An Ed25519 Vector account or programmatic signer whose key is a wallet there (or arrives in the same import) signs as that wallet. A Squads multisig becomes the same multisig, spending from the same vault. It arrives without its members and threshold, which the other device reads from the chain once it is added, and the first of its wallets that is a member acts for it. Offline, it keeps none until it is added again.
- **Import.** **Add wallet → From another device** reads one object or several, pasted or scanned, and lists every key with its address. A key whose address is already a wallet here, or that cannot be read, is listed but cannot be ticked. The labels can be changed, and one fee payer is set for everything added.
- **An account's keys together.** **Export public keys** on an account's menu, or on a sub-account's, shows one number of the account as an account keys object (kind 8, `SeedKeys`, `wallet_core::exportable_sub`): the account's label and mark, the number, and each wallet's role, label and public key, as kind 5 has them, and each added key with no wallet here (`KeyRole::Key`, kind 8 only), which arrives as an added key. The sub-account's own label is not in it. **From another device** lists them under the account's label, and says whether the account is here already (found by its mark) or is new. Added (`VaultData::add_seed_keys`), they go under that account at that number, made with no seed when it is new: the recovery phrase stays on the device that made it ([Accounts](#accounts)). A wallet of this device already at a key's address is taken in, not added twice. On a device that holds the account's seed, a key that arrives is made from the seed in place of an offline wallet, so it can sign there; an XMSS wallet made so comes in restored, with no chain read and no question, since the device that sent it has the key. Keys of one number that are not all of it, or that are not the keys this device has at it, are refused together. An earlier build refuses kind 8 as unknown.
- **Initialize on the online device.** `Initialize` needs only the key and a fee payer, never a signature from the key. It needs a recent blockhash, though, and rent from a hot wallet, so the airgap device never builds it. Its row says to export the key instead. The form shows the account's rent (`wallet_flows::vector::initialize_cost`), which the fee payer pays and nothing else. Every scheme but MAYO-2 is one transaction the fee payer alone signs: one `Initialize`, or for ML-DSA-44 three, which ask for 1,400,000 compute units and use about 1.12M while the verifier prepares the key in the account. A MAYO-2 account usually takes six, each signed by the fee payer alone, and up to twelve should the node say two of its calls no longer fit in one (see [vector-fork.md](vector-fork.md#what-the-multi-repo-programs-changed-for-the-app-2026-12-14)). The form, Settings and the dialog after an account's + say how many, the rent and that it comes back on close; for an account part way, Settings and the dialog say the rent the account does not hold yet (`wallet_flows::vector::creation_rent`), and the + menu reads it as part way, not unusable, so a device that adds a key whose account another device began goes on with it. **Initialize** puts the first transaction still to come on Review and Sign, planned from the account as the chain has it (`wallet_flows::vector::initialize_step`); once it lands, Submit offers **Next step**, which reads the chain again and puts the next one there, as a token cleanup or a move does (`actions::vector_create`). Nothing is kept on the device: a creation that stops at any point shows on the wallet's row and in its Settings as "Part way created: at least k more transactions finish it", Send stays disabled, and the same **Initialize** goes on from there. An account whose `Initialize`s did not all land, with this wallet's key and verifier, is finished by the same transaction; one of another key, or one moved to another scheme by the program's `Migrate`, is refused with what it is (`wallet_flows::vector::initialize_state`).

## Flows that start in a browser

Desktop only. The extension registers a Wallet Standard wallet in the page, the service worker stamps the origin from the browser, `bridge-host` relays over a per-user local socket, and the app queues the request. The extension holds no keys and decides nothing. The protocol and the threat model are in [browser-bridge.md](browser-bridge.md).

The app answers `connect`, a `signTransaction`, `signAndSendTransaction` or `signAndSendAllTransactions` with one to 16 transactions, legacy, v0 or v1, `signMessage` and `signIn`. Anything else returns `not_implemented`. A locked vault asks for the password in the modal. A request nobody answers expires after ten minutes, and one whose page closes leaves at once.

### Connect

The modal lists the accounts this device can act as: wallets it holds an Ed25519 key for, its programmatic signers and its Squads vaults, with the current wallet at the top. A typed signer is not among them ([above](#a-keys-own-wallet-the-typed-signer)). The user ticks which ones the site may see. Only pubkeys are returned: the current wallet first when it is ticked, then the others in the order they were ticked. Sites act as the first account they get.

- **Only the wallets offered.** A wallet whose Settings have **Offer in the wallet picker and to sites** off is not listed, unless the site was given it before, which it keeps, listed and ticked (`wallet_core::offer`, from `app_core::sites::choice`). So the current wallet is not ticked on a first request when it is not offered. A sign-in request lists the same, and an address the site names. With no wallet offered the modal says so. Reconnecting without the modal is unchanged: it goes by what the site was given, offered or not.
- **First request.** The current wallet is ticked.
- **A later request**, when the current wallet was not given to the site: what it was given is ticked, and the current wallet is not. Showing a site a new address cannot be undone, so that takes a tick of the user's own.
- **Remember this connection** keeps the list in `grants.json`. Without it the site stays connected until it disconnects or the app closes. Approving again replaces the list.
- **Block site** rejects this request and everything else the site has waiting, and turns it away from now on.

A site that was given the current wallet reconnects without the modal, with the accounts it was given and the current wallet first. That works while the vault is locked, because it only shows public keys. Otherwise a normal `connect` opens the modal and a silent one gets no accounts. When a site disconnects it keeps its grant, but a silent `connect` gets nothing until the site asks to connect again. Origins are compared whole, so another subdomain, port or scheme is another site.

Choosing a wallet the site was given tells the site, with that wallet first. Choosing one it was not given tells it nothing, and it stays on what it has. Removing a wallet takes it off what sites hold.

**Connections**, from the extension chip's card or Settings, lists:

- **Connected**: sites holding accounts with a page open now. **Disconnect** ends the connection and keeps the grant, so the site is let back in when it next asks to connect.
- **Authorized**: remembered sites and what they were given. **Revoke** forgets the grant and disconnects the site.
- **Blocked**: **Unblock** lets the site ask again.

Connected and Authorized also have **Block**. Disconnecting or revoking rejects the site's waiting signature requests, and blocking rejects everything it has waiting.

### Sign and send

`signAndSendTransaction` and `signAndSendAllTransactions` go through the same modal and Sign screen as `signTransaction`. Once this device has signed, the app sends the transaction itself and the site gets its signature (`app_ui_kit::actions::site_send`). `@solana/wallet-adapter` prefers this for `sendTransaction`, so on those sites transactions go out through the app's node, not the site's.

- **The signature is of what went out.** When a transaction was rebuilt for a Squads vault or a programmatic signer, or converted, that is the rebuilt one, so a site waiting on its own signature's outcome may not see what it expected.
- **A transaction goes only with every signature.** A slot left for the site, which `signTransaction` allows, keeps Sign off.
- **The network has to match.** On another network the modal says so and Sign stays off until the user changes it, and the app checks again as it sends. A custom node whose genesis is none of the public ones cannot be compared, and is taken as the user's choice. `signTransaction` only warns, because the signature goes back to a site that may know better.
- **Approving takes the request out of the queue,** so it cannot be rejected while it goes out. Each transaction gets a toast, as if sent from Sign.
- **The reply comes when the node accepts it.** With `options.commitment` it waits for that level, for at most 90 seconds. If it does not get there, the site gets `send_unknown`.
- **A node that does not answer has not said no.** A timeout, a dropped connection or a proxy's error says nothing about whether the node took it, so the transaction gets a toast as if sent and is followed. The site gets its signature if it is seen within 90 seconds, and `send_unknown` if not, never `send_failed`, which could lead it to send the same thing again. A node that refuses the connection, or answers with an error, gets `send_failed`. The same goes for Sign, which leaves the transaction on screen, because sending the same bytes again is safe. The other options (`skipPreflight`, `maxRetries`, `preflightCommitment`, `minContextSlot`) are not passed on: the app sends as it always does.

What was sent is followed for five minutes (`wallet_flows::track`). It is called **Expired** only when a node says so: the chain is 32 confirmed blocks past its last valid height, and a node at least as far on has nothing of it, searched with `searchTransactionHistory`. One a node has seen, even only as processed, is not expired. When the five minutes pass, or the app opens again after them, its node's history is searched once more, and what that does not settle is **Unknown**, which says it may have landed. Neither is final: a history listing that has the transaction corrects its notice.

The transactions of one request are approved together, at most 16. How they go out:

| Request | Sent | A failure |
| --- | --- | --- |
| `signAndSendTransaction` | In order, none waiting for the last to confirm. One the node gave no answer about is looked for before the next goes | Stops the rest. The site gets `send_failed`, or `send_unknown` if any may still land |
| `signAndSendAllTransactions`, `parallel` (the default) | In order, none waiting, and all before any commitment is waited for | Touches only that one, which reports `send_failed` or `send_unknown` |
| `signAndSendAllTransactions`, `serial` | Each once the last reaches its commitment, or confirmed when it names none | The rest are not sent and report that, and that one reports `send_failed` or `send_unknown` |

The standard does not say what the modes mean or which is the default. This is how Airlock reads them.

### Messages and sign-in

A key signs bytes and cannot tell what they are for, so `wallet_core::site_message` decides what may reach it. Only a wallet with a key on this device can do either: no key signs as a programmatic signer or a Squads vault, and the QR handoff carries only transactions.

**`signMessage`** needs an account connected to the site. These are refused before the modal opens:

- Bytes that read as a transaction or its message, in any format, even with more bytes after them. Signing those could move funds. A programmatic signer's authorization is a v1 message, so this covers it.
- Bytes that start with `vector:`, as a Vector authorization does: a Vector key signs `vector:` and then an advance's message, never a bare message. Whatever follows the prefix, a site that builds the transaction can grind it until it reads as text, so the prefix alone is refused. A message of 32 bytes is not refused: a bare 32 bytes authorizes nothing.
- A message in Solana's offchain format, which Airlock does not sign yet.
- A Sign In With Solana message for a domain other than the site's.

The modal shows the message as text, or in hex with a warning when it is not text or holds characters that could hide what it says or put it in another order: control characters, bidirectional overrides, and format characters that draw nothing. The signature is over exactly those bytes, with nothing added.

**`signIn`** always opens the modal, and needs no connection first. The app writes the message itself, line for line as `@solana/wallet-standard-util` does, so the site's own check passes, and shows it. These are refused before the modal opens:

- A `domain` that is not the browser's host for the origin, port included. With no `domain`, that host is used.
- A field holding a line break, which could write lines of its own into the message, or characters that could hide what it says.
- An `address` with no key on this device.
- `useOffchainMessage`. The feature is advertised as version 1.0.0, which does not promise it.

A `uri` on another host is allowed by the standard, so the modal warns about it instead. Times in the message are shown and not checked. Signing in also connects: the account comes first, with what the site could already see, and **Remember this connection** works as it does on connect. **Block site** is there too.

### The sign request modal

```mermaid
flowchart TD
  Req["signTransaction from origin"] --> Q[Queue and show modal]
  Q --> Fmt{"legacy or v0?"}
  Fmt -->|yes| Hot{"Every unsigned slot is a<br/>hot key here, and no<br/>keyless wallet is asked?"}
  Hot -->|yes| AsIs["Keep the wire as is"]
  Hot -->|no| Conv["Convert to v1<br/>(site's blockhash kept)"]
  Fmt -->|v1| Rb
  Conv --> Rb
  AsIs --> Ex
  Rb{"Names a keyless<br/>wallet as signer?"}
  Rb -->|yes| Rebuild["Rebuild before showing anything"]
  Rb -->|no| Ex
  Rebuild --> Ex
  Ex["Fetch missing IDLs from the chain,<br/>explain, offer to pay the fee here<br/>when the site's payer is not on this device<br/>(v1 / converted only)"] --> V{"quick_sign: every instruction<br/>read and every missing<br/>signature local?"}
  V -->|yes| Sign["Sign: return the signed<br/>transaction to the site"]
  V -->|no| Rev["Review: open on the Sign screen"]
  Rev --> Done["Sign screen: when this device<br/>makes the last signature,<br/>return it to the site"]
  Q --> Rej[Reject]
```

- A **legacy or v0** request is signed as is when every unsigned signature slot belongs to a hot key on this device and no programmatic signer or Squads vault is asked. A slot left for an account the transaction creates, such as a new mint, does not count: the site signs it after this device (see [Keys the site made for one transaction](#keys-the-site-made-for-one-transaction)). Otherwise it is converted to v1 (accounts inlined, site's blockhash kept); a filled signature from a key this device does not know refuses the conversion, unless it is a one-time key. The ComputeBudget instructions move into the v1 header, and the site's price per compute unit is kept. When online, the compute and loaded-accounts limits are what a simulation of the rewrite used plus 10%, even if the site filled them in; the probe asks for the highest of each (1,400,000 units and 64 MiB) so the simulation is not cut short. Offline, or when the simulation fails, the site's limits are kept when it set them, otherwise what the runtime gives a transaction that sets none (3,000 units per built-in instruction, 200,000 per other; 64 MiB of loaded account data). The notice says which.
- **Sign** is offered when this device can add every missing signature (`wallet_core::review::quick_sign`). It is the primary button when every instruction, at any depth, was put in words by an IDL that ships with the app or that the user imported. An instruction that carries others and could not be opened, such as a stored Squads transaction that reads lookup tables or comes in a buffer, counts as not put in words, whatever its IDL says of it; which instructions carry others is one list, by program and first bytes (`wallet_core::review::carriers`). Otherwise it is amber, and the modal says which instructions it could not put in words or put in words with an IDL read from the chain, which whoever controls the program wrote. Review stays the primary button then, the way to see everything in it.
- **The modal simulates** what it shows, and Sign waits for the answer. If the node says it would fail, or cannot say, Sign stays offered but turns amber, and the modal says why. A simulation can be fooled, since a program can behave differently when it really runs, so this only ever holds Sign back. One with an authorization to sign first simulates on Review, once that is signed.
- **Reading it happens away from the window** (`app_ui_kit::ui::tx_view::reading`), since a program's IDL can be large and a site can have written it. A file read from the chain is parsed on another thread too. Nothing is offered until the reading comes, or until a new IDL's reading does. After 4 seconds the screen stops waiting and shows the transaction as its programs and bytes, which counts as unread. A thread cannot be stopped, so the reading goes on to its end and what comes of it is dropped. Risks and approvals are told from the bytes, so they are said either way.
- **What hands over control** gets no Sign in the modal, however well it reads: a token approval or change of authority, giving an account to a program (also as a new account, with `CreateAccountAllowPrefund`, which takes a wallet that holds SOL), giving a wallet data of its own, handing over a durable nonce or a stake account, changing a stake lockup, handing over who can vote with a vote account or withdraw from it, changing a program or who can upgrade it, changing a Squads multisig with no proposal, as its authority or by its members at once (`wallet_core::review::risk`), or saying yes to [what the transaction does not hold](#what-a-transaction-does-not-hold). It is told from the program and the instruction's bytes, at any depth the app can open, and not from an IDL, which says what its author wants said. It is signed from Review, and the modal says so. The modal and the Sign screen both warn of what it does above the instructions, except where its own row says it already: a program upgrade or a change of who can upgrade it reads as a sentence from the loader's IDL that ships with the app (read raw, or worded by any other file, it is warned of like the rest), and a vote a clear signing check pins reads with what it pins, so neither gets a warning of its own (`risks_told`, beside `risks_in`, which still counts them). A call a program makes by itself shows only when it runs. `risk_table_tests.rs` holds a decision for every instruction of the shipped System, token, stake, loader and Squads IDLs, and fails on one that has none.
- **Review** opens the transaction on the Sign screen, with simulation, Inspect and the QR handoff (v1 and v2; Share is hidden for an as-is legacy or v0 load).
- **Not now** folds the request into a bar at the top of the app. The request keeps waiting.
- The site always gets back the transaction that was reviewed. When that differs from what it sent, the modal and the Sign screen say so: that includes moving it onto an offline key's durable nonce, and on the Sign screen, setting its compute limits from a simulation. A v0 transaction signed as it came shows its lookup-table accounts as the chain has them now, and the modal says how many there are.

### Several transactions in one request

A site that asks for several transactions at once (the adapter's `signAllTransactions`) sends one request with all of them. They go back together once every one is signed, or not at all: rejecting declines the whole request, and the core refuses a signed answer that does not hold one transaction for each the site sent.

- **The modal** prepares each transaction on its own card, as it does a single one: converted, rebuilt for a keyless wallet, offered a fee payer of this device, explained, and judged by `quick_sign`. **Sign all** is offered only when every card could be signed on its own, and is amber when any card's would be. It signs them in order, and if one does not come out complete, nothing goes back and the modal says which. Otherwise **Review** takes them all to the Sign screen.
- **The Sign screen** works on one transaction of the batch at a time, the batch kept beside it (`SignForm::batch`). The steps have one step for each transaction, which shows it when clicked, then Return to site; under them are the steps of the transaction on screen, without its own return. A transaction this device has finished signing is kept with the batch, and the screen moves on to the next one not signed yet. Signing the last sends them all. A transaction with nothing left for this device to sign and nothing missing but the site's own signatures can be taken as it is (**Keep as is**).
- What the Sign screen does to a transaction of the batch, a signature added or a blockhash moved, stays with it when another is shown.

### After the transaction goes back to the site

The site may send what it gets back itself, so a transaction returned from the Sign screen is not offered to Submit straight away. Every transaction that went back with a valid fee payer signature, each one of a batch, is watched for on the node (`wallet_flows::track::watch_landed`, every second for 10 seconds, until each is known). Submit is off while it is watched (`SignForm::site_sends`).

- **It lands**, failed or not: the site sent it. A transaction toast, "Sent by" the site, follows it to confirmed or failed like one sent here, and Submit stays off.
- **It does not**: a toast, "Returned to" the site and marked Not sent, says it can be submitted from Sign, and Submit turns on.

The modal's Sign and Sign all return without the Sign screen, so nothing is watched for there.

### Hot wallet

```mermaid
sequenceDiagram
  participant S as Site
  participant E as Extension and bridge-host
  participant A as Online app
  S->>E: signTransaction(v1)
  E->>A: request with browser-stamped origin
  A->>A: explain, quick_sign
  alt Allowed
    A->>A: Sign in the modal
  else Not allowed
    A->>A: Review, then Sign on the Sign screen
  end
  A-->>E: signedTransactions
  E-->>S: signed transaction
  S->>S: the site submits
```

The app does not submit a transaction a site asked it to sign. The site does.

### Offline wallet

```mermaid
sequenceDiagram
  participant S as Site
  participant A as Online app
  participant O as Offline app (airgap)
  S->>A: signTransaction(v1), on the site's blockhash
  A->>A: modal: a signature is needed elsewhere, Review only
  A->>A: Review: open on the Sign screen
  A-->>O: Transaction QR
  O->>O: decode, explain, Sign
  O-->>A: Signature QR
  A->>A: insert the signature
  Note over A,S: The signature arrived from elsewhere, so nothing<br/>returns the transaction to the site (see Known gaps)
```

This flow is not finished:

- The transaction goes back to the site once it is complete, whichever signature completes it: a local Sign, or a signature from the offline device, scanned or pasted on Sign, alone or in the signed transaction. An arriving transaction with the message of the one on screen only adds its signatures to it (`add_signatures_of`); one with another message, such as one whose authorization was signed elsewhere, takes its place.
- The site's blockhash usually expires before a QR round trip completes. When the offline key is the only signer missing, nothing has signed yet, and its wallet has a durable nonce, the request is moved onto that nonce before review (`onto_nonce`): `AdvanceNonce` first, the same instructions, limits and fees, with room for the advance. Otherwise it stays on the site's blockhash. There is one nonce per key, not a pool, so of two requests moved onto the same nonce only the first to land is valid.

### Programmatic signer

The site was shown the signer's derived address and builds as it would for any wallet. The modal rebuilds the transaction before showing it.

```mermaid
sequenceDiagram
  participant S as Site
  participant A as Online app
  participant O as Device with the authority key
  participant N as RPC node
  S->>A: signTransaction, derived address as signer
  A->>N: signer nonce, blockhash
  A->>A: rebuild: wrap into Execute, hot wallet pays
  A->>A: fetch IDLs, explain, quick_sign
  alt Authority and payer both local
    A->>A: Sign in the modal
  else Authority on another device
    A->>A: Review on the Sign screen
    A-->>O: Transaction QR
    O-->>A: Authorization signature QR
    A->>A: insert, refresh blockhash, Sign as payer
  end
  A-->>S: rebuilt, signed transaction
```

Because the local fee payer signs last, this flow does return the transaction to the site even when the authority is on another device.

### Vector wallet

Same shape as the programmatic signer: the modal rebuilds into `Verify`, `Advance` and `Passthrough`, a hot wallet pays, and the key signs a message that does not cover the blockhash. Connect lists Vector accounts only when Settings turns them on. A rotating next key that arrives as a Public key QR is stored on the Vector wallet after insert.

### Squads vault

The site was shown the vault address. The modal rebuilds the transaction into a proposal.

```mermaid
sequenceDiagram
  participant S as Site
  participant A as Online app
  participant N as RPC node
  S->>A: signTransaction, vault as signer
  A->>N: multisig state
  A->>A: rebuild: store as vault transaction,<br/>create proposal, approve and execute if allowed
  A->>A: explain, quick_sign, Sign or Review
  A-->>S: the proposal transaction, signed
  Note over S,N: When the threshold is above 1, the site's<br/>instructions run only after other members approve<br/>and execute on the Proposals screen
```

The site gets back a transaction that creates a proposal, which may not be what it expects. A threshold above 1 means the site's action has not happened when the request is answered.

### Keys the site made for one transaction

A site often makes a key for one transaction, such as a new mint, and either signs with it before sending or leaves its slot for later (`wallet_flows::request`).

- **Which accounts the transaction creates.** Each one a System `CreateAccount` makes, or an `Allocate` gives its first data (Anchor's `init` on an account that already holds lamports). The transaction's own instructions are read, and when an unsigned signer from elsewhere is not explained by them, a simulation is too: a program can create an account by keypair in its own calls, as the Whirlpool program creates a new pool's vaults. Without a node, or when that simulation fails, only the transaction's own instructions count. Preparing the request finds them once, and the modal and the Sign screen reuse that answer for the same message (`SignForm::created`).
- **Signed as sent.** When the request can be signed as is, an unsigned slot for an account the transaction creates is left to the site. Sign signs the rest and returns the transaction partly signed; the modal and the Sign screen say the site signs for its new account.
- **Replaced on conversion.** A conversion to v1 voids a signature the site made, and nobody could sign a new account's slot afterwards. So a signer that is not a wallet here, that has signed or whose account the transaction creates, and that the node has never seen in a transaction, is replaced by a key made on this device, in the accounts and in instruction data (a Token-2022 metadata pointer names the new mint). The rewrite must simulate, so it needs a connection; when it fails, the request is refused with the reason.
- The keys made here stay in memory until the app closes, and sign with the device's other keys, after any authorization. A Squads vault's stored instructions may name one besides the vault: it signs the transaction that executes the proposal, so that transaction has to create, approve and execute at once, or the rebuild is refused.
- Pasted or scanned requests have no site to sign afterwards, so they always get a key made here.

### A site that names its own fee payer

A site may name a sponsor as fee payer. Its signature has to come from elsewhere, so the request cannot be finished here. When that key only pays (no instruction names it) and is not a wallet of this device, the modal simulates the same transaction with a hot wallet paying. Only if that simulation succeeds does it offer **Pay with this wallet instead** (`wallet_core::adapt::plan_payer_swap`). Taking the offer is the user's choice, it can be undone, and the site may refuse the result. A Squads request never needs it, because its proposal is always paid from this device.

## Refusals

Rebuilding refuses, with the reason shown, when:

| Case | Why |
| --- | --- |
| The transaction advances a durable nonce | The rebuild needs a fresh blockhash. The site has to build on a recent one. |
| More than one multisig is asked to sign | A proposal belongs to one multisig. |
| Another signer is needed inside a vault's instructions, other than a key made here for a site's one-time key | A proposal can sign only as its vault. |
| No programmatic signer in the transaction has an signer nonce account, or the one used is controlled by an address that is not one of them | The authorization has nothing to order it. |
| A Vector account's data cannot be read, or its verifier is not its wallet's scheme | The wrap needs the account's verifier, nonce and the key it holds. |
| The stored instructions are too large for the member's scheme even as create and propose | The rebuild produces one transaction; use a smaller intent or a buffer later. |
| A key made here for a site's one-time key is inside a vault's instructions, and the proposal cannot be created, approved and executed in one transaction | That key signs only the transaction that executes. |
| No wallet can pay | Neither address can pay its own fee. |
| The member is not in the multisig, or may not propose | Read from the chain at rebuild time. |
| A multisig is set as another multisig's member | Not supported. |
| Share of a Vector transaction without a context note | The other device needs every Vector signer's nonce, and each XMSS account's leaf floor. |
| Falcon-512 or XMSS on the web build | Those schemes sign on desktop, airgap and Android only. |
| Vector signers whose signatures take more than 1,400,000 compute units together (`TooMuchCompute`) | The chain would stop the transaction part way. The refusal names the schemes; sign with fewer of them at a time. |
| Anything but a rotation, from a wallet restored from its recovery phrase | A lost copy may have used leaves of its key. Online, Rotate key in its Settings, which reads the account state itself; on a device with no node, scan the account state, then Rotate key. |
| `Verify`s that name another message than the transaction and its signers' nonces make (`MessageMismatch`) | A nonce moved, or the transaction changed after it was built. Build it again. |
| An XMSS leaf below the key device's own count (`LeafBelowFloor`) | That leaf may have signed already. On the device that built it, **Build for another XMSS leaf** on Review and Sign, with the leaf the refusal names. |
| Building for an XMSS leaf the chain says is used (`LeafBelowChain`) | That leaf signed already. Build for the lowest leaf the refusal names, or above. |
| Building for one of the last leaves of an XMSS key (`LeafKeptForRotation`) | They are kept for the rotation. Rotate key on the device that holds it first. |
| Building for an XMSS leaf when the account moved to another key since (`KeyMoved`) | The transaction signs as a key the account no longer holds. Build it again from its wallet. |
| Building for an XMSS leaf for an account that does not keep its key in the transaction (`NoLeafNamed`) | Only an XMSS signer that keeps its key names a leaf; a move to a new key leaves the leaf to the device that holds the key. |
| A Vector signer over a nonce account | The app makes no nonce accounts and does not read their nonces. |

## Who decides

| Component | Decides |
| --- | --- |
| Site, extension, browser | Nothing. They propose transactions and report the origin. |
| Online app | Whether to sign with its own keys, and how to rebuild. For a key on another device its reading is advisory. |
| The node | Nothing. What it says shapes what a person sees online, and it can lie: see [the threat model](browser-bridge.md#a-node-that-lies). |
| Offline app | Whether to sign with its keys, from its own decoding and its own IDLs. |
| Chain programs | Whether an authorization, a proposal approval or an execution is valid. |

A summary on either device is only as good as the IDLs it was read with. IDLs fetched from the chain were written by whoever controls the program.

## Known gaps

- **A site's blockhash outlives no QR round trip** unless the offline key has a durable nonce and is the only signer missing. A request that also waits on another outside key, or that a site already signed, stays on its blockhash.
- **Transactions prepared on one durable nonce are not tracked.** Only the first to land is valid. Nothing warns before a second is made on the same nonce.
- **Hardware wallets are not checked on devices yet**, and a Trezor Safe 7, which speaks THP, is refused ([plan-hardware-wallets.md](plan-hardware-wallets.md)). A hardware signature made on Airlock Offline goes out over QRS1 as any other.
- **A node can lie, and the online device cannot tell.** See [the threat model](browser-bridge.md#a-node-that-lies).
- **Code that ran in the window could still get something out**, through the default browser or WebRTC. What the screens show does not run as code, and a policy holds the rest. See [the threat model](browser-bridge.md#threats).
- **An approval on an offline device is taken on trust.** It signs a proposal's address, and what the proposal holds can only be what the other device says. See [What a transaction does not hold](#what-a-transaction-does-not-hold).
- **Adding what a Squads proposal holds to an approval works for one vote alone.** Devnet only, v4 vault transactions only. The member can sign with its own key, through a programmatic signer, or through a Vector account. The deployed clear signing program takes one vote with nothing else beside it, so the app does not offer it on a durable nonce (the offline round trip has to fit a blockhash's lifetime), or with an execution or a combined approval, though it builds these and reads them as pinned when a transaction carries the checks; nor for a stored message that reads lookup tables, nor for a vote of a Vector account itself, which the app's Vector wallets do not sign as: they sign as its system PDA. See [Adding what the proposal holds](#adding-what-the-proposal-holds).
- **A Squads proposal that names more accounts than one v1 transaction lists cannot be executed from this app**, somewhat more than a hundred: a v1 transaction reads no lookup tables, so the execution lists every account the stored transaction reads from tables itself. It can still be read and approved. A stored transaction whose execution needs more than 256 KiB of heap or 1.4 million compute units cannot be executed in one transaction by anyone.
- **A site on many subdomains counts as many sites** for the [limits](browser-bridge.md#limits) on what it may have waiting, though the total is capped.
- **A batch waits on its slowest transaction.** The site's blockhash is the same clock for all of them, so a batch that needs a QR round trip for one transaction usually expires before it can go back.
- **Vector is on devnet only.** The program binaries are not yet reproducible from this tree. See [vector-fork.md](vector-fork.md).
- **A seed replaced too early cannot be put back from the screens**, for an XMSS key not made from a phrase. It is kept in the record. No screen makes such a key now.
- A programmatic, Vector or Squads wallet without a fee payer set, whose authority or member is offline or Outside, has no payer. The review stops.

## Code map

| What | Where |
| --- | --- |
| Wallet kinds | `crates/wallet-core/src/wallets/record.rs` |
| Accounts: the records, adding an account and its wallets, removing, the default wallet | `crates/wallet-core/src/wallets/seeds.rs`, `seed_ops.rs` |
| A key's own wallet, the typed signer: its address, record, key and the networks it acts on | `crates/wallet-core/src/wallets/typed_signer.rs`; the dialog that adds it in `crates/app-ui-wallets/src/ui/wallets/seeds/typed_ask.rs`, its row's note and Settings facts in `kinds/typed_signer.rs` |
| The upgrade from format 3 | `crates/wallet-core/src/wallets/seed_adopt.rs`, `VaultData::upgrade` in `vault.rs`; `Document::READS` and `upgrade` in `crates/wallet-vault/src/vault.rs` |
| The key tree: an account's seed, its mark, the paths of each number | `crates/wallet-core/src/keys/derive.rs` (`Bip39Seed`), `tree_key` in `crates/wallet-core/src/wallets/vector/phrase.rs` |
| An account's keys to and from another device (kind 8) | `crates/wallet-core/src/wallets/shared_keys.rs` (`exportable_sub`, `add_seed_keys`) |
| What the chain has where a number's wallets would be | `crates/wallet-core/src/wallets/seed_status.rs` (`candidates`), `crates/wallet-flows/src/seeds.rs` (`read_status`) |
| Closing an emptied Vector wallet | `crates/wallet-flows/src/vector.rs` (`close_ready`, `close`, `CloseKeys`), `wrap_close` in `crates/wallet-core/src/wallets/relay/vector_wrap.rs`, `close_vector` and `closed_from_here` in `crates/app-ui-kit/src/actions/wallets.rs` |
| Rotating an XMSS key: with no node, from an account state, and online from this device's own read | `crates/wallet-core/src/wallets/vector_wallets/rotate.rs` (`sign_rotation`, `adopt_account_state`, `sign_rotation_from_read`), `read_account_state` and `rotate` in `crates/wallet-flows/src/vector.rs`, `rotate_online` and `send_rotation` in `crates/app-ui-kit/src/actions/wallets.rs` |
| Whose move landed: the signatures a device made that move an account on, the proof, and taking the next key fresh or restored | `crates/wallet-core/src/wallets/vector_wallets/moves.rs` (`moved_by_own_signature`, `fresh_after_move`, `move_proof`), `LeafMarks::note_move` and `install_landed_rotations` in `leaves.rs`, `moves_landed_unseen` in `leaves.rs`, `read_move_proof` in `crates/wallet-flows/src/vector.rs`, `take_landed_move`, `take_moves_before_signing`, `moves_sent_here`, `read_for_signing` in `sign_screen.rs`, `account_state_objects` and `taken_restored_text` in `crates/app-ui-kit/src/actions/wallets.rs`, `accept_state` in `crates/app-ui-kit/src/actions/sign_screen.rs`, `MoveProof` (kind 9) in `crates/qr-protocol/src/object.rs` |
| Whether an account's XMSS wallet comes in restored or asks: the chain first, then the question | `crates/wallet-core/src/wallets/vector_wallets/arrival.rs` (`xmss_arrival`, `decide_xmss_arrival`), `VaultData::open_kind_as` in `crates/wallet-core/src/wallets/seed_ops.rs`, `read_xmss_chain` in `crates/wallet-flows/src/vector.rs`, `check_xmss`, `set_up_from_here` and `open_xmss` in `crates/app-ui-kit/src/actions/wallets.rs`, `XmssQuestionModal` in `crates/app-ui-wallets/src/ui/wallets/seeds/xmss_ask.rs` |
| Signing route and fee payer | `crates/wallet-core/src/wallets/route` |
| Signer states and signing order | `crates/wallet-core/src/review/signing` |
| Proposals, and approving together | `crates/wallet-core/src/wallets/proposals` |
| One-click Sign rule | `crates/wallet-core/src/review/quick_sign.rs` |
| What Sign and the request modal offer, and when a press moves the blockhash | `crates/wallet-flows/src/offer.rs` |
| Rebuild plans, fee payer swap | `crates/wallet-core/src/wallets/adapt` |
| Rebuild against the chain, this device's XMSS count (`raise_local_leaf_floors`), building for another XMSS leaf (`rebuild_for_leaf`) | `crates/wallet-flows/src/adapt.rs`; the leaf in the transaction: `xmss_leaves` and `name_xmss_leaf` in `crates/wallet-core/src/wallets/relay/vector.rs`; the control: `BuildForLeaf` in `crates/app-ui-sign/src/ui/sign/banners.rs` |
| Routing a site's legacy or v0 request, one-time keys | `crates/wallet-flows/src/request.rs`, `crates/wallet-core/src/tx/convert.rs` |
| Edit on Build | `crates/wallet-core/src/edit` |
| Authorizations in a transaction | `crates/wallet-core/src/wallets/relay` (`submit` for the Ed25519 signer program; `vector`, `vector_sign` and `vector_wrap` for the `Verify`s and `Advance`) |
| Vector accounts: schemes and their verifiers, identities, addresses, account data, instructions, the message, XMSS | `crates/wallet-core/src/wallets/vector` |
| Programmatic signer instructions | `crates/wallet-core/src/wallets/programmatic` |
| Squads instructions, proposals | `crates/wallet-core/src/wallets/squads`, `crates/wallet-core/src/wallets/proposals` |
| What a Squads clear signing check pins | `crates/wallet-core/src/review/checked.rs` |
| Adding what a Squads proposal holds to its approval | `crates/wallet-core/src/wallets/squads/clear_sign.rs` (the check, and what the deployed program takes: `ClearSigningAccepts`), `checked_instructions` in `crates/wallet-core/src/review/checked.rs` (the build), `crates/wallet-flows/src/proposal_checks.rs` (against the chain), `check_offer` in `crates/wallet-flows/src/offer.rs` |
| Signature objects | `crates/wallet-core/src/transport/handoff.rs` |
| Sign screen actions | `crates/app-ui-kit/src/actions/sign_screen.rs`, `crates/app-ui-kit/src/actions/sign.rs` |
| Browser queue | `crates/app-core/src/bridge.rs` (`BridgeQueue`), `crates/app-requests/src/bridge` (the checks), `crates/app-desktop/src/socket.rs` (the socket) |
| Sign request modal, and the batch modal | `crates/app-requests/src/ui/bridge/sign_request.rs` |
| A batch on the Sign screen | `crates/app-ui-kit/src/state/forms/sign.rs` (`BrowserBatch`), `return_to_browser` in `crates/app-ui-kit/src/actions/sign_screen.rs`, `wallet_core::batch_steps` |
