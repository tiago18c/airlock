use crate::resolver::{Resolver, Run};
use codama_dynamic_core::{
    resolve_type_path_within, DynamicError, DynamicResult, ProvidedScope, ResolveTypePathOptions,
};
use codama_errors::CodamaError;
use codama_nodes::{NodeRef, Path};

pub(crate) fn reads_account_data(resolver: &Resolver<'_>) -> DynamicResult<bool> {
    let run = Run::new(resolver);
    for account in &resolver.node.accounts {
        if let Some(default) = &*account.default_value {
            if run.reads(NodeRef::from(default), &resolver.scope)? {
                return Ok(true);
            }
        }
    }
    for field in run.fields()? {
        let Some(NodeRef::StructFieldType(field)) = field.last() else {
            continue;
        };
        if let Some(default) = &*field.default_value {
            if run.reads(NodeRef::from(default), &resolver.scope)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl<'a> Run<'_, 'a> {
    /// Whether `node`, or anything in it, reads what an account holds.
    fn reads(&self, node: NodeRef<'a>, scope: &ProvidedScope<'a>) -> DynamicResult<bool> {
        let _level = self.evaluator.enter(1)?;
        self.evaluator.spend(1)?;
        match node {
            NodeRef::AccountDataValue(_) => return Ok(true),
            NodeRef::DataValue(node) => return self.crosses_accounts(&node.path),
            NodeRef::InjectedValue(node) => {
                self.evaluator.spend(scope.count())?;
                return match scope.find(node)? {
                    Some(found) => self.reads(found.node, &found.scope),
                    None => Ok(false),
                };
            }
            _ => {}
        }
        for child in node.children() {
            if self.reads(child, scope)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `path` leaves the instruction's data for that of an account. One
    /// that leads nowhere does not.
    fn crosses_accounts(&self, path: &Path) -> DynamicResult<bool> {
        let Some(data) = self.with.node.data.as_ref() else {
            return Ok(false);
        };
        let source = self.with.path.child(data);
        let resolves = |follow_account_links| {
            let options = ResolveTypePathOptions {
                follow_account_links,
            };
            let spend = |work| self.evaluator.spend(work);
            match resolve_type_path_within(&source, path, &self.with.linkables, options, spend) {
                Ok(_) => Ok(true),
                Err(DynamicError::Codama(CodamaError::CannotResolvePath { .. })) => Ok(false),
                Err(error) => Err(error),
            }
        };
        Ok(!resolves(false)? && resolves(true)?)
    }
}
