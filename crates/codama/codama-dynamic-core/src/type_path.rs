use crate::{DynamicError, DynamicResult, MAX_TYPE_DEPTH};
use codama_errors::CodamaError;
use codama_nodes::{DefinedTypeNode, NodeRef, Path};
use codama_visitors_core::{LinkableDictionary, NodePath, ResolveTypePathOptions};

/// Resolves `path` against the type at the end of `source`, as upstream's
/// function of that name does: `.config` selects the field of a struct, and
/// `[0]` an item of a tuple, an array or a set.
///
/// Upstream follows any number of links at each segment, and compares each with
/// all those before it. Here a path has at most [`MAX_TYPE_DEPTH`] segments and
/// follows at most that many links at each.
pub fn resolve_type_path<'a>(
    source: &NodePath<'a>,
    path: &Path,
    linkables: &LinkableDictionary<'a>,
    options: ResolveTypePathOptions,
) -> DynamicResult<NodePath<'a>> {
    resolve_type_path_within(source, path, linkables, options, |_| Ok(()))
}

/// [`resolve_type_path`] for a caller that resolves many. It tells `spend` of
/// each link it follows and each field it may have to look at, before it does,
/// and stops at the error `spend` gives.
pub fn resolve_type_path_within<'a>(
    source: &NodePath<'a>,
    path: &Path,
    linkables: &LinkableDictionary<'a>,
    options: ResolveTypePathOptions,
    spend: impl Fn(usize) -> DynamicResult<()>,
) -> DynamicResult<NodePath<'a>> {
    let mut current = source.clone();
    let segments = path.segments();
    if segments.len() > MAX_TYPE_DEPTH {
        return Err(DynamicError::TypeTooDeep(MAX_TYPE_DEPTH));
    }
    for segment in segments {
        // With its links followed, all that is left to upstream is the segment.
        let container = follow_links(current, linkables, &spend)?;
        if let Some(NodeRef::StructType(node)) = container.last() {
            spend(node.fields.len())?;
        }
        let segment: Path = segment.to_string().parse()?;
        current = codama_visitors_core::resolve_type_path(&container, &segment, linkables, options)
            .map_err(CodamaError::from)?;
    }
    Ok(current)
}

/// The type a struct field, an enum variant or a link stands for. Anything else
/// is returned as it is.
fn follow_links<'a>(
    mut path: NodePath<'a>,
    linkables: &LinkableDictionary<'a>,
    spend: impl Fn(usize) -> DynamicResult<()>,
) -> DynamicResult<NodePath<'a>> {
    for _ in 0..=MAX_TYPE_DEPTH {
        spend(1)?;
        match path.last() {
            Some(NodeRef::StructFieldType(field)) => path.push(&*field.r#type),
            Some(NodeRef::EnumVariantType(variant)) => match variant.data.as_ref() {
                Some(data) => path.push(data),
                None => return Ok(path),
            },
            Some(NodeRef::DefinedTypeLink(_)) => {
                let linked = linkables.get_path_or_err(&path)?;
                match linked.last() {
                    Some(NodeRef::DefinedType(DefinedTypeNode { r#type, .. })) => {
                        path = linked.child(&**r#type);
                    }
                    _ => return Ok(path),
                }
            }
            _ => return Ok(path),
        }
    }
    Err(DynamicError::TypeTooDeep(MAX_TYPE_DEPTH))
}
