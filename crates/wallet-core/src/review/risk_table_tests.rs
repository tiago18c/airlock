//! Every instruction of the programs a wallet lives by, and what was decided
//! of it. An IDL brought up to date with an instruction nobody looked at fails
//! here, by name, before it can pass for harmless.

use super::*;
use crate::fixtures::shipped_programs;
use crate::ids::{
    ASSOCIATED_TOKEN_PROGRAM_ID, SQUADS_SMART_ACCOUNT_PROGRAM_ID, SQUADS_V4_PROGRAM_ID,
};
use crate::review::carriers::{carries, Carried};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// Does what its sentence says and no more, or moves what the sentence
    /// names.
    Harmless,
    /// Hands over control, or says yes to what the transaction does not hold.
    Risk,
    /// Carries others, so it counts as unread until they are opened, and is
    /// judged by them.
    Carrier,
    /// Both: it hands over control, and what it carries is not opened.
    RiskAndCarrier,
    /// A gap known and left: it stores a change to a multisig, such as a new
    /// member. The change is opened and shown, but storing it is told as no
    /// risk, whatever the change. Its approval in another transaction is.
    StoredChange,
    /// A gap known and left: it hands over control, of something that only the
    /// program's own makers hold.
    MakersOnly,
}
use Decision::*;

type Decided = &'static [(Decision, &'static [&'static str])];

const SYSTEM: Decided = &[
    (
        Harmless,
        &[
            // Both fail on an account that holds SOL.
            "createAccount",
            "createAccountWithSeed",
            "transferSol",
            "transferSolWithSeed",
            "advanceNonceAccount",
            "withdrawNonceAccount",
            "initializeNonceAccount",
            "upgradeNonceAccount",
        ],
    ),
    (
        Risk,
        &[
            "assign",
            "assignWithSeed",
            "allocate",
            "allocateWithSeed",
            "authorizeNonceAccount",
            "createAccountAllowPrefund",
        ],
    ),
];

const STAKE: Decided = &[
    (
        Harmless,
        &[
            "initialize",
            "initializeChecked",
            "delegateStake",
            "split",
            "merge",
            "withdraw",
            "deactivate",
            "deactivateDelinquent",
            "getMinimumDelegation",
            // Between stake accounts of the same authorities.
            "moveStake",
            "moveLamports",
        ],
    ),
    (
        Risk,
        &[
            "authorize",
            "authorizeWithSeed",
            "authorizeChecked",
            "authorizeCheckedWithSeed",
            "setLockup",
            "setLockupChecked",
        ],
    ),
];

const LOADER: Decided = &[
    (
        Harmless,
        &[
            "initializeBuffer",
            "write",
            "deployWithMaxDataLen",
            "extendProgram",
        ],
    ),
    (
        Risk,
        &["upgrade", "setAuthority", "setAuthorityChecked", "close"],
    ),
];

const TOKEN: Decided = &[
    (
        Harmless,
        &[
            "initializeMint",
            "initializeMint2",
            "initializeAccount",
            "initializeAccount2",
            "initializeAccount3",
            "initializeMultisig",
            "initializeMultisig2",
            "initializeImmutableOwner",
            "transfer",
            "transferChecked",
            "revoke",
            "mintTo",
            "mintToChecked",
            "burn",
            "burnChecked",
            "closeAccount",
            "freezeAccount",
            "thawAccount",
            "syncNative",
            "getAccountDataSize",
            "amountToUiAmount",
            "uiAmountToAmount",
            "withdrawExcessLamports",
            "unwrapLamports",
        ],
    ),
    (Risk, &["approve", "approveChecked", "setAuthority"]),
    (Carrier, &["batch"]),
];

/// What Token-2022 has beside all of [`TOKEN`].
const TOKEN_2022: Decided = &[
    (
        Harmless,
        &[
            "transferCheckedWithFee",
            "reallocate",
            "createNativeMint",
            // What a new mint is set up with.
            "initializeMintCloseAuthority",
            "initializeTransferFeeConfig",
            "initializeConfidentialTransferMint",
            "initializeDefaultAccountState",
            "initializeNonTransferableMint",
            "initializeInterestBearingMint",
            "initializePermanentDelegate",
            "initializeTransferHook",
            "initializeConfidentialTransferFee",
            "initializeMetadataPointer",
            "initializeGroupPointer",
            "initializeGroupMemberPointer",
            "initializeConfidentialMintBurn",
            "initializeScaledUiAmountMint",
            "initializePausableConfig",
            "initializePermissionedBurn",
            "initializeTokenMetadata",
            "initializeTokenGroup",
            "initializeTokenGroupMember",
            // What the authority of a mint sets, and keeps the authority.
            "setTransferFee",
            "updateConfidentialTransferMint",
            "updateDefaultAccountState",
            "updateRateInterestBearingMint",
            "updateTransferHook",
            "updateMetadataPointer",
            "updateGroupPointer",
            "updateGroupMemberPointer",
            "updateMultiplierScaledUiMint",
            "rotateSupplyElgamalPubkey",
            "updateConfidentialMintBurnDecryptableSupply",
            "pause",
            "resume",
            "updateTokenMetadataField",
            "removeTokenMetadataKey",
            "emitTokenMetadata",
            "updateTokenGroupMaxSize",
            "approveConfidentialTransferAccount",
            "enableHarvestToMint",
            "disableHarvestToMint",
            // Fees withheld in accounts and mints.
            "withdrawWithheldTokensFromMint",
            "withdrawWithheldTokensFromAccounts",
            "harvestWithheldTokensToMint",
            "withdrawWithheldTokensFromMintForConfidentialTransferFee",
            "withdrawWithheldTokensFromAccountsForConfidentialTransferFee",
            "harvestWithheldTokensToMintForConfidentialTransferFee",
            // An owner's own account.
            "enableMemoTransfers",
            "disableMemoTransfers",
            "enableCpiGuard",
            "disableCpiGuard",
            "configureConfidentialTransferAccount",
            "configureConfidentialTransferAccountWithRegistry",
            "emptyConfidentialTransferAccount",
            "enableConfidentialCredits",
            "disableConfidentialCredits",
            "enableNonConfidentialCredits",
            "disableNonConfidentialCredits",
            "applyConfidentialPendingBalance",
            // Moved, minted or burned.
            "confidentialDeposit",
            "confidentialWithdraw",
            "confidentialTransfer",
            "confidentialTransferWithFee",
            "confidentialMint",
            "confidentialBurn",
            "applyConfidentialPendingBurn",
            "permissionedBurn",
            "permissionedBurnChecked",
            "permissionedConfidentialBurn",
        ],
    ),
    (
        Risk,
        &[
            "updateTokenMetadataUpdateAuthority",
            "updateTokenGroupUpdateAuthority",
        ],
    ),
];

const ASSOCIATED_TOKEN: Decided = &[(
    Harmless,
    &[
        "createAssociatedToken",
        "createAssociatedTokenIdempotent",
        "recoverNestedAssociatedToken",
    ],
)];

const SQUADS_V4: Decided = &[
    (
        Harmless,
        &[
            "programConfigInit",
            "programConfigSetMultisigCreationFee",
            "programConfigSetTreasury",
            "multisigCreate",
            "multisigCreateV2",
            // Where rent goes, and less that can be spent.
            "multisigSetRentCollector",
            "multisigRemoveSpendingLimit",
            "transactionBufferClose",
            // An empty batch. What is added to it is a carrier.
            "batchCreate",
            "proposalCreate",
            "proposalActivate",
            "proposalReject",
            "proposalCancel",
            "proposalCancelV2",
            "spendingLimitUse",
            "configTransactionAccountsClose",
            "vaultTransactionAccountsClose",
            "vaultBatchTransactionAccountClose",
            "batchAccountsClose",
        ],
    ),
    (
        Risk,
        &[
            "multisigAddMember",
            "multisigRemoveMember",
            "multisigSetTimeLock",
            "multisigChangeThreshold",
            "multisigSetConfigAuthority",
            "multisigAddSpendingLimit",
            // Told as blind.
            "proposalApprove",
            "vaultTransactionExecute",
            "configTransactionExecute",
            "batchExecuteTransaction",
        ],
    ),
    (
        Carrier,
        &[
            "vaultTransactionCreate",
            "transactionBufferCreate",
            "transactionBufferExtend",
            "vaultTransactionCreateFromBuffer",
            "batchAddTransaction",
        ],
    ),
    (StoredChange, &["configTransactionCreate"]),
    (MakersOnly, &["programConfigSetAuthority"]),
];

const SMART_ACCOUNT: Decided = &[
    (
        Harmless,
        &[
            "initializeProgramConfig",
            "setProgramConfigSmartAccountCreationFee",
            "setProgramConfigTreasury",
            "createSmartAccount",
            // The program does not use this authority yet.
            "setArchivalAuthorityAsAuthority",
            "removeSpendingLimitAsAuthority",
            "closeTransactionBuffer",
            // An empty batch. What is added to it is a carrier.
            "createBatch",
            "createProposal",
            "activateProposal",
            "rejectProposal",
            "cancelProposal",
            "useSpendingLimit",
            "closeSettingsTransaction",
            "closeTransaction",
            "closeEmptyPolicyTransaction",
            "closeBatchTransaction",
            "closeBatch",
            "logEvent",
        ],
    ),
    (
        Risk,
        &[
            "addSignerAsAuthority",
            "removeSignerAsAuthority",
            "setTimeLockAsAuthority",
            "changeThresholdAsAuthority",
            "setNewSettingsAuthorityAsAuthority",
            "addSpendingLimitAsAuthority",
            // Told as blind.
            "approveProposal",
            "executeTransaction",
            "executeSettingsTransaction",
            "executeBatchTransaction",
        ],
    ),
    (
        Carrier,
        &[
            "createTransaction",
            "createTransactionBuffer",
            "extendTransactionBuffer",
            "createTransactionFromBuffer",
            "addTransactionToBatch",
            "executeTransactionSync",
            "executeTransactionSyncV2",
        ],
    ),
    (RiskAndCarrier, &["executeSettingsTransactionSync"]),
    (StoredChange, &["createSettingsTransaction"]),
    (MakersOnly, &["setProgramConfigAuthority"]),
];

const TABLE: &[(Pubkey, &[Decided])] = &[
    (SYSTEM_PROGRAM_ID, &[SYSTEM]),
    (STAKE_PROGRAM_ID, &[STAKE]),
    (UPGRADEABLE_LOADER_ID, &[LOADER]),
    (TOKEN_PROGRAM_ID, &[TOKEN]),
    (TOKEN_2022_PROGRAM_ID, &[TOKEN, TOKEN_2022]),
    (ASSOCIATED_TOKEN_PROGRAM_ID, &[ASSOCIATED_TOKEN]),
    (SQUADS_V4_PROGRAM_ID, &[SQUADS_V4]),
    (SQUADS_SMART_ACCOUNT_PROGRAM_ID, &[SMART_ACCOUNT]),
];

/// The bytes `instruction` starts with: its tag, and an extension's second.
fn tag_of(instruction: &Value) -> Vec<u8> {
    let mut tag = Vec::new();
    for argument in instruction["arguments"].as_array().unwrap() {
        let name = argument["name"].as_str().unwrap();
        if !name.to_lowercase().ends_with("discriminator") {
            break;
        }
        let given = &argument["defaultValue"];
        match (given["data"].as_str(), argument["type"]["format"].as_str()) {
            (Some(hex), _) => tag.extend(hex::decode(hex).unwrap()),
            (None, Some("u8")) => tag.push(given["number"].as_f64().unwrap() as u8),
            (None, Some("u32")) => {
                tag.extend((given["number"].as_f64().unwrap() as u32).to_le_bytes())
            }
            other => panic!("{name}: {other:?}"),
        }
    }
    assert!(!tag.is_empty(), "{}", instruction["name"]);
    tag
}

#[test]
fn every_instruction_of_these_programs_is_judged_as_was_decided() {
    let shipped = shipped_programs();
    let mut wrong = Vec::new();
    for (program, decided) in TABLE {
        let decided: Vec<(Decision, &str)> = decided
            .iter()
            .copied()
            .flatten()
            .flat_map(|(decision, names)| names.iter().map(|name| (*decision, *name)))
            .collect();
        let mut seen = HashSet::new();
        for (_, idl) in shipped.iter().filter(|(id, _)| id == program) {
            for instruction in idl["instructions"].as_array().unwrap() {
                let name = instruction["name"].as_str().unwrap();
                let place = format!("{} {name}", idl["name"].as_str().unwrap());
                seen.insert(name);
                let given: Vec<Decision> = decided
                    .iter()
                    .filter(|(_, known)| *known == name)
                    .map(|(decision, _)| *decision)
                    .collect();
                let [decision] = given[..] else {
                    wrong.push(format!("{place}: decided {given:?}, and needs one"));
                    continue;
                };
                let data = tag_of(instruction);
                let judged = (
                    !risks_in(&ExplainedTx {
                        programs: Vec::new(),
                        instructions: vec![ExplainedIx {
                            program_id: *program,
                            accounts: Vec::new(),
                            data: data.clone(),
                            idl: None,
                            carried: Carried::NotACarrier,
                        }],
                    })
                    .is_empty(),
                    carries(program, &data),
                );
                let expected = match decision {
                    Harmless | MakersOnly => (false, false),
                    Risk => (true, false),
                    Carrier | StoredChange => (false, true),
                    RiskAndCarrier => (true, true),
                };
                if judged != expected {
                    wrong.push(format!(
                        "{place}: decided {decision:?}, but (risk, carrier) is {judged:?}"
                    ));
                }
            }
        }
        for (_, name) in decided.iter().filter(|(_, name)| !seen.contains(name)) {
            wrong.push(format!("{program} {name}: no shipped IDL has it"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
