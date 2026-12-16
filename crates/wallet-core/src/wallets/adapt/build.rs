//! Carrying a plan out: the rebuilt transaction and what was done to it.

use super::*;
use crate::wallets::proposals::{
    executor_for, keyless_together, proposal_shapes, usable_voters, ChosenMember, MemberKind,
    ProposalShape,
};
use crate::wallets::relay::{xmss_keep, xmss_rotate};
use crate::wallets::squads::{
    SquadState, SquadsProgram, PERMISSION_ALL, PERMISSION_EXECUTE, PERMISSION_VOTE,
};
use crate::wallets::vector::{must_rotate, SchemeId, VectorError};

/// Why a shape did not fit, when the next one should be tried.
enum ShapeSkip {
    /// Its size, and the most its format holds.
    Size(usize, usize),
    /// No order of its instructions keeps a programmatic member's together.
    Order,
}

/// A shape that fit: the wire, the wraps it took, and the shape as built,
/// with its approvals in instruction order and the executor that took part.
type BuiltShape = (Vec<u8>, Vec<AdaptedStep>, ProposalShape);

impl AdaptPlan {
    /// The wallets without a key this plan rebuilds for: the multisig first,
    /// then the programmatic signers or the Vector wallets.
    pub fn asked(&self) -> Vec<AskedWallet> {
        let mut asked = Vec::new();
        if let Some(plan) = &self.squads {
            asked.push(AskedWallet::Squads {
                wallet: plan.label.clone(),
                vault: plan.vault,
                member: plan.member,
            });
            for member in &plan.members {
                if let Some(vector) = &member.vector {
                    asked.push(AskedWallet::Vector {
                        wallet: vector.label.clone(),
                        scheme: vector.scheme,
                        address: vector.address,
                    });
                }
                if let Some(programmatic) = &member.programmatic {
                    asked.push(AskedWallet::Programmatic {
                        wallet: programmatic.label.clone(),
                        authority: programmatic.authority,
                        address: programmatic.address,
                    });
                }
            }
        }
        asked.extend(
            self.programmatic
                .iter()
                .map(|plan| AskedWallet::Programmatic {
                    wallet: plan.label.clone(),
                    authority: plan.authority,
                    address: plan.address,
                }),
        );
        asked.extend(self.vector.iter().map(|plan| AskedWallet::Vector {
            wallet: plan.label.clone(),
            scheme: plan.scheme,
            address: plan.address,
        }));
        asked
    }

    /// Accounts whose current data [`Self::build`] needs.
    pub fn accounts_to_read(&self) -> Vec<Pubkey> {
        let mut accounts = Vec::new();
        if let Some(plan) = &self.squads {
            accounts.push(plan.squad.address);
            for member in &plan.members {
                if let Some(vector) = &member.vector {
                    accounts.push(vector.account);
                }
                if let Some(nonce) = member.nonce {
                    accounts.push(nonce);
                }
            }
        }
        accounts.extend(self.nonce.as_ref().map(|nonce| nonce.account));
        // Its balance says whether it can pay the fee back (D29). It is read
        // with the rest, in the same request.
        accounts.extend(self.refill.map(|ask| ask.from));
        accounts.extend(self.vector.iter().map(|plan| plan.account));
        // The slot now, from which a Vector authorization's expiry is set.
        let vector_member = self
            .squads
            .as_ref()
            .is_some_and(|plan| plan.members.iter().any(|member| member.vector.is_some()));
        if !self.vector.is_empty() || vector_member {
            accounts.push(CLOCK_SYSVAR);
        }
        accounts
    }

    /// Rebuild `tx`, the transaction this plan was made for. `accounts` holds
    /// what [`Self::accounts_to_read`] asked for, as read just now. An
    /// account that does not exist is left out.
    pub fn build(
        &self,
        tx: &DecodedTx,
        accounts: &[(Pubkey, RawAccount)],
        blockhash: Hash,
    ) -> Result<Adapted, AdaptError> {
        let read = |address: &Pubkey| {
            accounts
                .iter()
                .find(|(key, _)| key == address)
                .map(|(_, account)| account)
        };
        let mut steps = Vec::new();
        let mut context = Vec::new();
        let mut current = tx.clone();
        let refill;

        if let Some(plan) = &self.squads {
            let account = read(&plan.squad.address)
                .ok_or_else(|| AdaptError::NotOnChain(plan.label.clone()))?;
            let state = Some(account)
                .filter(|account| account.owner == plan.squad.program.program_id())
                .and_then(|account| plan.squad.parse_state(&account.data))
                .ok_or_else(|| AdaptError::Unreadable(plan.label.clone()))?;
            let permissions = state
                .members
                .iter()
                .find(|member| member.key == plan.member)
                .map(|member| member.permissions)
                .ok_or_else(|| AdaptError::NotAMember {
                    squad: plan.label.clone(),
                    member: plan.member,
                })?;
            if permissions & PERMISSION_INITIATE == 0 {
                return Err(AdaptError::CannotPropose {
                    squad: plan.label.clone(),
                    member: plan.member,
                });
            }
            let index = state.transaction_index.checked_add(1).ok_or_else(|| {
                AdaptError::Message("the multisig has no transaction number left".into())
            })?;

            let chosen: Vec<ChosenMember> = plan
                .members
                .iter()
                .map(|member| ChosenMember {
                    wallet: member.wallet,
                    address: member.address,
                    permissions: state
                        .members
                        .iter()
                        .find(|known| known.key == member.address)
                        .map(|known| known.permissions)
                        .unwrap_or(0),
                    kind: member.kind,
                })
                .collect();
            // Co-voters are optional: one that could not sign here is left
            // out, not allowed to stop the proposal. The acting member's
            // problems still stop it, because it creates.
            let chosen: Vec<ChosenMember> = chosen
                .into_iter()
                .zip(&plan.members)
                .enumerate()
                .filter(|(at, (_, member))| *at == 0 || co_voter_can_sign(member, read))
                .map(|(_, (chosen, _))| chosen)
                .collect();
            let shapes = proposal_shapes(&state, &[], &chosen);
            let structural = structural_held_back(&state, &chosen);
            let stored = site_instructions(tx, plan.vault);
            let at = SquadsAt {
                plan,
                state: &state,
                index,
                chosen: &chosen,
                shapes: &shapes,
                structural: &structural,
            };
            let plain = self.squads_wire(&at, tx, &stored, read, blockhash)?;
            let (built, outcome) = match self.refill {
                Some(ask) => self.squads_refilled(&at, tx, &stored, ask, plain, read, blockhash),
                None => (plain, None),
            };
            let (wire, wrap_steps, wrap_context) = built;
            steps.extend(wrap_steps);
            context.extend(wrap_context);
            current = wire;
            refill = outcome;
        } else {
            let plain = self.wrap_keyless(&current, read, blockhash)?;
            let (wrapped, outcome) = match self.refill {
                Some(ask) => self.refilled(tx, ask, plain, read, blockhash)?,
                None => (plain, None),
            };
            let (wrapped, wrap_steps, wrap_context) = wrapped;
            steps.extend(wrap_steps);
            context.extend(wrap_context);
            current = wrapped;
            refill = outcome;
        }

        Ok(Adapted {
            wire: current.wire,
            steps,
            fee_payer: self.fee_payer,
            voided: tx.signers.iter().filter(|slot| slot.filled).count(),
            context,
            refill,
        })
    }

    /// The transaction that stores `stored` for the vault of `at` and takes
    /// its proposal as far as fits, or runs it at once.
    fn squads_wire<'a>(
        &self,
        at: &SquadsAt<'_>,
        tx: &DecodedTx,
        stored: &[Instruction],
        read: impl Fn(&Pubkey) -> Option<&'a RawAccount> + Copy,
        blockhash: Hash,
    ) -> Result<Wrapped, AdaptError> {
        let SquadsAt {
            plan,
            state,
            index,
            chosen,
            shapes,
            structural,
        } = *at;
        let stored = stored.to_vec();
        let mut steps = Vec::new();
        let mut context = Vec::new();

        // Enough members here to carry every vote and execute: a smart
        // account runs it at once. When that does not fit or cannot be
        // wrapped, the proposal is built as usual.
        let at_once = self
            .at_once
            .then(|| sync_signers(plan, state, chosen, shapes.first()))
            .flatten();
        let sync = at_once.and_then(|signers| {
            let mut context_sync = Vec::new();
            let (wire, wrap_steps) = try_sync(
                self,
                plan,
                tx,
                &stored,
                &signers,
                read,
                blockhash,
                &mut context_sync,
            )
            .ok()?;
            Some((wire, wrap_steps, signers, context_sync))
        });
        if let Some((wire, wrap_steps, signers, context_sync)) = sync {
            steps.push(AdaptedStep::SquadsSync {
                wallet: plan.label.clone(),
                vault: plan.vault,
                member: plan.member,
                threshold: state.threshold,
                signers,
            });
            steps.extend(wrap_steps);
            context.extend(context_sync);
            let current = decode_v1_like_transaction(&wire)
                .map_err(|err| AdaptError::Message(err.to_string()))?;
            return Ok((current, steps, context));
        }

        let mut previous_failure: Option<HeldBack> = None;
        let mut built = None;
        for (at, shape) in shapes.iter().enumerate() {
            match try_squads_shape(
                self,
                plan,
                tx,
                &stored,
                index,
                shape,
                chosen,
                read,
                blockhash,
                &mut context,
            ) {
                Ok((wire, wrap_steps, shape)) => {
                    let held_back = if at == 0 && shape.executor.is_some() {
                        None
                    } else if at == 0 {
                        Some(structural.clone())
                    } else {
                        previous_failure.clone()
                    };
                    // A key made here signs only the transaction that
                    // executes, and is not kept for a later one.
                    if let (Some(signer), Some(held)) = (plan.one_time.first(), &held_back) {
                        return Err(AdaptError::NotAtOnce {
                            squad: plan.label.clone(),
                            signer: *signer,
                            held: held.clone(),
                        });
                    }
                    steps.push(AdaptedStep::Squads {
                        wallet: plan.label.clone(),
                        vault: plan.vault,
                        member: plan.member,
                        index,
                        threshold: state.threshold,
                        voters: shape.voters.clone(),
                        executor: shape.executor,
                        held_back,
                    });
                    steps.extend(wrap_steps);
                    built = Some(wire);
                    break;
                }
                Err(Err(skip)) => {
                    previous_failure = Some(match skip {
                        ShapeSkip::Size(bytes, max)
                            if max == typed_transaction::v2::MAX_TRANSACTION_SIZE =>
                        {
                            HeldBack::SizeV2 { bytes }
                        }
                        ShapeSkip::Size(bytes, _) => HeldBack::Size { bytes },
                        ShapeSkip::Order => HeldBack::Order,
                    });
                }
                Err(Ok(error)) => return Err(error),
            }
        }
        let wire = built.ok_or_else(|| {
            let bytes = previous_failure
                .and_then(|held| match held {
                    HeldBack::Size { bytes } | HeldBack::SizeV2 { bytes } => Some(bytes),
                    _ => None,
                })
                .unwrap_or(0);
            AdaptError::Message(format!(
                "the stored instructions are too large for this member's scheme in one transaction ({bytes} bytes)"
            ))
        })?;
        let current = decode_v1_like_transaction(&wire)
            .map_err(|err| AdaptError::Message(err.to_string()))?;
        Ok((current, steps, context))
    }

    /// `plain`, the transaction for the vault of `at`, again with the refill
    /// of `ask` at the end of what the vault runs (D29), for the amount
    /// [`squads_refill_lamports`] says. It is left out, and `plain` goes as
    /// it is, when the balance read says the vault cannot pay it, or when
    /// with it the proposal would go less far than without it (an approval
    /// or the execution held back for size), or the execution, when it is
    /// left for later, would no longer fit one transaction.
    #[allow(clippy::too_many_arguments)]
    fn squads_refilled<'a>(
        &self,
        at: &SquadsAt<'_>,
        tx: &DecodedTx,
        stored: &[Instruction],
        ask: RefillAsk,
        plain: Wrapped,
        read: impl Fn(&Pubkey) -> Option<&'a RawAccount> + Copy,
        blockhash: Hash,
    ) -> (Wrapped, Option<Refill>) {
        let RefillAsk { from, to } = ask;
        let Some(goes) = reach(&plain.1) else {
            return (plain, None);
        };
        // The acting member signs the execution itself, besides the fee
        // payer, when it is a key.
        let member_signs = at.plan.member != self.fee_payer
            && at
                .plan
                .members
                .first()
                .is_some_and(|member| match member.kind {
                    MemberKind::HotKey | MemberKind::Offline => true,
                    MemberKind::Programmatic { .. } | MemberKind::Vector => false,
                });
        let amount = |built: &Wrapped| {
            let executes =
                reach(&built.1).is_some_and(|(_, executor, sync)| sync || executor.is_some());
            squads_refill_lamports(&built.0, executes, member_signs)
        };
        let lamports = amount(&plain);
        let balance = read(&from).map_or(0, |account| account.lamports);
        let spent = moved_out(stored, &from);
        if !can_pay(balance, spent, lamports) {
            let left_out = Refill::CannotPay {
                from,
                to,
                lamports,
                balance,
            };
            return (plain, Some(left_out));
        }
        let try_with = |lamports: u64| -> Option<Wrapped> {
            let mut with = stored.to_vec();
            with.push(refill_instruction(&from, &to, lamports));
            let built = self.squads_wire(at, tx, &with, read, blockhash).ok()?;
            if reach(&built.1).as_ref() != Some(&goes) || built.0.too_large() {
                return None;
            }
            // Left for later, the execution has to fit a transaction of
            // its own, with the refill in what it runs.
            let (_, executor, sync) = &goes;
            if !*sync && executor.is_none() {
                self.execution_fits(at, tx, &with, read, blockhash)
                    .then_some(())?;
            }
            Some(built)
        };
        // The amount stands once the transaction that carries it says the
        // same fee.
        let built = try_with(lamports).filter(|built| amount(built) == lamports);
        match built {
            Some(built) => (built, Some(Refill::Added { from, to, lamports })),
            None => (plain, Some(Refill::DoesNotFit { from, to })),
        }
    }

    /// Whether the proposal's execution, run by the acting member and paid
    /// by this plan's fee payer, fits one transaction once `stored` is what
    /// the vault runs.
    fn execution_fits<'a>(
        &self,
        at: &SquadsAt<'_>,
        tx: &DecodedTx,
        stored: &[Instruction],
        read: impl Fn(&Pubkey) -> Option<&'a RawAccount> + Copy,
        blockhash: Hash,
    ) -> bool {
        let squads = at.plan;
        let execute = squads
            .squad
            .execute(at.index, squads.vault_index, stored, &squads.member);
        let limit = tx.stated_cu_limit().saturating_add(SQUADS_OVERHEAD_CU);
        let mut context = Vec::new();
        compile_and_wrap(
            self,
            squads,
            tx,
            &[execute],
            &[squads.member],
            limit,
            read,
            blockhash,
            &mut context,
        )
        .is_ok()
    }

    /// `tx` wrapped for the programmatic signers, then the Vector wallets.
    fn wrap_keyless<'a>(
        &self,
        tx: &DecodedTx,
        read: impl Fn(&Pubkey) -> Option<&'a RawAccount> + Copy,
        blockhash: Hash,
    ) -> Result<Wrapped, AdaptError> {
        let mut current = tx.clone();
        let mut steps = Vec::new();
        let mut context = Vec::new();
        // Programmatic first so a Vector wrap can cover the `Execute`.
        if let Some(planned) = &self.nonce {
            let (wire, wrap_steps) = wrap_programmatic_plans(
                self,
                &self.programmatic,
                planned,
                &current,
                read,
                blockhash,
            )?;
            steps.extend(wrap_steps);
            current = decode_v1_like_transaction(&wire)
                .map_err(|err| AdaptError::Message(err.to_string()))?;
        }
        if !self.vector.is_empty() {
            let (wire, wrap_steps) =
                wrap_vector_plans(self, &self.vector, &current, read, blockhash, &mut context)?;
            steps.extend(wrap_steps);
            current = decode_v1_like_transaction(&wire)
                .map_err(|err| AdaptError::Message(err.to_string()))?;
        }
        Ok((current, steps, context))
    }

    /// `plain`, the wrap of `tx`, again with the refill of `ask` inside what
    /// the wallet authorizes, for the fee the wrap pays (D29). It is left out,
    /// and `plain` goes as it is, when the balance read says the wallet
    /// cannot pay it or the transaction with it does not fit.
    fn refilled<'a>(
        &self,
        tx: &DecodedTx,
        ask: RefillAsk,
        plain: Wrapped,
        read: impl Fn(&Pubkey) -> Option<&'a RawAccount> + Copy,
        blockhash: Hash,
    ) -> Result<(Wrapped, Option<Refill>), AdaptError> {
        let RefillAsk { from, to } = ask;
        // The refill adds no signature and leaves the priority fee as it is,
        // so the fee of the plain wrap is the fee of the refilled one.
        let lamports = plain.0.fee_lamports();
        // The wallet's account was read with the plan's: one that does not
        // exist holds nothing.
        let balance = read(&from).map_or(0, |account| account.lamports);
        if !can_pay(
            balance,
            moved_out(&tx.native_instructions(), &from),
            lamports,
        ) {
            let left_out = Refill::CannotPay {
                from,
                to,
                lamports,
                balance,
            };
            return Ok((plain, Some(left_out)));
        }
        let built = with_refill(tx, &ask, lamports)
            .map_err(AdaptError::from)
            .and_then(|with| self.wrap_keyless(&with, read, blockhash));
        match built {
            Ok(wrapped) if wrapped.0.fee_lamports() == lamports && !wrapped.0.too_large() => {
                Ok((wrapped, Some(Refill::Added { from, to, lamports })))
            }
            // Over the size the chain takes, or a wrap that cannot carry one
            // more instruction: the transaction goes as it would have.
            Ok(_) | Err(_) => Ok((plain, Some(Refill::DoesNotFit { from, to }))),
        }
    }
}

/// A transaction wrapped for the wallets without a key, the steps that did
/// it, and the Vector accounts as they were read.
type Wrapped = (DecodedTx, Vec<AdaptedStep>, Vec<VectorContext>);

/// What a vault's rebuild knows once the multisig is read.
#[derive(Clone, Copy)]
struct SquadsAt<'a> {
    plan: &'a SquadsPlan,
    state: &'a SquadState,
    /// The number the stored transaction gets.
    index: u64,
    chosen: &'a [ChosenMember],
    shapes: &'a [ProposalShape],
    structural: &'a HeldBack,
}

/// How far a vault's transaction goes: run at once by these signers, or
/// proposed with these voters and this executor.
fn reach(steps: &[AdaptedStep]) -> Option<(Vec<Pubkey>, Option<Pubkey>, bool)> {
    steps.iter().find_map(|step| match step {
        AdaptedStep::SquadsSync { signers, .. } => Some((signers.clone(), None, true)),
        AdaptedStep::Squads {
            voters, executor, ..
        } => Some((voters.clone(), *executor, false)),
        AdaptedStep::Programmatic { .. } | AdaptedStep::Vector { .. } => None,
    })
}

/// Why the fullest shape has no execute, when it is permissions or the
/// threshold rather than size.
fn structural_held_back(
    state: &crate::wallets::squads::SquadState,
    chosen: &[ChosenMember],
) -> HeldBack {
    if state.time_lock != 0 {
        return HeldBack::TimeLock;
    }
    let missing = state.threshold;
    let voters = usable_voters(chosen, &[], false);
    if (voters.len() as u16) < missing {
        return HeldBack::Votes {
            missing: missing.saturating_sub(voters.len() as u16),
        };
    }
    if executor_for(&voters, chosen, false).is_none() {
        return HeldBack::NoExecutor;
    }
    // Enough voters and an executor, but time lock already handled: the
    // fullest shape still omits execute only when votes do not reach the
    // threshold after filtering — already covered by Votes.
    HeldBack::Votes {
        missing: missing.saturating_sub(voters.len() as u16).max(1),
    }
}

/// Compile the Squads instructions for `shape` and wrap the signers it needs.
/// Refuse when the result is too large. Compute is not estimated here: the
/// wrap caps at the network maximum, and [`wallet_flows::adapt::rebuild`]
/// measures what it uses. Stacking the site's limit with wrap overhead used
/// to refuse shapes that would have fit once simulated (e.g. 1.4M + 100k).
#[allow(clippy::too_many_arguments)]
fn try_squads_shape<'a>(
    plan: &AdaptPlan,
    squads: &SquadsPlan,
    site: &DecodedTx,
    stored: &[Instruction],
    index: u64,
    shape: &ProposalShape,
    chosen: &[ChosenMember],
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
    blockhash: Hash,
    context: &mut Vec<VectorContext>,
) -> Result<BuiltShape, Result<AdaptError, ShapeSkip>> {
    let shape = &arrange(squads.member, shape, chosen).ok_or(Err(ShapeSkip::Order))?;
    let create = squads
        .squad
        .create_transaction(
            index,
            squads.vault_index,
            stored,
            &squads.member,
            &plan.fee_payer,
        )
        .ok_or_else(|| {
            Ok(AdaptError::Message(
                "the transaction names more accounts than a proposal can store".into(),
            ))
        })?;
    let mut instructions = vec![
        create,
        squads
            .squad
            .create_proposal(index, &squads.member, &plan.fee_payer),
    ];
    for voter in &shape.voters {
        instructions.push(squads.squad.approve(index, voter));
    }
    if let Some(executor) = &shape.executor {
        instructions.push(
            squads
                .squad
                .execute(index, squads.vault_index, stored, executor),
        );
    }
    let limit = if shape.executor.is_some() {
        site.stated_cu_limit().saturating_add(SQUADS_OVERHEAD_CU)
    } else {
        SQUADS_OVERHEAD_CU
    };
    let mut signers: Vec<Pubkey> = vec![squads.member];
    for voter in &shape.voters {
        if !signers.contains(voter) {
            signers.push(*voter);
        }
    }
    if let Some(executor) = shape.executor {
        if !signers.contains(&executor) {
            signers.push(executor);
        }
    }
    let (wire, wrap_steps) = compile_and_wrap(
        plan,
        squads,
        site,
        &instructions,
        &signers,
        limit,
        read,
        blockhash,
        context,
    )?;
    Ok((wire, wrap_steps, shape.clone()))
}

/// The members that run the site's instructions at once through a smart
/// account's `executeTransactionSync`: the acting member, then the voters
/// and the executor of `fullest`. `None` when that is not a smart account,
/// a time lock holds execution, `fullest` does not execute, or the members
/// do not hold every permission and enough votes between them, as the
/// program checks.
fn sync_signers(
    squads: &SquadsPlan,
    state: &SquadState,
    chosen: &[ChosenMember],
    fullest: Option<&ProposalShape>,
) -> Option<Vec<Pubkey>> {
    if squads.squad.program != SquadsProgram::SmartAccount || state.time_lock != 0 {
        return None;
    }
    let shape = fullest?;
    let executor = shape.executor?;
    let mut signers = vec![squads.member];
    for key in shape.voters.iter().copied().chain([executor]) {
        if !signers.contains(&key) {
            signers.push(key);
        }
    }
    if signers
        .iter()
        .any(|key| !chosen.iter().any(|member| member.address == *key))
    {
        return None;
    }
    let permissions = |key: &Pubkey| {
        state
            .members
            .iter()
            .find(|member| member.key == *key)
            .map_or(0, |member| member.permissions)
    };
    let held = signers.iter().fold(0, |held, key| held | permissions(key));
    let votes = signers
        .iter()
        .filter(|key| permissions(key) & PERMISSION_VOTE != 0)
        .count();
    (held & PERMISSION_ALL == PERMISSION_ALL && votes >= usize::from(state.threshold))
        .then_some(signers)
}

/// Compile one `executeTransactionSync` that `signers` sign, and wrap those
/// of them without a key.
#[allow(clippy::too_many_arguments)]
fn try_sync<'a>(
    plan: &AdaptPlan,
    squads: &SquadsPlan,
    site: &DecodedTx,
    stored: &[Instruction],
    signers: &[Pubkey],
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
    blockhash: Hash,
    context: &mut Vec<VectorContext>,
) -> Result<(Vec<u8>, Vec<AdaptedStep>), Result<AdaptError, ShapeSkip>> {
    let execute = squads
        .squad
        .execute_sync(squads.vault_index, stored, signers)
        .ok_or_else(|| {
            Ok(AdaptError::Message(
                "the transaction names more accounts than one instruction can".into(),
            ))
        })?;
    let limit = site.stated_cu_limit().saturating_add(SQUADS_OVERHEAD_CU);
    compile_and_wrap(
        plan,
        squads,
        site,
        &[execute],
        signers,
        limit,
        read,
        blockhash,
        context,
    )
}

/// Compile `instructions`, paid by the plan's fee payer, under a compute
/// limit of `limit`, then wrap the members among `signers` that sign through
/// a programmatic authorization or a Vector `Advance`. Refuse when the result
/// is too large.
#[allow(clippy::too_many_arguments)]
fn compile_and_wrap<'a>(
    plan: &AdaptPlan,
    squads: &SquadsPlan,
    site: &DecodedTx,
    instructions: &[Instruction],
    signers: &[Pubkey],
    limit: u32,
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
    blockhash: Hash,
    context: &mut Vec<VectorContext>,
) -> Result<(Vec<u8>, Vec<AdaptedStep>), Result<AdaptError, ShapeSkip>> {
    let config = site.budget.rebuilt_config(limit);
    let wire = compile_message_for(
        &plan.fee_payer,
        instructions,
        blockhash,
        config,
        &plan.typed.clone().with(&site.typed_signers()),
    )
    .map_err(|err| shape_error(err.into()))?
    .wire;
    let mut current = decode_v1_like_transaction(&wire)
        .map_err(|err| Ok(AdaptError::Message(err.to_string())))?;

    let vector_plans: Vec<&VectorPlan> = squads
        .members
        .iter()
        .filter(|member| signers.contains(&member.address))
        .filter_map(|member| member.vector.as_ref())
        .collect();
    let programmatic_plans: Vec<&ProgrammaticPlan> = squads
        .members
        .iter()
        .filter(|member| signers.contains(&member.address))
        .filter_map(|member| member.programmatic.as_ref())
        .collect();
    let nonce = squads.members.iter().find_map(|member| {
        if !signers.contains(&member.address) {
            return None;
        }
        member.nonce.map(|account| NoncePlan {
            owner: member.label.clone(),
            account,
        })
    });

    // Programmatic first: its `Execute` is left at the top level for the
    // Vector wrap to cover. The Vector message includes that signature.
    let mut wrap_steps = Vec::new();
    let mut context_local = Vec::new();
    if !programmatic_plans.is_empty() {
        let plans: Vec<ProgrammaticPlan> = programmatic_plans.into_iter().cloned().collect();
        let planned = nonce.ok_or_else(|| {
            Ok(AdaptError::NoNonce(
                plans
                    .first()
                    .map(|plan| plan.label.clone())
                    .unwrap_or_default(),
            ))
        })?;
        let (wire, steps) =
            wrap_programmatic_plans(plan, &plans, &planned, &current, &read, blockhash)
                .map_err(shape_error)?;
        wrap_steps.extend(steps);
        current = decode_v1_like_transaction(&wire)
            .map_err(|err| Ok(AdaptError::Message(err.to_string())))?;
    }
    if !vector_plans.is_empty() {
        let plans: Vec<VectorPlan> = vector_plans.into_iter().cloned().collect();
        let (wire, steps) =
            wrap_vector_plans(plan, &plans, &current, read, blockhash, &mut context_local)
                .map_err(shape_error)?;
        wrap_steps.extend(steps);
        current = decode_v1_like_transaction(&wire)
            .map_err(|err| Ok(AdaptError::Message(err.to_string())))?;
    }
    context.extend(context_local);
    Ok((current.wire, wrap_steps))
}

/// `shape` with its approvals in an order where every instruction a
/// programmatic member signs sits next to the others, for one `Execute`, and
/// every instruction a Vector member signs too when some order does, for one
/// `Passthrough`. When the executor makes that impossible, another member
/// that may execute takes its place. `None` when none keeps the programmatic
/// members' together.
fn arrange(
    creator: Pubkey,
    shape: &ProposalShape,
    chosen: &[ChosenMember],
) -> Option<ProposalShape> {
    let advances = |address: &Pubkey| {
        chosen
            .iter()
            .find(|member| member.address == *address)
            .and_then(|member| member.kind.advances())
    };
    let executors: Vec<Option<Pubkey>> = match shape.executor {
        None => vec![None],
        Some(first) => std::iter::once(first)
            .chain(
                chosen
                    .iter()
                    .filter(|member| {
                        member.kind != MemberKind::Offline
                            && member.permissions & PERMISSION_EXECUTE != 0
                    })
                    .map(|member| member.address),
            )
            .map(Some)
            .collect(),
    };
    // Both kinds together with any executor first, then programmatic only.
    [true, false].into_iter().find_map(|vector_too| {
        executors.iter().find_map(|executor| {
            keyless_together(
                Some(creator),
                &shape.voters,
                *executor,
                advances,
                vector_too,
            )
            .map(|voters| ProposalShape {
                voters,
                executor: *executor,
            })
        })
    })
}

/// Whether a co-voter can take part: a programmatic signer with a nonce of
/// its own, a Vector wallet whose account is ready to sign.
fn co_voter_can_sign<'a>(
    member: &PlannedMember,
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
) -> bool {
    match (&member.vector, member.kind) {
        (Some(vector), _) => vector_wrap(vector, read).is_ok(),
        (None, MemberKind::Programmatic { .. }) => member.nonce.is_some(),
        (None, MemberKind::Vector) => false,
        (None, MemberKind::HotKey | MemberKind::Offline) => true,
    }
}

fn shape_error(error: AdaptError) -> Result<AdaptError, ShapeSkip> {
    match error.too_large() {
        Some((bytes, max)) => Err(ShapeSkip::Size(bytes, max)),
        None => Ok(error),
    }
}

/// The Clock sysvar, whose first eight bytes are the slot.
const CLOCK_SYSVAR: Pubkey = solana_sdk_ids::sysvar::clock::ID;

/// The slot the Clock sysvar, as read with the plan's accounts, says it is.
fn slot_now<'a>(read: impl Fn(&Pubkey) -> Option<&'a RawAccount>) -> Result<u64, AdaptError> {
    read(&CLOCK_SYSVAR)
        .filter(|clock| clock.owner == solana_sdk_ids::sysvar::ID)
        .and_then(|clock| clock.data.get(..8))
        .and_then(|slot| slot.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or(AdaptError::NoClock)
}

fn wrap_vector_plans<'a>(
    plan: &AdaptPlan,
    vectors: &[VectorPlan],
    current: &DecodedTx,
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
    blockhash: Hash,
    context: &mut Vec<VectorContext>,
) -> Result<(Vec<u8>, Vec<AdaptedStep>), AdaptError> {
    let mut wraps = Vec::new();
    for vector in vectors {
        let (wrap, known) = vector_wrap(vector, &read)?;
        context.push(known);
        wraps.push(wrap);
    }
    let slot = slot_now(&read)?;
    let wire = wrap_for_vector_for_signers(
        current,
        &wraps,
        plan.fee_payer,
        blockhash,
        slot,
        &plan.typed,
    )?;
    let steps = vectors
        .iter()
        .map(|vector| AdaptedStep::Vector {
            wallet: vector.label.clone(),
            scheme: vector.scheme,
            address: vector.address,
        })
        .collect();
    Ok((wire, steps))
}

/// The wrap for one Vector account and what a signer needs to know of it,
/// after checking the account on chain is the one the wallet was made for.
fn vector_wrap<'a>(
    vector: &VectorPlan,
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
) -> Result<(VectorWrap, VectorContext), AdaptError> {
    let raw =
        read(&vector.account).ok_or_else(|| AdaptError::NotInitialized(vector.label.clone()))?;
    let account =
        VectorAccount::parse(&crate::wallets::vector::PROGRAM_ID, raw).map_err(|error| {
            AdaptError::VectorAccount {
                wallet: vector.label.clone(),
                error,
            }
        })?;
    // An account of another key is named as such; one the program's
    // `Migrate` moved to another scheme says so, unless it moved it to the
    // key the wallet signs with now.
    let origin = vector
        .origin
        .as_ref()
        .map(|(scheme, key)| (*scheme, key.as_slice()));
    account
        .check_for_of(vector.scheme, &vector.key, origin)
        .map_err(|error| match error {
            VectorError::OtherAccount => AdaptError::OtherKey(vector.label.clone()),
            error => AdaptError::VectorAccount {
                wallet: vector.label.clone(),
                error,
            },
        })?;
    let current_key = account
        .current_key()
        .map_or_else(|| vector.key.clone(), <[u8]>::to_vec);
    // The lowest leaf the chain accepts, raised to what a key device asked
    // for, and to this device's own count of the key the account holds.
    let own_floor = vector
        .key_floor
        .as_ref()
        .filter(|(key, _)| *key == current_key)
        .map_or(0, |(_, floor)| *floor);
    let leaf_floor = account
        .next_leaf()
        .unwrap_or(0)
        .max(vector.leaf_floor.unwrap_or(0))
        .max(own_floor);
    let rotates = match vector.scheme {
        SchemeId::Xmss if must_rotate(leaf_floor) => Some(format!(
            "{} has few XMSS leaves left, so only a move to a new key can be sent. Use Rotate key on its row, on the device that holds its key, and send that first.",
            vector.label
        )),
        SchemeId::Xmss | SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
    };
    // What the account's `Verify` names for it to hold next, as the verifier
    // reads it. An XMSS key that stays names itself at the leaf after the
    // lowest one the chain accepts now, which fixes the leaf it signs with;
    // one it moves to starts at leaf 0.
    let wrong_next = |error| AdaptError::VectorAccount {
        wallet: vector.label.clone(),
        error,
    };
    let next_key = match rotates {
        None if vector.scheme == SchemeId::Xmss => {
            Some(xmss_keep(&current_key, leaf_floor).map_err(wrong_next)?)
        }
        None => None,
        Some(missing) => {
            let next = vector
                .next_key
                .clone()
                .ok_or(AdaptError::Message(missing))?;
            if next == current_key {
                return Err(AdaptError::Message(format!(
                    "{} already holds the next key stored for it. Install it on the device that keeps the key, then scan or make the key after it.",
                    vector.label
                )));
            }
            Some(xmss_rotate(&next).map_err(wrong_next)?)
        }
    };
    let known = VectorContext {
        account: vector.account,
        scheme: vector.scheme,
        nonce: Some(account.nonce),
        key: Some(current_key),
        leaf_floor,
        cannot_sign: None,
    };
    Ok((
        VectorWrap {
            account: vector.account,
            scheme: vector.scheme,
            nonce: account.nonce,
            next_key,
        },
        known,
    ))
}

fn wrap_programmatic_plans<'a>(
    plan: &AdaptPlan,
    programmatic: &[ProgrammaticPlan],
    planned: &NoncePlan,
    current: &DecodedTx,
    read: impl Fn(&Pubkey) -> Option<&'a RawAccount>,
    blockhash: Hash,
) -> Result<(Vec<u8>, Vec<AdaptedStep>), AdaptError> {
    let nonce = read(&planned.account)
        .ok_or_else(|| AdaptError::NotOnChain(format!("The nonce account of {}", planned.owner)))?;
    let nonce = Some(nonce)
        .filter(|account| account.owner == ED25519_SIGNER_PROGRAM_ID)
        .and_then(|account| SignerNonce::parse(planned.account, &account.data))
        .ok_or_else(|| AdaptError::Unreadable(format!("the nonce account of {}", planned.owner)))?;
    if !programmatic
        .iter()
        .any(|member| member.address == nonce.authority)
    {
        return Err(AdaptError::ForeignNonce(planned.owner.clone()));
    }
    let authorities: Vec<Pubkey> = programmatic.iter().map(|member| member.authority).collect();
    let wire = wrap_for_programmatic_for_signers(
        current,
        &authorities,
        nonce,
        plan.fee_payer,
        blockhash,
        &plan.typed,
    )?;
    let steps = programmatic
        .iter()
        .map(|member| AdaptedStep::Programmatic {
            wallet: member.label.clone(),
            authority: member.authority,
            address: member.address,
        })
        .collect();
    Ok((wire, steps))
}
