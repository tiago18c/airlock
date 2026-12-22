//! Instructions that carry other instructions, or the bytes that become them.
//!
//! What such an instruction does is what it carries. The IDL of its program
//! words the outside alone ("creates transaction 4"), so one this app does not
//! open counts as unread, however well it is worded: see
//! [`super::quick_sign`]. Told apart by program and the first bytes of the
//! data, as [`super::risk`] does, never by an IDL's names.
//!
//! An instruction that runs what an account holds is here only when it hands
//! on the transaction's own signatures, or takes the instructions in its data.
//! Running a stored Squads proposal does neither: the vault signs it, and it is
//! told as a blind execution ([`super::blind`]). A swap that names a route of
//! known markets, or a message for a program on another chain, carries no
//! instruction either.

use crate::ids::{
    REALMS_GOVERNANCE_PROGRAM_ID, SQUADS_CLEAR_SIGNING_PROGRAM_ID, SQUADS_SMART_ACCOUNT_PROGRAM_ID,
    SQUADS_V4_PROGRAM_ID, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
};
use crate::review::explain::ExplainedIx;
use crate::wallets::programmatic::{ED25519_SIGNER_PROGRAM_ID, EXECUTE_TAG};
use crate::wallets::squads::stored_change_actions;
use crate::wallets::vector::{PASSTHROUGH_DISCRIMINATOR, PROGRAM_ID as VECTOR_PROGRAM_ID};
use solana_pubkey::Pubkey;

const MPL_CORE_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("CoREENxT6tW1HoK8ypY1SxRMZTcVPm7R94rH4PZNhX7d");
const PHOENIX_ETERNAL_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih");
const METADAO_FUTARCHY_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("FUTARELBfJfQ8RDGhg1wdhddq1odMAJUePHFuBYfUxKq");

/// An instruction's name in the IDL the app ships, which the tests hold the
/// bytes to, and the bytes it starts with.
type Named = (&'static str, &'static [u8]);

/// Every instruction that carries others, by its program.
const CARRIERS: &[(Pubkey, &[Named])] = &[
    (TOKEN_PROGRAM_ID, &[("batch", &[255])]),
    (TOKEN_2022_PROGRAM_ID, &[("batch", &[255])]),
    (ED25519_SIGNER_PROGRAM_ID, &[("execute", &[EXECUTE_TAG])]),
    (
        VECTOR_PROGRAM_ID,
        &[("passthrough", &[PASSTHROUGH_DISCRIMINATOR])],
    ),
    (
        SQUADS_V4_PROGRAM_ID,
        &[
            (
                "vaultTransactionCreate",
                &[0x30, 0xfa, 0x4e, 0xa8, 0xd0, 0xe2, 0xda, 0xd3],
            ),
            (
                "configTransactionCreate",
                &[0x9b, 0xec, 0x57, 0xe4, 0x89, 0x4b, 0x51, 0x27],
            ),
            (
                "batchAddTransaction",
                &[0x59, 0x64, 0xe0, 0x12, 0x45, 0x46, 0x36, 0x4c],
            ),
            (
                "transactionBufferCreate",
                &[0xf5, 0xc9, 0x71, 0x6c, 0x25, 0x3f, 0x1d, 0x59],
            ),
            (
                "transactionBufferExtend",
                &[0xe6, 0x9d, 0x43, 0x38, 0x05, 0xee, 0xf5, 0x92],
            ),
            (
                "vaultTransactionCreateFromBuffer",
                &[0xde, 0x36, 0x95, 0x44, 0x57, 0xf6, 0x30, 0xe7],
            ),
        ],
    ),
    (
        SQUADS_SMART_ACCOUNT_PROGRAM_ID,
        &[
            (
                "createTransaction",
                &[0xe3, 0xc1, 0x35, 0xef, 0x37, 0x7e, 0x70, 0x69],
            ),
            (
                "createSettingsTransaction",
                &[0x65, 0xa8, 0xfe, 0xcb, 0xde, 0x66, 0x5f, 0xc0],
            ),
            (
                "addTransactionToBatch",
                &[0x93, 0x4b, 0xc5, 0xe3, 0x14, 0x95, 0x96, 0x71],
            ),
            (
                "createTransactionBuffer",
                &[0x39, 0x61, 0xfa, 0x9c, 0x3b, 0xd3, 0x20, 0xd0],
            ),
            (
                "extendTransactionBuffer",
                &[0xbe, 0x56, 0xf6, 0x5f, 0xe7, 0x9a, 0xe5, 0x5b],
            ),
            (
                "createTransactionFromBuffer",
                &[0x35, 0xc0, 0x27, 0xef, 0x7c, 0x54, 0x2b, 0xf9],
            ),
            (
                "executeTransactionSync",
                &[0x2b, 0x66, 0xf8, 0x59, 0xe7, 0x61, 0x68, 0x86],
            ),
            (
                "executeTransactionSyncV2",
                &[0x5a, 0x51, 0xbb, 0x51, 0x27, 0x46, 0x80, 0x4e],
            ),
            (
                "executeSettingsTransactionSync",
                &[0x8a, 0xd1, 0x40, 0xa3, 0x4f, 0x43, 0xe9, 0x4c],
            ),
        ],
    ),
    (
        SQUADS_CLEAR_SIGNING_PROGRAM_ID,
        &[
            (
                "verifyProposal",
                &[0x36, 0x8c, 0x39, 0x46, 0xf3, 0x9d, 0x1e, 0x7c],
            ),
            (
                "verifyProposalCpi",
                &[0xdc, 0x96, 0x9b, 0xbf, 0x04, 0xfb, 0x8c, 0xa8],
            ),
        ],
    ),
    // An execution passes the signatures of the transaction to what runs.
    (
        REALMS_GOVERNANCE_PROGRAM_ID,
        &[("insertTransaction", &[9]), ("executeTransaction", &[16])],
    ),
    (MPL_CORE_PROGRAM_ID, &[("executeV1", &[31])]),
    // Swaps packed as whole instructions, run with the trader's signature.
    (
        PHOENIX_ETERNAL_PROGRAM_ID,
        &[
            (
                "swapSpotWithSpot",
                &[0x46, 0x6e, 0xfd, 0x33, 0x58, 0xf2, 0xe7, 0x1a],
            ),
            (
                "swapSpotWithUsdc",
                &[0x77, 0x79, 0x60, 0x88, 0x6f, 0x00, 0xd7, 0xdf],
            ),
            (
                "swapSpotWithSol",
                &[0xec, 0x96, 0xc5, 0xf9, 0x36, 0xe7, 0x56, 0x65],
            ),
            (
                "liquidateSpot",
                &[0x6b, 0x00, 0x80, 0x29, 0x23, 0xe5, 0xfb, 0x12],
            ),
            (
                "liquidateNativeSol",
                &[0xad, 0x2c, 0xd1, 0x0a, 0x68, 0xfa, 0x40, 0x32],
            ),
            (
                "swapNative",
                &[0x58, 0x93, 0xb1, 0xba, 0x81, 0xea, 0xef, 0xe7],
            ),
        ],
    ),
    (
        METADAO_FUTARCHY_PROGRAM_ID,
        &[(
            "adminExecuteMultisigProposal",
            &[0xe2, 0xdd, 0x28, 0xa0, 0xa9, 0x5a, 0x30, 0x2a],
        )],
    ),
];

/// Whether an instruction of `program` with this `data` carries others.
pub(super) fn carries(program: &Pubkey, data: &[u8]) -> bool {
    CARRIERS
        .iter()
        .filter(|(carrier, _)| carrier == program)
        .flat_map(|(_, instructions)| *instructions)
        .any(|(_, tag)| data.starts_with(tag))
}

/// Whether what `instruction` carries was read, so a screen can show it: its
/// instructions, or the changes to a multisig it stores.
pub(super) fn opened(instruction: &ExplainedIx) -> bool {
    instruction.inner.is_some()
        || stored_change_actions(&instruction.program_id, &instruction.data).is_some()
}

/// Whether `instruction` carries what this app cannot show. Whatever its IDL
/// says of it is not what it does.
pub fn carries_unopened(instruction: &ExplainedIx) -> bool {
    carries(&instruction.program_id, &instruction.data) && !opened(instruction)
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod record_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::shipped_programs;
    use serde_json::Value;

    /// The first bytes the IDL gives `instruction`.
    fn tag_of(instruction: &Value) -> Vec<u8> {
        let given = &instruction["arguments"][0]["defaultValue"];
        match given["data"].as_str() {
            Some(hex) => hex::decode(hex).unwrap(),
            None => vec![given["number"].as_f64().unwrap() as u8],
        }
    }

    #[test]
    fn every_carrier_is_one_the_idls_the_app_ships_name_by_those_bytes() {
        let programs = shipped_programs();
        for (program, instructions) in CARRIERS {
            for (name, tag) in *instructions {
                let found = programs
                    .iter()
                    .filter(|(id, _)| id == program)
                    .flat_map(|(_, idl)| idl["instructions"].as_array().unwrap())
                    .find(|instruction| instruction["name"] == *name)
                    .unwrap_or_else(|| panic!("no {name}"));
                assert_eq!(tag_of(found), *tag, "{name}");
                assert!(carries(program, tag), "{name}");
            }
        }
        let other = Pubkey::new_from_array([9; 32]);
        assert!(!carries(&other, &[EXECUTE_TAG]));
        assert!(!carries(&SQUADS_V4_PROGRAM_ID, &[0x30, 0xfa]));
        assert!(!carries(&REALMS_GOVERNANCE_PROGRAM_ID, &[]));
    }

    /// An IDL added or brought up to date with an instruction that takes
    /// others, under a name the ones known use, needs a line in the list.
    #[test]
    fn no_shipped_idl_has_a_carrier_the_list_leaves_out() {
        const HOLD_INSTRUCTIONS: [&str; 4] = [
            "instructions",
            "packedInstructions",
            "instructionData",
            "transactionMessage",
        ];
        fn holds(node: &Value, idl: &Value, seen: &mut Vec<String>) -> bool {
            match node {
                Value::Array(items) => items.iter().any(|item| holds(item, idl, seen)),
                Value::Object(fields) => {
                    let name = node["name"].as_str().unwrap_or_default();
                    if node["kind"] == "definedTypeLinkNode" {
                        if seen.iter().any(|known| known == name) {
                            return false;
                        }
                        seen.push(name.to_owned());
                        return idl["definedTypes"]
                            .as_array()
                            .and_then(|types| types.iter().find(|one| one["name"] == name))
                            .is_some_and(|linked| holds(&linked["type"], idl, seen));
                    }
                    // A buffer is also a number, or an account's address.
                    let bytes = node["type"]["type"]["kind"] == "bytesTypeNode";
                    HOLD_INSTRUCTIONS.contains(&name)
                        || (name == "buffer" && bytes)
                        || fields.values().any(|field| holds(field, idl, seen))
                }
                _ => false,
            }
        }
        let mut found = 0;
        for (program, idl) in shipped_programs() {
            for instruction in idl["instructions"].as_array().unwrap() {
                if holds(&instruction["arguments"], &idl, &mut Vec::new()) {
                    found += 1;
                    let (name, idl) = (&instruction["name"], &idl["name"]);
                    assert!(
                        carries(&program, &tag_of(instruction)),
                        "{name} of {idl} takes instructions, and is not in CARRIERS"
                    );
                }
            }
        }
        assert!(found > 20, "{found}");
    }
}
