use crate::resolver::{program_address, unsupported, Found, Run};
use crate::{parse_address, value_to_address};
use codama_dynamic_codecs_v2::{Evaluator, Linkables, Value};
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{
    ConstantPdaSeedNode, ConstantPdaSeedValue, NodeRef, PdaNode, PdaSeedNode, PdaValueNode,
    PdaValuePda, PdaValueProgramId, TypeNode, VariablePdaSeedNode,
};
use solana_pubkey::Pubkey;
use std::collections::HashMap;

/// A program address has at most 16 seeds of 32 bytes, its bump among them.
const MAX_SEEDS: usize = 15;
const MAX_SEED_BYTES: usize = 32;

/// The work of deriving an address, which hashes its seeds a few times.
const DERIVE_WORK: usize = 1 << 11;

/// Derives the PDA at the end of `path` on its own, from the values of its
/// variable seeds. Its program is `program`, or else the one the PDA names, or
/// else the one that defines it.
///
/// `path` starts at the root whose `linkables` these are.
pub fn resolve_standalone_pda<'a>(
    path: &NodePath<'a>,
    linkables: &Linkables<'a>,
    program: Option<&Pubkey>,
    seeds: &HashMap<String, Value>,
) -> DynamicResult<(Pubkey, u8)> {
    let program = match program {
        Some(program) => *program,
        None => pda_program(path)?,
    };
    let evaluator = Evaluator::new(linkables);
    let scope = ProvidedScope::default();
    derive(&evaluator, &scope, path, &program, |seed| {
        Ok(seeds.get(seed.identifier.as_str()).cloned())
    })
}

impl<'a> Run<'_, 'a> {
    pub(crate) fn pda(
        &self,
        node: &'a PdaValueNode,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Found> {
        let around = self.with.path.child(node);
        let path = match &*node.pda {
            PdaValuePda::Pda(pda) => around.child(pda),
            PdaValuePda::PdaLink(link) => {
                self.with.linkables.get_path_or_err(&around.child(link))?
            }
            other => return Err(unsupported(other.into())),
        };
        let program = match &*node.program_id {
            None => pda_program(&path)?,
            Some(PdaValueProgramId::AccountValue(node)) => {
                self.seed_account(node.identifier.as_str())?
            }
            Some(PdaValueProgramId::DataValue(node)) => {
                let value = self.data_at(&node.path)?;
                let value =
                    value.ok_or_else(|| DynamicError::ArgumentMissing(node.path.to_string()))?;
                value_to_address(&value)?
            }
            Some(other) => return Err(unsupported(other.into())),
        };
        let (address, bump) = derive(&self.evaluator, &self.with.scope, &path, &program, |seed| {
            self.evaluator.spend(node.seeds.len())?;
            let given = node
                .seeds
                .iter()
                .find(|given| given.identifier == seed.identifier)
                .ok_or_else(|| {
                    DynamicError::FailedToDerivePda(format!(
                        "nothing says what the seed `{}` is",
                        seed.identifier
                    ))
                })?;
            self.seed(NodeRef::from(&*given.value), scope)
        })?;
        Ok(Found {
            address,
            bump: Some(bump),
        })
    }

    fn seed(&self, value: NodeRef<'a>, scope: &ProvidedScope<'a>) -> DynamicResult<Option<Value>> {
        let mut found = None;
        if let NodeRef::InjectedValue(value) = value {
            found = Some(self.injected(value, scope)?);
        }
        let (value, scope) = match &found {
            Some(found) => (found.node, &found.scope),
            None => (value, scope),
        };
        match value {
            NodeRef::AccountValue(node) => {
                let address = self.seed_account(node.identifier.as_str())?;
                Ok(Some(Value::PublicKey(address.to_bytes())))
            }
            value => self.input_value(value, scope),
        }
    }

    fn seed_account(&self, name: &str) -> DynamicResult<Pubkey> {
        let found = self.account_named(name)?.ok_or_else(|| {
            DynamicError::FailedToDerivePda(format!("it needs the account `{name}`, left out"))
        })?;
        Ok(found.address)
    }
}

/// The program of a PDA whose value names none.
fn pda_program(path: &NodePath<'_>) -> DynamicResult<Pubkey> {
    match &pda_at(path)?.program_id {
        Some(program) => parse_address(program),
        None => program_address(path),
    }
}

fn pda_at<'a>(path: &NodePath<'a>) -> DynamicResult<&'a PdaNode> {
    let node = path.last().ok_or(CodamaError::NodeNotFound)?;
    Ok(<&PdaNode>::try_from(node)?)
}

/// Derives the PDA at the end of `path`, its variable seeds from `variable`.
fn derive<'a>(
    evaluator: &Evaluator<'a>,
    scope: &ProvidedScope<'a>,
    path: &NodePath<'a>,
    program: &Pubkey,
    variable: impl Fn(&'a VariablePdaSeedNode) -> DynamicResult<Option<Value>>,
) -> DynamicResult<(Pubkey, u8)> {
    let pda = pda_at(path)?;
    let failed = |why: String| {
        DynamicError::FailedToDerivePda(format!("`{}`: {why}", pda.identifier.as_str()))
    };
    if pda.seeds.len() > MAX_SEEDS {
        return Err(failed(format!("it has {} seeds", pda.seeds.len())));
    }
    let mut seeds = Vec::with_capacity(pda.seeds.len());
    for seed in &pda.seeds {
        let around = path.child(seed);
        let (ty, value) = match seed {
            PdaSeedNode::Constant(seed) => {
                let value = constant(evaluator, scope, &around, program, seed)?;
                (&*seed.r#type, value)
            }
            PdaSeedNode::Variable(seed) => {
                let value = match variable(seed)? {
                    None | Some(Value::Option(None)) if !is_option(&seed.r#type) => {
                        return Err(failed(format!(
                            "the seed `{}` has no value",
                            seed.identifier.as_str()
                        )));
                    }
                    value => value.unwrap_or(Value::Option(None)),
                };
                (&*seed.r#type, value)
            }
            other => return Err(unsupported(other.into())),
        };
        let bytes = evaluator.encode(&around, scope, ty, &value)?;
        // `find_program_address` panics at one that is too long.
        if bytes.len() > MAX_SEED_BYTES {
            return Err(failed(format!("a seed takes {} bytes", bytes.len())));
        }
        seeds.push(bytes);
    }
    evaluator.spend(DERIVE_WORK)?;
    let seeds: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
    Pubkey::try_find_program_address(&seeds, program)
        .ok_or_else(|| failed("no bump gives an address".into()))
}

fn constant<'a>(
    evaluator: &Evaluator<'a>,
    scope: &ProvidedScope<'a>,
    around: &NodePath<'a>,
    program: &Pubkey,
    seed: &'a ConstantPdaSeedNode,
) -> DynamicResult<Value> {
    match &*seed.value {
        ConstantPdaSeedValue::ProgramIdValue(_) => Ok(Value::PublicKey(program.to_bytes())),
        value => evaluator.value(around, scope, value),
    }
}

/// Whether a type has bytes for nothing.
fn is_option(ty: &TypeNode) -> bool {
    matches!(
        ty,
        TypeNode::Option(_) | TypeNode::ZeroableOption(_) | TypeNode::RemainderOption(_)
    )
}
