//! Which of an instruction's named accounts each account it passes is.

use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_nodes::{InstructionAccountNode, InstructionNode, IsSigner, OptionalAccountStrategy};
use solana_instruction::{AccountMeta, Instruction};

/// How many pairs of a named account and one that is passed are looked at. A
/// transaction passes at most 256 accounts, and programs name dozens.
const MAX_PAIRS: usize = 1 << 20;

/// What an account passed to an instruction is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AccountIdentity<'a> {
    /// This account of the instruction.
    Named(&'a InstructionAccountNode),
    /// The address of the program, in the place of this optional account, which
    /// is how the `programId` strategy leaves one out.
    LeftOut(&'a InstructionAccountNode),
    /// More than one thing. The `omitted` strategy leaves an optional account
    /// out by moving up those after it, and nothing may tell which were.
    Unidentified,
    /// One of those after all the named ones, such as a multisig's signers.
    Remaining,
}

/// An account passed to an instruction.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedAccount<'a> {
    pub meta: AccountMeta,
    pub identity: AccountIdentity<'a>,
}

impl<'a> ParsedAccount<'a> {
    /// The name of the account, when it is certain and the account is there.
    pub fn name(&self) -> Option<&'a str> {
        match self.identity {
            AccountIdentity::Named(node) => Some(node.identifier.as_str()),
            _ => None,
        }
    }
}

/// What each account `instruction` passes is, in its order.
///
/// An account has a name only when every way to place them all agrees on it.
/// They are first placed by their roles as well: an account that signs, or is
/// written to, for another instruction of the transaction has more than this
/// one asks for, never less. When no such way exists, the roles are not what
/// the IDL says, and they are placed without them.
pub fn identify_accounts<'a>(
    node: &'a InstructionNode,
    instruction: &Instruction,
) -> DynamicResult<Vec<ParsedAccount<'a>>> {
    let metas = &instruction.accounts;
    if node.accounts.len().saturating_mul(metas.len()) > MAX_PAIRS {
        return Err(DynamicError::TooMuchWork);
    }
    let by_program_id = node
        .optional_account_strategy
        .unwrap_or(OptionalAccountStrategy::ProgramId)
        == OptionalAccountStrategy::ProgramId;
    let placed = |use_roles| Placements::new(node, metas, by_program_id, use_roles).places();
    let places = placed(true)
        .or_else(|| placed(false))
        .unwrap_or_else(|| vec![Place::Unknown; metas.len()]);
    let accounts = metas.iter().zip(places).map(|(meta, place)| {
        let identity = match place {
            Place::Unknown | Place::Many => AccountIdentity::Unidentified,
            Place::Remaining => AccountIdentity::Remaining,
            Place::Named(index) => {
                let account = &node.accounts[index];
                let left_out = by_program_id
                    && account.is_optional == Some(true)
                    && meta.pubkey == instruction.program_id;
                match left_out {
                    true => AccountIdentity::LeftOut(account),
                    false => AccountIdentity::Named(account),
                }
            }
        };
        ParsedAccount {
            meta: meta.clone(),
            identity,
        }
    });
    Ok(accounts.collect())
}

/// Where the ways to place an account put it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    /// None of them has been seen to.
    Unknown,
    Named(usize),
    Remaining,
    /// Not all at the same place.
    Many,
}

impl Place {
    fn or(&mut self, other: Place) {
        *self = match *self {
            Place::Unknown => other,
            same if same == other => same,
            _ => Place::Many,
        };
    }
}

/// The roles an account of the IDL has to have.
#[derive(Clone, Copy, PartialEq)]
struct Roles {
    signer: bool,
    writable: bool,
}

impl Roles {
    fn fit(self, meta: &AccountMeta) -> bool {
        (!self.signer || meta.is_signer) && (!self.writable || meta.is_writable)
    }
}

struct Named {
    roles: Roles,
    can_omit: bool,
}

/// The ways to place `metas`, in order: each goes to the next named account,
/// optional ones may be passed over under `omitted`, and what is left after the
/// last goes to the remaining accounts.
///
/// A step of it is at `(named, passed)`: that many of the named accounts are
/// done with, and that many of the metas are placed.
struct Placements<'m> {
    named: Vec<Named>,
    metas: &'m [AccountMeta],
    /// Whether the metas from here on can all be remaining accounts.
    tail_fits: Vec<bool>,
    /// There are fewer than the accounts it must have: they may end anywhere.
    cut_short: bool,
}

impl<'m> Placements<'m> {
    fn new(
        node: &InstructionNode,
        metas: &'m [AccountMeta],
        by_program_id: bool,
        use_roles: bool,
    ) -> Self {
        let roles = |signer: Option<IsSigner>, writable: Option<bool>| Roles {
            signer: use_roles && signer == Some(IsSigner::True),
            writable: use_roles && writable == Some(true),
        };
        let named: Vec<_> = node
            .accounts
            .iter()
            .map(|account| Named {
                roles: roles(Some(account.is_signer), Some(account.is_writable)),
                can_omit: !by_program_id && account.is_optional == Some(true),
            })
            .collect();
        // At most four, however many groups an IDL lists.
        let mut remaining: Vec<Roles> = Vec::new();
        for group in &node.remaining_accounts {
            let roles = roles(group.is_signer, group.is_writable);
            if !remaining.contains(&roles) {
                remaining.push(roles);
            }
        }
        let mut tail_fits = vec![true; metas.len() + 1];
        for (index, meta) in metas.iter().enumerate().rev() {
            // An IDL that lists no such accounts does not make those past the
            // named ones anything else.
            let fits = match remaining.is_empty() {
                true => index >= named.len(),
                false => remaining.iter().any(|roles| roles.fit(meta)),
            };
            tail_fits[index] = tail_fits[index + 1] && fits;
        }
        let required = named.iter().filter(|account| !account.can_omit).count();
        Self {
            cut_short: metas.len() < required,
            named,
            metas,
            tail_fits,
        }
    }

    fn can_hold(&self, named: usize, passed: usize) -> bool {
        self.metas
            .get(passed)
            .is_some_and(|meta| self.named[named].roles.fit(meta))
    }

    /// Where each meta may be, or `None` when there is no way to place them.
    fn places(&self) -> Option<Vec<Place>> {
        let (named, passed) = (self.named.len(), self.metas.len());
        let width = passed + 1;
        let at = |i: usize, j: usize| i * width + j;

        // The steps from which the rest can be placed.
        let mut completes = vec![false; (named + 1) * width];
        for i in (0..=named).rev() {
            for j in (0..=passed).rev() {
                completes[at(i, j)] = if i == named {
                    self.tail_fits[j]
                } else {
                    (self.cut_short && j == passed)
                        || (self.named[i].can_omit && completes[at(i + 1, j)])
                        || (self.can_hold(i, j) && completes[at(i + 1, j + 1)])
                };
            }
        }
        if !completes[0] {
            return None;
        }

        // The steps some way comes to, one named account after the other.
        let mut places = vec![Place::Unknown; passed];
        let mut reached = vec![false; width];
        reached[0] = true;
        for i in 0..named {
            let mut next = vec![false; width];
            for j in (0..=passed).filter(|j| reached[*j]) {
                next[j] |= self.named[i].can_omit;
                if self.can_hold(i, j) {
                    next[j + 1] = true;
                    if completes[at(i + 1, j + 1)] {
                        places[j].or(Place::Named(i));
                    }
                }
            }
            reached = next;
        }
        let first = (0..passed).find(|j| reached[*j] && self.tail_fits[*j]);
        for place in &mut places[first.unwrap_or(passed)..] {
            place.or(Place::Remaining);
        }
        Some(places)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codama_nodes::InstructionRemainingAccountsNode;
    use std::collections::BTreeSet;

    /// Every way to place the metas, one at a time, as they are defined.
    /// `usize::MAX` stands for the remaining accounts.
    fn all_ways(
        placements: &Placements,
        named: usize,
        so_far: &mut Vec<usize>,
        found: &mut Vec<BTreeSet<usize>>,
    ) -> bool {
        let passed = so_far.len();
        let mut any = false;
        let ends = named == placements.named.len() && placements.tail_fits[passed];
        if ends || (placements.cut_short && passed == placements.metas.len()) {
            for (index, place) in found.iter_mut().enumerate() {
                place.insert(so_far.get(index).copied().unwrap_or(usize::MAX));
            }
            any = true;
        }
        if named == placements.named.len() {
            return any;
        }
        if placements.named[named].can_omit {
            any |= all_ways(placements, named + 1, so_far, found);
        }
        if placements.can_hold(named, passed) {
            so_far.push(named);
            any |= all_ways(placements, named + 1, so_far, found);
            so_far.pop();
        }
        any
    }

    #[test]
    fn an_account_is_named_when_every_way_to_place_it_agrees() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) % n
        };
        let (mut certain, mut uncertain, mut impossible) = (0, 0, 0);
        for _ in 0..20_000 {
            let accounts = (0..below(7)).map(|_| InstructionAccountNode {
                is_optional: Some(below(2) == 0),
                ..InstructionAccountNode::new("account", below(3) == 0, below(3) == 0)
            });
            let node = InstructionNode {
                accounts: accounts.collect(),
                remaining_accounts: (0..below(3))
                    .map(|_| InstructionRemainingAccountsNode {
                        is_signer: Some((below(2) == 0).into()),
                        is_writable: Some(below(2) == 0),
                        identifier: "more".into(),
                        is_optional: None,
                        docs: Default::default(),
                        display: None,
                        plugins: vec![],
                    })
                    .collect(),
                ..InstructionNode::default()
            };
            let metas: Vec<_> = (0..below(8))
                .map(|_| AccountMeta {
                    pubkey: Default::default(),
                    is_signer: below(2) == 0,
                    is_writable: below(2) == 0,
                })
                .collect();
            let placements = Placements::new(&node, &metas, below(4) == 0, below(4) != 0);
            let mut ways = vec![BTreeSet::new(); metas.len()];
            let any = all_ways(&placements, 0, &mut Vec::new(), &mut ways);
            let expected: Vec<_> = ways
                .iter()
                .map(|way| match (way.len(), way.first()) {
                    (1, Some(&usize::MAX)) => Place::Remaining,
                    (1, Some(&index)) => Place::Named(index),
                    _ => Place::Many,
                })
                .collect();
            assert_eq!(
                placements.places(),
                any.then_some(expected.clone()),
                "{node:?} {metas:?}"
            );
            match any {
                false => impossible += 1,
                true if expected.contains(&Place::Many) => uncertain += 1,
                true => certain += 1,
            }
        }
        assert!(certain > 1_000 && uncertain > 1_000 && impossible > 1_000);
    }
}
