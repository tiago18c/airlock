//! Whether a published IDL describes the interface our file does: the same
//! instructions, accounts and types, whatever their words and order.

use codama_nodes_from_anchor::{is_anchor_idl, root_node_from_anchor_value};
use serde_json::Value;

/// What a node says to people, and the versions. Nothing here changes how
/// bytes are read.
const WORDS: [&str; 3] = ["docs", "display", "version"];

/// What our files state by hand that an Anchor IDL cannot. Left out of the
/// comparison only when nothing in the published IDL states it.
const ADDED: [&str; 4] = [
    "remainingAccounts",
    "provides",
    "accountLink",
    "optionalAccountStrategy",
];

/// The SPL Token mint our files add for amounts to read their decimals from.
const ADDED_ACCOUNT: &str = "mint";

/// `false` too when either cannot be read: a person has to compare them then.
pub fn same_interface(ours: &[u8], published: &[u8]) -> bool {
    let (Some((mut ours, _)), Some((mut published, anchor))) = (tree(ours), tree(published)) else {
        return false;
    };
    if anchor {
        leave_out_additions(&mut ours, &mut published);
    }
    normalize(&mut ours);
    normalize(&mut published);
    ours == published
}

/// The IDL as a Codama tree, and whether it was converted from Anchor.
fn tree(json: &[u8]) -> Option<(Value, bool)> {
    let idl: Value = serde_json::from_slice(json).ok()?;
    if is_anchor_idl(&idl) {
        let root = root_node_from_anchor_value(&idl).ok()?;
        return Some((serde_json::to_value(root).ok()?, true));
    }
    (idl["kind"] == "rootNode").then_some((idl, false))
}

fn leave_out_additions(ours: &mut Value, published: &mut Value) {
    let text = published.to_string();
    let added: Vec<&str> = ADDED
        .into_iter()
        .filter(|name| !text.contains(&format!("\"{name}\":")))
        .collect();
    remove_fields(ours, &added);

    let is_mint = |account: &Value| account["name"] == ADDED_ACCOUNT;
    let accounts = |idl: &Value| idl["program"]["accounts"].as_array().cloned();
    if !accounts(published).is_some_and(|all| all.iter().any(is_mint)) {
        if let Some(all) = ours["program"]["accounts"].as_array_mut() {
            all.retain(|account| !is_mint(account));
        }
    }
    // An old Anchor IDL need not name its program.
    if published["program"]["publicKey"] == "" {
        published["program"]["publicKey"] = ours["program"]["publicKey"].clone();
    }
}

fn remove_fields(node: &mut Value, names: &[&str]) {
    match node {
        Value::Object(fields) => {
            fields.retain(|name, _| !names.contains(&name.as_str()));
            fields
                .values_mut()
                .for_each(|value| remove_fields(value, names));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| remove_fields(item, names)),
        _ => {}
    }
}

/// Without its words, and each program's lists by name. The order of an
/// instruction's accounts and arguments, of fields and of variants is part of
/// the interface. That of a program's instructions or types is not.
fn normalize(idl: &mut Value) {
    remove_fields(idl, &WORDS);
    let Value::Object(root) = idl else { return };
    for (name, value) in root {
        match value {
            Value::Object(program) if name == "program" => sort_lists(program),
            Value::Array(programs) => programs
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .for_each(sort_lists),
            _ => {}
        }
    }
}

fn sort_lists(program: &mut serde_json::Map<String, Value>) {
    program.retain(|_, value| !value.as_array().is_some_and(Vec::is_empty));
    for list in program.values_mut().filter_map(Value::as_array_mut) {
        list.sort_by_cached_key(|item| item["name"].to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a program published, and our file made from it: converted, with
    /// what our files add.
    fn anchor_and_ours() -> (Value, Value) {
        let published = json!({
            "address": "HysTabVUfmQBFcmzu1ctRd1Y1fxd66RBpboy1bmtDSQQ",
            "metadata": { "name": "pool", "version": "1.0.0", "spec": "0.1.0" },
            "instructions": [
                {
                    "name": "deposit",
                    "docs": ["Deposit."],
                    "discriminator": [1, 2, 3, 4, 5, 6, 7, 8],
                    "accounts": [
                        { "name": "owner", "signer": true },
                        { "name": "vault", "writable": true }
                    ],
                    "args": [{ "name": "amount", "type": "u64" }]
                },
                {
                    "name": "pause",
                    "discriminator": [8, 7, 6, 5, 4, 3, 2, 1],
                    "accounts": [{ "name": "owner", "signer": true }],
                    "args": []
                }
            ]
        });
        let (mut ours, _) = tree(published.to_string().as_bytes()).unwrap();
        let deposit = &mut ours["program"]["instructions"][0];
        deposit["display"] = json!({ "kind": "instructionDisplayNode", "intent": "Deposit" });
        deposit["remainingAccounts"] = json!([{ "kind": "instructionRemainingAccountsNode" }]);
        deposit["accounts"][1]["accountLink"] =
            json!({ "kind": "accountLinkNode", "name": "mint" });
        ours["program"]["accounts"] = json!([{ "kind": "accountNode", "name": "mint" }]);
        (published, ours)
    }

    fn same(ours: &Value, published: &Value) -> bool {
        same_interface(
            ours.to_string().as_bytes(),
            published.to_string().as_bytes(),
        )
    }

    #[test]
    fn words_order_and_what_we_add_are_not_the_interface() {
        let (mut published, ours) = anchor_and_ours();
        assert!(same(&ours, &published));
        published["metadata"]["version"] = json!("1.0.1");
        published["instructions"][0]["docs"] = json!(["Deposit into the vault."]);
        published["instructions"].as_array_mut().unwrap().reverse();
        assert!(same(&ours, &published));
    }

    #[test]
    fn a_change_to_what_is_read_or_signed_is_the_interface() {
        type Change = fn(&mut Value);
        let changes: [(&str, Change); 7] = [
            ("signer", |ix| ix["accounts"][1]["signer"] = json!(true)),
            ("writable", |ix| {
                ix["accounts"][1]["writable"] = json!(false)
            }),
            ("account order", |ix| {
                ix["accounts"].as_array_mut().unwrap().reverse()
            }),
            ("argument type", |ix| ix["args"][0]["type"] = json!("u32")),
            ("argument name", |ix| {
                ix["args"][0]["name"] = json!("shares")
            }),
            ("discriminator", |ix| ix["discriminator"][0] = json!(9)),
            ("new argument", |ix| {
                ix["args"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({ "name": "min", "type": "u64" }));
            }),
        ];
        for (what, change) in changes {
            let (mut published, ours) = anchor_and_ours();
            change(&mut published["instructions"][0]);
            assert!(!same(&ours, &published), "{what}");
        }
        let (mut published, ours) = anchor_and_ours();
        published["instructions"].as_array_mut().unwrap().pop();
        assert!(!same(&ours, &published), "an instruction went away");
    }

    /// A Codama IDL can state what our files add, so nothing is left out.
    #[test]
    fn a_codama_idl_that_drops_remaining_accounts_changed() {
        let (_, ours) = anchor_and_ours();
        let mut published = ours.clone();
        assert!(same(&ours, &published));
        published["program"]["instructions"][0]
            .as_object_mut()
            .unwrap()
            .remove("remainingAccounts");
        assert!(!same(&ours, &published));
    }

    #[test]
    fn what_cannot_be_read_is_not_the_same() {
        assert!(!same_interface(b"{}", b"{}"));
        assert!(!same_interface(b"not json", b"not json"));
    }
}
