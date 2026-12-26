# Codama dynamic client

Runtime Rust port of the TypeScript `@codama/dynamic-*` packages. Given a Codama IDL, these crates encode and decode instructions, derive PDAs, parse accounts and events, and render a human-readable display. Nothing here generates Rust source.

`wallet-core` builds and explains every instruction through `codama-dynamic-client`, and converts Anchor IDLs with `codama-nodes-from-anchor`. How the app uses IDLs is in [docs/idls.md](../../docs/idls.md).

## Crates

| Crate | TypeScript package | Role |
| --- | --- | --- |
| `codama-visitors-core` | `@codama/visitors-core` | Visitor dispatch, `NodePath`, `LinkableDictionary`, `DynamicError` |
| `codama-dynamic-codecs` | `@codama/dynamic-codecs` | `Value` and encode/decode of Codama type nodes |
| `codama-dynamic-resolution` | `@codama/dynamic-address-resolution` | Account addresses and PDAs |
| `codama-dynamic-instructions` | `@codama/dynamic-instructions` | `InstructionBuilder`, plus display and intent |
| `codama-dynamic-parsers` | `@codama/dynamic-parsers` | Identify and decode account, event, and instruction bytes |
| `codama-dynamic-client` | `@codama/dynamic-client` | `ProgramClient` facade. Start here |
| `codama-nodes-from-anchor` | `@codama/nodes-from-anchor` | Anchor IDL JSON (legacy and 0.30+) into a `RootNode` |
| `codama-dynamic-core` | `@codama/visitors-core` 2.0 | What replaces `codama-visitors-core` in the crates that move to spec 2.0. Nothing uses it yet: see [Walking spec 2.0](#walking-spec-20) |
| `codama-dynamic-codecs-v2` | `@codama/dynamic-codecs` 2.0 | What replaces `codama-dynamic-codecs`. Nothing uses it yet: see [Reading and writing with spec 2.0](#reading-and-writing-with-spec-20) |
| `codama-dynamic-parsers-v2` | `@codama/dynamic-parsers` 2.0 | What replaces `codama-dynamic-parsers`. Nothing uses it yet: see [Identifying with spec 2.0](#identifying-with-spec-20) |
| `codama-dynamic-resolution-v2` | `@codama/dynamic-address-resolution` 2.0 | What replaces `codama-dynamic-resolution`. Nothing uses it yet: see [Resolving with spec 2.0](#resolving-with-spec-20) |
| `codama-upgrade` | `@codama/upgrade` | Codama IDL JSON of spec 1.x into spec 2.0. Nothing uses it yet: see [Upgrading to spec 2.0](#upgrading-to-spec-20) |

Dependency direction: parsers and resolution depend on codecs; instructions depend on parsers, resolution, and codecs; the client depends on all of them. `nodes-from-anchor` depends only on `codama-nodes` at build time. Its dev-dependency on the client is for fixture tests. `codama-upgrade` depends on none of them, and `codama-dynamic-core` only on `codama-upgrade`, for its tests. `codama-dynamic-codecs-v2` depends on `codama-dynamic-core`; and `codama-dynamic-parsers-v2` on both; their tests also take `codama-upgrade` and the 1.x crate each replaces, to compare the two.

Node types and the error enum come from crates.io, not from this tree:

- `codama-nodes` 1.0.0
- `codama-errors` 1.0.0
- `codama-nodes-derive` 1.0.0
- `codama-syn-helpers` 1.0.0

`codama-dynamic-core` and the crates whose name ends in `-v2` are on spec 2.0: `codama-nodes`, `codama-errors` and `codama-visitors-core`, all 2.0.0-rc.0. The tests of `codama-upgrade` also take that `codama-nodes`, to check that it reads what the upgrade writes.

There is no nested Cargo workspace under `crates/codama`. Members are listed in the root `Cargo.toml`.

## Snapshot

Recorded 22 December 2026. Diff later changes against these revisions.

### TypeScript behavior

Repository: <https://github.com/codama-idl/codama>

Branch **`1.x`**, commit **`2b8b0e4cc4f5bce442f8977853d17d12c2453e0b`** (22 December 2026, `build(deps-dev): bump @solana-program/program-metadata`).

Those packages get their codecs from `@solana/codecs`, at **8.7.0** in that commit. A bump there changes behavior without changing anything the diff below shows, so read the [Kit release notes](https://github.com/anza-xyz/kit/releases) for the versions in between.

Packages this port tracks:

- `packages/dynamic-client`
- `packages/dynamic-codecs`
- `packages/dynamic-instructions` (including `src/display`)
- `packages/dynamic-parsers`
- `packages/dynamic-address-resolution`
- `packages/visitors-core`
- `packages/nodes-from-anchor`

`main` is Codama spec 2.0 and is not the baseline. Do not diff `main` into this tree until the "Future work" note on spec 2.0 is in scope. `codama-upgrade` and the crates whose name ends in `-v2` are the exceptions: they follow `packages/upgrade`, `packages/dynamic-codecs`, `packages/dynamic-parsers` and `packages/dynamic-address-resolution` on `main`, at **`a63fcda694fd736f1b152f1aab6927829ba622e0`** (14 December 2026).

```bash
git diff 2b8b0e4cc4f5bce442f8977853d17d12c2453e0b..origin/1.x -- \
  packages/dynamic-client \
  packages/dynamic-codecs \
  packages/dynamic-instructions \
  packages/dynamic-parsers \
  packages/dynamic-address-resolution \
  packages/visitors-core \
  packages/nodes-from-anchor
```

### Rust node schema

Repository: <https://github.com/codama-idl/codama-rs>

crates.io **1.0.0**. `CODAMA_VERSION` in that crate is `"1.8.0"` (`codama-nodes` `src/generated/codama_version.rs`). Checksums in the root `Cargo.lock`:

| Package | Checksum |
| --- | --- |
| `codama-nodes` | `a99dd7fd70cd32c0142d4dee00006f1f9c4374c4031356e084710f7b9da6f0c2` |
| `codama-errors` | `a9e8d0dc0593e04f0c271c35073b1fd01178c1b14eebdd745e42fd677a1e9ef4` |
| `codama-nodes-derive` | `50b7942152e9d5e0ff90b7fc94c13f3df4239831e2f9387a7b08e47293bb82d3` |

`codama-rs` publishes the IDL node schema and the visitors that *generate* IDLs from Rust programs. It does not execute an IDL. Execution lives in this directory.

The port was made against 0.13.2, which has the same 1.8 node schema. The `1.x` branch of `codama-rs` has no change to the crates after the 1.0.0 tag. A newer crates.io release is the signal to revisit `codama-nodes`, not a random commit on that repo. 2.0.0-rc.0, from its `main`, is the spec 2.0 schema: see "Future work".

## How to use

Codama IDL JSON (a document whose root is `kind: "rootNode"`):

```rust
use codama_dynamic_client::{get_instruction_display, ProgramClient, Value};
use std::collections::HashMap;

let client = ProgramClient::from_json(idl_json)?;

let instruction = client
    .method("transfer")?
    .account("source", source)
    .account("destination", destination)
    .account("authority", authority)
    .signer("authority")
    .argument("amount", 400_000u64)
    .build()?;

let parsed = client
    .parse_instruction(&instruction)?
    .expect("instruction came from this IDL");

// `accounts` is address -> encoded account bytes. Empty means nothing was fetched.
// `names` replaces those addresses in the field list only, not in the sentence.
let display = get_instruction_display(client.root(), &parsed, &HashMap::new(), &HashMap::new())
    .expect("parsed path ends in an instruction");
```

`display.intent` is the short label. `display.interpolated_intent` is the filled sentence, or `None` when a placeholder cannot be filled. `display.fields` is the fallback list.

Before rendering, ask which accounts the sentence needs and fill a dictionary:

```rust
use codama_dynamic_client::{
    get_instruction_display_from_dictionary, required_accounts_for_display, DisplayDictionary,
    DictionaryAccount,
};

let needed = required_accounts_for_display(client.root(), &parsed);
let dictionary = DisplayDictionary {
    accounts: needed
        .into_iter()
        .map(|pk| DictionaryAccount {
            address: pk.to_string(),
            data: fetch_account_bytes(&pk),
        })
        .collect(),
    names: Vec::new(),
};
let display = get_instruction_display_from_dictionary(client.root(), &parsed, &dictionary);
```

Anchor IDL JSON is not a Codama root. Convert it first. Legacy IDLs often have no program address, so pass one:

```rust
use codama_nodes_from_anchor::root_node_from_anchor;

let root = root_node_from_anchor(anchor_json)?;
let client = ProgramClient::from_root_with_program_id(root, program_id)?;
```

`ProgramClient::from_root` fails when `program.publicKey` is missing or not a pubkey. `with_program_id` overrides an address that is present.

Standalone PDAs:

```rust
let mut seeds = HashMap::new();
seeds.insert("authority".into(), Value::PublicKey(authority.to_bytes()));
let (address, bump) = client.derive_pda("myPda", seeds)?;
```

Everything is synchronous. TypeScript's async `fetch` and async resolvers are a preloaded map or a `HashMap` you pass in.

Tests that lock the wire format live in `codama-dynamic-client/tests/spl_fixtures.rs`. They rebuild SPL Token and Token-2022 instructions and compare them to vectors produced by the TypeScript client. The Token-2022 fixture is the upstream `idl.json` and includes display nodes. In debug that test takes about two minutes.

```bash
cargo test -p codama-dynamic-client -p codama-dynamic-instructions -p codama-nodes-from-anchor
```

## Upgrading to spec 2.0

`codama-upgrade` turns an IDL of spec 1.x into one of spec 2.0, JSON to JSON:

```rust
let v2 = codama_upgrade::upgrade_from_json(v1_json)?;
```

It is the first part of the move to spec 2.0. All the crates here but `codama-dynamic-core` and those whose name ends in `-v2` still read spec 1.x, and nothing in the app calls it.

It writes what upstream writes, except where noted here:

- **A dotted argument is a path.** The display here reads `argumentValueNode("args.decimals")` as the field `decimals` of `args`, and spec 2.0 has that path. Upstream refuses the dot, and with it `squads-multisig.json` and `squads-smart-account.json`.
- **A 64-bit number keeps every digit.** JavaScript rounds a number past 2^53 as it reads the file, so upstream writes `u64::MAX` as `18446744073709551616`.
- **A node it does not know is an error**, as is a missing or misplaced attribute. Upstream drops some of these silently.
- **`dependsOn` has no set order.** It lists the same inputs as upstream, which has them in the order of the file's attributes.
- **An IDL cannot make it run away.** One that nests more than `MAX_DEPTH` levels deep is refused, and so is one that takes more than `MAX_STEPS` of work.

An upgrade is refused with `ConflictingProvidedKey`, as upstream does, when the default of an argument would be provided under a name something else in the instruction already uses. An amount could otherwise be scaled by the wrong decimals.

`tests/fixtures` holds upstream's own fixtures, and `upstream-cases.json` every node its unit tests convert, each put into a whole IDL, with what upstream makes of it.

## Walking spec 2.0

Upstream publishes its own `codama-visitors-core` for spec 2.0, so there is no port of it to keep here. It has the visitors, `NodePath`, `NodeStack` and `LinkableDictionary` of the crate of that name in this tree. That one stays until the last crate that reads spec 1.x has moved.

A crate that moves depends on `codama-dynamic-core`, not on upstream's crate. It exports what is safe on an IDL written by anybody, and adds:

- `DynamicError`, over upstream's 2.0 errors. A link that leads nowhere and a node of the wrong kind are upstream's errors now.
- `TypeLimits`, which holds a walk to `MAX_TYPE_DEPTH` and `MAX_TYPE_NODES`. Upstream's visitors have no hook before each type, so a visitor opens each type itself.
- `resolve_type_path` with a limit on segments and on links. Upstream's compares each link it follows with all those before it, at every segment. `resolve_type_path_within` also tells a caller that resolves many what each one costs.
- `ProvidedScope` with a limit on what a value grows to (`MAX_RESOLVED_NODES`, `MAX_RESOLVED_DEPTH`). Upstream's replaces an injection with a copy of the provided value, whose injections are replaced in turn: a file of 3 KB made 4 MB, and ten times more for each instruction nested in it.

It leaves out `get_instruction_data_fields`, `get_resolved_instruction_inputs` and `has_defined_type_finite_value`, which recurse at each link and overflow the stack on a long chain of types.

Two differences to know when moving a crate:

- **A path borrows the tree.** `NodePath<'a>` holds references, where the one here holds copies, so what keeps a path keeps the root alive too.
- **Programs of one name are one program** to upstream's `LinkableDictionary`, as in TypeScript. The one here takes the last of them.

## Reading and writing with spec 2.0

`codama-dynamic-codecs-v2` turns bytes into values and back with the types of spec 2.0. It has its name because a workspace cannot hold two packages of one name: it takes the name of `codama-dynamic-codecs` once the last crate that uses that one has moved.

`get_node_codec` makes the codec of the node at the end of a path, `get_value` the value of a value node, and `get_constant_bytes` the bytes of a constant. `Constants` gives the bytes of many, all within the limit on one, and `Evaluator` does so for a caller that goes through an IDL on its own. `get_node_codec_with_defaults` is given the defaults that no codec can work out. What changes for a crate that moves:

- **A codec borrows the tree**, as a path does, and is given the `LinkableDictionary` rather than making one each time.
- **An enum value has its data as it is** (`Value::Enum { variant, data }`), not in a struct, and the variant's name as the IDL has it, not in Pascal case.
- **A field that is `omitted` always writes its default**, whatever value it is given. The 1.x crate writes the value.
- **A hidden constant is checked** when it is read, as in Kit. The 1.x crate reads past it, whatever is there.
- **A type may hold itself.** The bytes then decide how deep a value goes, up to `MAX_DEPTH`.
- **An instruction without data** reads as a struct without fields.

It reads and writes what upstream does, except where noted here. The gotchas below on odd base16, integers, sentinels and remainder collections hold for it too.

- **Values only.** Upstream can also return each value with the node it was read with, and format it. That is left for the crates that explain an instruction.
- **What would be lost is an error.** A value longer than its fixed size is not cut to it. Text that is not UTF-8 is refused, and NULs are taken off only at the end of a text of fixed size. A list or a value that holds the sentinel that ends it is refused, and so are an item that takes no bytes in a list without a count, a set with an item twice and a map with a key twice.
- **Bytes that are cut short are an error**, where Kit reads a list or an option with nothing left as empty. A `shortU16` longer than its value needs is refused.
- **Any flag but 0 is true.** Kit takes only 1.
- **A type without end gets a codec**, which can neither read nor write. Upstream refuses to make one.
- **An IDL, or bytes, cannot make it run away.** Beside the limits of `codama-dynamic-core`, one read, one write or the making of one codec goes at most `MAX_DEPTH` calls deep, counts its work, and writes at most `MAX_ENCODED_BYTES`.

`tests/fixtures/upstream-cases.json` holds every codec upstream's own tests make, with what they read and write. `tests/shipped.rs` upgrades every IDL that ships and compares this crate with `codama-dynamic-codecs` on each account, instruction, event and type. `tests/hostile.rs` runs what could run away on a stack of 1 MiB.

## Identifying with spec 2.0

`codama-dynamic-parsers-v2` finds which account, event or instruction some bytes are, and reads them. A `Parser` holds an IDL and its links: `identify`, `parse` and `parse_instruction` are upstream's functions of those names, `matches` is `matchesAccountData`, and `parse_as` and `filters` are `parse_account_data_as` and `account_data_filters` of the 1.x crate. What changes for a crate that moves:

- **The program counts.** `parse_instruction` looks only in the programs with the address of the instruction's, and finds nothing when the IDL has none. An IDL used for a program at another address has to be given that address first. Bytes without an address are looked for in every program of the IDL, the main one first. The 1.x crate looks in the main one, and never at the address.
- **An account has a name only when it is certain.** Under `omitted`, those after an optional account that is left out move up, so the crate goes through every way to place them, by role where that tells, and names what they all agree on. The rest are `Unidentified`. The 1.x crate names them by position.
- **No strategy means `programId`**, as upstream has it. The 1.x crates take it to mean `omitted`. Of the IDLs that ship with optional accounts, only `phoenix-eternal.json` and `phoenix-eternal-beta.json` leave it out.
- **An account left out by the program's address is `LeftOut`**, not named. Upstream drops it from what it returns. Here `accounts` has every account the instruction passes, in its order.
- **A discriminator may be deep in the data**, such as `header.kind`, and its value may be one the instruction provides.

Bytes that are identified and then cannot be read are an error, as in the 1.x crate. Upstream gives nothing for them, as for bytes it does not know.

One identification takes no more work, over all the discriminators it tries, than making one codec may. An instruction with more than about a million pairs of a named account and one it passes is refused.

`tests/fixtures/upstream-cases.json` holds the calls upstream's own tests make, with what they find. `tests/shipped.rs` compares this crate with `codama-dynamic-parsers` on every IDL that ships.

## Resolving with spec 2.0

`codama-dynamic-resolution-v2` works out the addresses of an instruction's accounts. A `Resolver` is made for the instruction at the end of a path and given what somebody provides: `resolve_accounts` is upstream's `resolveInstructionAccountAddress` for each account, `resolve_defaults` is `resolveInstructionDataDefaultValues`, and `reads_account_data` and `resolve_standalone_pda` are the functions of those names. What changes for a crate that moves:

- **An optional account is left out only when asked.** One without a default that is neither provided nor `left_out` is an error. The 1.x crate leaves it out by itself.
- **No strategy means `programId`**, as for the parsers.
- **A condition without a value asks whether something is there.** `false` and 0 are. The 1.x crate takes them to be nothing, and takes an account that cannot be resolved for one that is not there, where this is an error.
- **A link leads where it says.** A PDA belongs to the program that defines it, and `programLinkNode` is the address of that program. The 1.x crate uses the main program's for both.
- **A `programId` seed is written with its type**, like any other, so that has to be one that takes an address.
- **There are no resolvers and no injected map.** Spec 2.0 has no resolver nodes: the caller works such an address out and provides it. Injected values come from the instruction's `provides`.
- **A default can read what another account holds.** Nothing is fetched here: `AccountDataNotLoaded` has the address that is needed. Give what it holds with `account_data` and ask again. It is read as the account the IDL links to, as upstream does, without a look at its owner or its discriminator. Those are for the caller to check before anybody signs what comes of it.

It finds what upstream does, except where noted here:

- **A bump can be a default.** `accountBumpValueNode` is the bump of a derived account, and an error when the account is provided at another address. Upstream does not support it.
- **An option that holds nothing is not there** for a condition, wherever it comes from. Upstream takes a default of `noneValueNode` for something.
- **What is not used is not an error.** Upstream refuses a default in which any injection is not provided, a branch that is not taken included.
- **Seeds that no address can have are an error**: more than 15, or one over 32 bytes. The 1.x crate panics at them.
- **An IDL cannot make it run away.** One call takes no more work than making one codec may, shares `MAX_DEPTH` with the codecs it uses, and works each account out once.

`tests/fixtures/upstream-cases.json` holds the calls upstream's own tests make, with what they find. `tests/shipped.rs` compares this crate with `codama-dynamic-resolution` on every IDL that ships.

## What this port does not include

Left on the TypeScript side on purpose:

- Codama spec 2.0 (the `main` branch node schema).
- `generate-client-types` and the other code-generation CLIs.
- Superstruct validators. Callers pass a typed `Value`.
- Extra `visitors-core` helpers: byte-size visitors, debug strings, node selectors.
- The `nodes-from-anchor` `defaultVisitor` pipeline (PDA extraction, fixed account sizes, argument flattening). The raw tree is enough to encode, decode, and build.
- Decoded-node formatters that were still on unmerged TypeScript branches when 1.x was snapshotted.

Display never changes signed bytes. Codecs walk the type tree and ignore display nodes. `skip: always` removes a member from the field list only.

The display carries three things the TypeScript one does not, for a reader that writes bytes its own way or lists everything: a field's `raw` bytes when its type is a byte string (`bytes`, or an array of plain `u8`), the members a `skip` leaves out of `fields` (`hidden`), and which accounts it leaves out (`hidden_accounts` by name, `hidden_remaining` by address).

## Future work

- Spec 2.0, once an IDL we need is `version: "2.0.0"`. `codama-nodes` 2.0.0-rc.0 on crates.io speaks that schema and reads no 1.x file, so 1.x IDLs that people import and programs publish go through `codama-upgrade` first. The codecs, the parsers and the resolution of addresses are done, as the crates whose name ends in `-v2`. What is left is to move the two other dynamic crates and the Anchor converter, and to convert the IDLs that ship. Until then, keep diffing `1.x`.
- Anchor v00 `kind: "programId"` seeds. The runtime encoder writes a `programIdValueNode` as the raw 32-byte derivation program id. `codama-nodes-from-anchor`'s v00 converter still drops the whole PDA when it sees that seed, so a converted legacy IDL will not derive it.
- `accountFieldValueNode` as an *argument default* while building a transaction. Display can decode a preloaded account. The encoder still returns an error (`account field requires fetched account data`) and will not put fetched data into the signed instruction.
- Anchor v01 PDA seeds whose `path` contains a dot (`a.b`). The converter skips that account's default instead of emitting a nested read.
- Name substitution inside the interpolated sentence. Names from `DisplayDictionary` apply to the field list. The sentence stays base58, matching the TypeScript interpolator.

## Gotchas

**A missing amount scale drops the whole sentence.** If an amount's decimals or unit cannot be resolved, the field text is `"<integer> (raw)"` and `interpolated_intent` is `None`. Fall back to `fields`. Omitted decimals means scale 0, not "unknown": Token-2022 `transfer` has unit `"base units"` and no decimals, so `400000` renders as `400000 base units`.

**`whenInjected` hides a member only after the injection resolves.** `transferChecked` hides `decimals` because `provides` points that injection at the `decimals` argument, which is already in the instruction data. If the injection is an `accountField` and those bytes were not preloaded, the member stays visible and the amount is degraded. `required_accounts_for_display` lists the account either way.

**Only `accountField` triggers a fetch.** A plain account reference in the sentence is the address already on the instruction. It does not need account data. An `accountField` with no `path` is still listed (the account would be fetched) but it does not become a scalar, so the injection does not count as resolved.

**`programId` seeds are raw address bytes.** A constant PDA seed of type `programIdValueNode` is the 32-byte program id used for `find_program_address` (the PDA's program id when set, otherwise the instruction's program). The seed's declared type codec is not used. Literal seeds such as an ASCII prefix are encoded with that codec, as before.

**The v00 converter and the runtime disagree about `programId`.** See "Future work". Do not "fix" a converted IDL by assuming the PDA is merely missing a seed; the converter deleted the PDA.

**Optional accounts and signers are not booleans.** `is_optional` is `Option<bool>`. `IsSigner` is `True`, `False`, or `Either`. For remaining accounts, `Either` matches every meta. Non-final groups take metas whose signer flag matches; the last group takes whatever is left. Those metas are `ParsedInstruction.remaining_accounts`, the accounts after the named ones. Named pairing is by position, with one exception: under the `omitted` strategy (or none), an instruction that is short by exactly its optional accounts left every one of them out, so the names go to the others. Short by fewer, nothing says which were left out, and the pairing stays by position.

**An optional account left out under `programId` is left out of the fields.** Under the `programId` strategy the program's own address stands in the position of an optional account the instruction does not pass. The field list skips an optional account whose address is the program's, rather than label the program as that account. A `${accounts.…}` placeholder for it still fills with the address.

**The v01 converter leaves `optionalAccountStrategy` unset, and unset reads as omitted.** In TypeScript an unset strategy defaults to `programId`, which is what Anchor 0.30 does. Here the resolver and the display treat unset as `omitted`, so an IDL converted from a v01 Anchor IDL with optional accounts must set `programId` itself (the Jupiter file in the IDL pack does).

**Skipped display members are still signed, and the sentence may still name them.** `initializeMint` hides the rent sysvar from the field list. The builder still puts that account on the instruction. A `${data.tag}` placeholder is filled even when that argument is `skip: always`.

**Injected values have two maps.** `InstructionBuilder::inject` / `AddressResolver::inject` supply values while *building*. Display `provides` on the instruction node supply values while *rendering*. A display injection does not change encoded bytes. Build-time lookup order is the inject map, then the node's fallback, then `InjectedValueMissing`.

**Account bumps are available only after account resolution.** The builder derives accounts before it encodes arguments, so an omitted `accountBump` argument can read the bump. `create_account_metas` does not take the inject map.

**Decoded `Value` is not the Kit shape.** Options are `Value::Option`, not `{ __option: "Some" }`. Enums are `Value::Enum { variant, fields }`. Variant names are pascal-cased by uppercasing the first character only (`closeAccount` becomes `CloseAccount`). A struct field named `__kind` is also accepted when formatting. Public keys are `[u8; 32]` and render as base58.

**`CamelCaseString` lowercases and camel-cases in its constructor.** `"my_value"` becomes `"myValue"`. Read it with `as_str()`. It derefs to `String`, so `Display` is the stored camelCase text, not the original spelling. IDL names that are already camelCase stay as they are.

**Account-field decoding needs a root-relative path.** The parsed instruction path must start at the `RootNode`. The account's `accountLink` is resolved with `LinkableDictionary` against that path, then `get_node_codec` decodes the preloaded bytes. A failed link or a failed decode is "no value", not a hard error, so display degrades instead of failing the render.

**Dates and durations do not use `chrono`.** Instants are UTC `YYYY-MM-DDTHH:MM:SS.mmmZ`. Years outside 0..=9999, a zero `ticksPerSecond`, or a non-integer fall back to the raw number and do not mark the sentence degraded. Durations are `HH:MM:SS` (hours may exceed 24). A negative duration falls back to the raw number. Amount scaling is integer-only; a fractional number, or more than 80 decimals, is degraded.

**Odd-length base16 is an error.** Kit encodes `abc` as `[0xab, 0x0c]`, guessing where the missing digit goes. `decode_bytes` refuses it, so a wallet does not sign a guess.

**An integer its format cannot hold is an error.** That covers the lengths and counts written before a value, and a length, count or enum index read that no input can have. A float is written as an integer only when it is whole; Kit truncates it in the formats up to 32 bits.

**A sentinel holds at least one byte.** An empty one is refused when the codec is built: it ends every value before its first byte.

**A remainder collection needs items that consume bytes.** A zero-size item is rejected when the codec is built, as in Kit. Kit does not catch a variable-size item that consumes nothing, and would loop on it; here the decode fails.

**String slices count chars, like JavaScript `String.slice`.** They are not byte offsets.

**An IDL cannot make a codec run away.** The IDL may come from the chain, written by whoever controls the program. A codec visits at most `MAX_TYPE_NODES` type nodes, `MAX_TYPE_DEPTH` deep, links followed, and reads at most `MAX_EMPTY_ITEMS` list items that consume no bytes. One identification reads at most `MAX_LINKED_DISCRIMINATORS` discriminators whose type links elsewhere. Past any of these it fails, so a caller reads the instruction raw. Kit has none of them: a type that links to itself overflows its stack.

**Nor can an Anchor IDL make the converter run away.** A generic type of the 0.30 spec is expanded in place, once for each use, so a few lines can describe a type without end (`Node<T>` holding `Option<Node<T>>`) or one that doubles at each level. `codama-nodes-from-anchor` converts a type at most `MAX_TYPE_DEPTH` levels deep, templates expanded, expands templates at most `MAX_GENERIC_EXPANSIONS` times in one IDL, fills in at most `MAX_GENERIC_ARGUMENT_NODES` JSON values of generic arguments, and builds at most `MAX_GENERIC_EXPANDED_NODES` types inside templates, every field counted: a template of a thousand plain fields used four thousand times is few expansions and a gigabyte of nodes. Past any of these the whole file is refused (`GenericExpansionLimit`, `TypeTooDeep`). A generic argument is read in the scope it is written in: `Price<T>` inside `Prices<T>` is given the outer `T`, already filled in.

**Identification misses return `None`, not an error.** `parse_instruction` and `parse_*_data` return `Ok(None)` when no discriminator matches. `get_instruction_display` returns `None` when the path does not end in an instruction node. A program whose only candidate of the kinds asked for has no discriminators (memo v4's one instruction) is the match for any bytes, as in TypeScript; the bytes may still fail to decode.

**Large IDLs are slow in debug.** Parsing the Token-2022 fixture dominates `spl_fixtures`. Display metadata does not change the wire bytes those vectors check.

**`serde_json` errors are not `DynamicError` directly.** `ProgramClient::from_json` maps them through `codama_errors::CodamaError`, which `DynamicError` then wraps. `?` does not chain two `From` impls.

**Do not re-run a blind rename of `PdaValue`.** An earlier edit turned `N::PdaValue` into `N::PdaValuePda`. The node enum variant is `PdaValue`; `PdaValuePda` and `PdaValueProgramId` are the inner program-id and PDA choices.

**`DisplayField::bytes` is not in the TypeScript display.** A field whose type is `bytes`, or an array of plain `u8`, carries its length, so a reader can show a long one by it (Review and Sign does, past 64 bytes). It is set from the type, never from the text: a string of hex digits or an array of wider numbers has none.
