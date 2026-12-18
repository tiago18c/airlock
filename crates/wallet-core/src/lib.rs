//! UI-agnostic Solana wallet domain.
//!
//! Dioxus (or any other front end) should call these types rather than owning
//! address-book rules, wallet records, or transaction building itself. Sealing
//! the vault is in `wallet-vault`, and the node client in `wallet-rpc`.

pub mod book;
mod chain;
mod cluster;
pub mod edit;
mod error;
pub mod explorer;
pub mod idl;
mod ids;
pub mod keys;
mod limits;
mod market;
pub mod migrate;
mod phrase;
pub mod portfolio;
pub mod program_code;
pub mod review;
pub mod spl;
pub mod template;
pub mod token_plan;
pub mod transport;
pub mod tx;
pub mod typed_tx;
mod units;
pub mod wallets;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod layers;
#[cfg(test)]
mod typed_tx_golden_tests;

// Every group is public, and the root names everything in them, so
// `wallet_core::X` and `wallet_core::<group>::X` are the same item. Modules
// whose functions need their module's name to make sense, such as `stake`
// and `squads`, are reached as `wallet_core::stake::X`, and so are the
// parts of a template (`wallet_core::template::expand`). The lists are
// written out, not globbed, so the public surface reads here, and an item
// can move between modules without its root name changing.
pub use book::{
    connect_choice, current_first, program_display_name, reconnect_accounts, AddressBook,
    AddressBookFile, AddressEntry, AddressKind, AddressPlace, BookGroupInfo, BookRow, Category,
    Cluster, ConnectChoice, Connections, Described, Directory, Fact, Group, HoldingSummary,
    Holdings, HoldingsStore, KnownCluster, Origin, SiteGrant, TokenFlag, TokenHolding, WalletSort,
    Workspace, WorkspaceStore, DEFAULT_AUTO_LOCK_SECS, DEVNET_GENESIS, LOCAL_GROUP_ID,
    LOCAL_RPC_URL, MAINNET_BETA_GENESIS, TESTNET_GENESIS,
};
#[cfg(not(target_arch = "wasm32"))]
pub use idl::DirIdlBodies;
pub use idl::{
    anchor_idl_account_data, anchor_idl_address, build_idl_instruction, builtin_idl,
    idl_bytes_from_anchor_account, idl_bytes_from_program_metadata, idl_instruction_form,
    idls_from_pack, inspect_idl, outline_idl, pinned_program, pretty_idl,
    program_metadata_account_data, program_metadata_idl_address, sha256_bytes, trailing_option_gap,
    trailing_option_message, word_simulation_error, BuiltinIdl, CatalogView, EmbeddedIdl,
    IdlAccountField, IdlAccountSource, IdlAccountUse, IdlArgField, IdlArgKind, IdlArgOutline,
    IdlArgScale, IdlBodies, IdlBuildFailure, IdlBuildInput, IdlBundleReport, IdlCatalog,
    IdlChainSource, IdlCheck, IdlDraft, IdlError, IdlErrorOutline, IdlFieldOutline, IdlForm,
    IdlIxOutline, IdlNamed, IdlNetwork, IdlOrigin, IdlOutline, IdlPackError, IdlPdaOutline,
    IdlRecord, IdlSource, IdlSpec, IdlStore, IdlVariant, InspectedIdl, MemoryBodies, NoIdls,
    PinnedProgram, BUILTIN_IDLS, ED25519_SIGNER_PROGRAM_ID, MAX_IDL_BYTES, PINNED_PROGRAMS,
};
pub use idl::{
    base64_text, hex_dump, inspect_account, AccountHeader, AccountReading, InspectedAccount, Leaf,
    ValueNode, SHOWN_BYTES,
};
pub use keys::{
    concrete_path, derive_batch, new_phrase, path_has_wildcard, secret_seed_from_import,
    sub_account_of, sub_account_path, Bip39Seed, DerivedAccount, KeypairSigner, MlDsa44Signer,
    TypedSigners, WalletSigner, DERIVE_BATCH, ML_DSA_44_PRIVATE_KEY_LEN, SOLANA_PATH_TEMPLATE,
};
pub use phrase::{Part, Phrase};
pub use review::{
    approval_shape, batch_steps, blind_in, blind_in_carried, blocks_left, blocks_left_after,
    borrowed_idls_in, borrowed_idls_note, carrying_stored, checked_in, checked_instructions,
    context_is_for, context_note, context_note_for, context_note_with, display_accounts,
    display_note, explain_instructions, explain_transaction, explain_with_note, format_countdown,
    keys_asked_for, missing_catalog_programs, next_step, note_supplies_accounts,
    only_simulate_and_sign, plain_approval, quick_sign, quick_sign_in, read_clock, risks_in,
    risks_in_carried, risks_told, risks_told_carried, seconds_left, sign_locally, sign_locally_in,
    sign_locally_in_with, sign_steps, signing_status, signing_status_in, squad_state_in,
    stored_content_in, stored_for_later, stored_in, tx_lifetime, ApprovalShape, AuthorizingKey,
    BlindApproval, CheckedApproval, CheckedUpgrade, ClockReading, ContextPinMatch, DisplayNote,
    ExplainedIx, ExplainedTx, IdlAccountLine, IdlExplanation, IdlField, IdlPinStatus, InnerKind,
    InnerMessage, IxPlace, LocalKeys, LocalSigning, NextKey, NextSignature, OpenApproval,
    PinnedVote, PlainApproval, ProgramLine, QuickSign, RunsAs, SignFinish, SignStep,
    SignStepInputs, SignStepKind, SignStepState, SignerKey, SignerLine, SignerRole, SignerState,
    SigningStatus, SimulationStage, StoredContent, StoredTarget, TxLifetime, V4Vote,
    FRESH_BLOCKHASH_BLOCKS, SECONDS_PER_BLOCK,
};
/// Typed signatures of a v2 transaction (SIMD-0759), from the SDK crate that
/// defines them.
pub use solana_typed_signature::{
    SignatureScheme, TypedSignature, TypedSignatures, ML_DSA_44_PUBLIC_KEY_BYTES,
    ML_DSA_44_SIGNATURE_BYTES,
};
pub use template::{builtin_template, BuiltinTemplate, Template, TemplateError, BUILTIN_TEMPLATES};
pub use transport::{protocol, signature_objects, signed_by, SignatureObject};
pub use tx::site_message;
pub use tx::{
    apply_local_signatures, compile_draft, compile_draft_for_signers, compile_for_signers,
    compile_probe, compile_probe_for_signers, compile_v1, compile_v1_budget, decode_landed,
    decode_transaction, decode_v1_like_transaction, decode_v1_transaction, insert_signature,
    insert_typed_entry, insert_typed_signature, lookup_tables_needed, onto_nonce,
    parse_lookup_table_addresses, parse_wire, renew, runtime_default_cu_limit, simulate,
    sol_transfer, tables_from_loaded, to_v1, to_v1_for_signers, to_v1_swapping, to_v1_with,
    CompiledTx, ComputeBudgetSpec, ConvertError, Converted, DecodedAccount, DecodedSigner,
    DecodedTx, LimitFrom, Limits, LookupTables, NonceSpec, RawInstruction, SignatureSlot, TxBudget,
    TxFormat, TxSettings, WireView, LAMPORTS_PER_SIGNATURE, LOOKUP_TABLE_META_SIZE,
};
pub use tx::{change_for, landed_accounts, landed_balances, LandedChange, TokenDelta};
pub use typed_tx::{scheme_name, SignerDescription};
pub use wallets::seed_status;
pub use wallets::typed_signer::{
    self, cannot_act_note, typed_scheme, typed_signer_address, typed_signers_of, TypedKey,
    TypedSignerError, TypedSignerFacts, TYPED_SIGNER_PROPOSAL, TYPED_SIGNER_SCHEMES,
};
pub use wallets::{
    acting_wallet, adapt, enroll, enroll_noting, hardware, name_offline_wallet, name_signers,
    offline_nonce, programmatic, proposals, refill, refresh_targets, refuse_payer_not_taken, relay,
    shareable_accounts, shared_keys, signer_of, signing_route, squads, stake, vector, Authority,
    DeviceSeen, EnrollError, HardwareVendor, KeyPhrase, NewSigner, OfflinePath, Protocol,
    PublicBytes, RosterError, RouteError, RouteStep, ShareableAccount, SigningRoute, Vault,
    VaultData, VectorSettings, WalletClass, WalletKind, WalletListStore, WalletRecord,
    WalletSummary,
};
pub use wallets::{
    default_label, follow_in_book, key_kinds, key_order, number_label, of_no_number, sub_label,
    Relabelled, SeedWallets, SEED_SCHEMES,
};
pub use wallets::{first_offered, offer, Offer, Offered};
pub use wallets::{BadVersion, PathScheme, Version, PATH_SCHEMES};
pub use wallets::{SchemeKey, SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};

pub use chain::{
    parse_nonce_account, AddressSignature, ChainSnapshot, ConfirmationLevel, DiscoveredNonce,
    DiscoveredTokenAccount, LandedTx, Lifetime, RawAccount, SignatureStatus, SolanaRpc,
    TokenBalanceChange,
};
pub use codama_dynamic_client::{IntentBody, IntentSpan, IntentValue, ScaleSource};
pub use error::{
    BookFileError, BuildError, DecodeError, DeriveError, RpcError, SignError, VaultError,
};
pub use ids::{
    short_pubkey, BadTxId, SeedId, TxId, WalletId, ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
    ASSOCIATED_TOKEN_PROGRAM_ID, COMPUTE_BUDGET_PROGRAM_ID, MEMO_PROGRAM_ID, NATIVE_MINT,
    NATIVE_MINT_2022, STAKE_PROGRAM_ID, SYSTEM_PROGRAM_ID, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
};
/// The most bytes of a v1 transaction. The SDK no longer keeps the limits of
/// one: they are in `limits`.
pub use limits::MAX_TRANSACTION_SIZE;
pub use solana_instruction::Instruction;
/// The version byte of a v1 transaction, from the crate that defines it.
pub use solana_message::v1::V1_PREFIX;
/// The most bytes of a v2 transaction, and its version byte.
pub use solana_message::v2::{MAX_TRANSACTION_SIZE as MAX_V2_TRANSACTION_SIZE, V2_PREFIX};
pub use solana_signature::SIGNATURE_BYTES;
pub use units::{format_sol, format_token_amount, group_thousands, parse_amount, LAMPORTS_PER_SOL};
pub use wallet_vault::{
    password_problem, LoadProblem, MemoryStore, PasswordChange, SealKey, SecretBytes, SecretString,
    Unlocked, Unlocking, VaultStore,
};

#[cfg(not(target_arch = "wasm32"))]
pub use wallet_vault::FileStore;
