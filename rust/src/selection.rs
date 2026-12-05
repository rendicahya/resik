//! Target ID parsing and selection by `--all` or `--only`.

use crate::args::UsageError;
use crate::model::Target;

/// Normalizes `--only` input into a distinct, lowercase list of target IDs.
pub fn parse_id_list(value: &str) -> Result<Vec<String>, UsageError> {
    let mut ids: Vec<String> = Vec::new();
    for part in value.split(',') {
        let id = part.trim().to_lowercase();
        if id.is_empty() {
            return Err(UsageError(
                "--only contains an empty target ID. Use a comma-separated list such as: --only uv,pip".to_string(),
            ));
        }
        if !crate::model::is_valid_target_id(&id) {
            return Err(UsageError(format!(
                "Invalid target ID '{}'. Target IDs contain only lowercase letters, digits, and hyphens.",
                part.trim()
            )));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(UsageError("--only requires at least one target ID.".to_string()));
    }
    Ok(ids)
}

/// The indexes of the targets selected by `--all` or `--only`, in catalog
/// order.
pub fn resolve(targets: &[Box<dyn Target>], all: bool, only: Option<&str>) -> Result<Vec<usize>, UsageError> {
    if all && only.is_some() {
        return Err(UsageError("--all and --only cannot be used together.".to_string()));
    }
    let Some(only) = only else {
        if !all {
            return Err(UsageError("No targets selected. Use --all or --only <id>[,<id>...].".to_string()));
        }
        // Targets that remove user data must be named with --only.
        return Ok((0..targets.len()).filter(|&i| !targets[i].meta().explicit_only).collect());
    };

    let requested = parse_id_list(only)?;
    let known: Vec<&str> = targets.iter().map(|t| t.meta().id.as_str()).collect();
    let unknown: Vec<&str> = requested.iter().map(String::as_str).filter(|id| !known.contains(id)).collect();
    if !unknown.is_empty() {
        let available = if known.is_empty() { "(none registered)".to_string() } else { known.join(", ") };
        return Err(UsageError(format!(
            "Unknown target ID(s): {}. Available targets: {available}",
            unknown.join(", ")
        )));
    }
    Ok((0..targets.len()).filter(|&i| requested.iter().any(|id| *id == targets[i].meta().id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::FakeTarget;

    fn catalog() -> Vec<Box<dyn Target>> {
        vec![
            Box::new(FakeTarget::new("uv", Some(1))),
            Box::new(FakeTarget::new("pip", Some(2))),
            Box::new(FakeTarget::new("recycle-bin", Some(3)).with_meta(|m| m.explicit_only())),
        ]
    }

    #[test]
    fn id_list_is_trimmed_lowercased_and_distinct() {
        assert_eq!(parse_id_list(" UV, pip ,uv").unwrap(), vec!["uv", "pip"]);
    }

    #[test]
    fn id_list_errors() {
        assert_eq!(
            parse_id_list("uv,,pip").unwrap_err().0,
            "--only contains an empty target ID. Use a comma-separated list such as: --only uv,pip"
        );
        assert_eq!(
            parse_id_list("u_v").unwrap_err().0,
            "Invalid target ID 'u_v'. Target IDs contain only lowercase letters, digits, and hyphens."
        );
    }

    #[test]
    fn all_skips_explicit_only_targets() {
        assert_eq!(resolve(&catalog(), true, None).unwrap(), vec![0, 1]);
    }

    #[test]
    fn only_keeps_catalog_order_and_allows_explicit_targets() {
        assert_eq!(resolve(&catalog(), false, Some("recycle-bin,uv")).unwrap(), vec![0, 2]);
    }

    #[test]
    fn selection_errors() {
        let c = catalog();
        assert_eq!(resolve(&c, true, Some("uv")).unwrap_err().0, "--all and --only cannot be used together.");
        assert_eq!(resolve(&c, false, None).unwrap_err().0, "No targets selected. Use --all or --only <id>[,<id>...].");
        assert_eq!(
            resolve(&c, false, Some("uv,nope,zzz")).unwrap_err().0,
            "Unknown target ID(s): nope, zzz. Available targets: uv, pip, recycle-bin"
        );
        assert_eq!(
            resolve(&[], false, Some("uv")).unwrap_err().0,
            "Unknown target ID(s): uv. Available targets: (none registered)"
        );
    }
}
