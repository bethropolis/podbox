//! Dynamic shell-completion candidates derived from Podbox state.

use usage_rs::complete::{Candidate, CandidateKind};

/// Managed config stems used by the dynamic completion callbacks.
///
/// Completion must stay read-only and must not fail when the config directory
/// is absent: `list_configs()` returns an empty list in that case.
pub fn managed_container_names() -> Vec<Candidate<'static>> {
    let mut names: Vec<String> = crate::config::list_configs()
        .into_iter()
        .filter_map(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| Candidate::new(name).with_kind(CandidateKind::Command))
        .collect()
}
