//! The rows that come from this app itself, for the command line and beside the
//! results of macOS.
use super::*;

pub(super) struct LocalCatalog {
    pub(super) catalog: crate::catalog::Catalog,
    pub(super) config_revision: u64,
    pub(super) applications_revision: u64,
    pub(super) ranking_revision: u64,
    pub(super) usage_revision: u64,
}
fn base(state: &SharedState) -> Vec<rustcast_core::Command> {
    crate::applications::merge(
        &crate::management_commands::catalog(&state.configuration.current().commands),
        &state.applications,
    )
}
pub(in crate::runtime) fn local(state: &SharedState, query: &str, limit: usize) -> Vec<rustcast_core::Command> {
    with_local(state, query, limit, |catalog, rows| rows.into_iter().map(|i| catalog.command(i).clone()).collect())
}
fn with_local<T>(state: &SharedState, query: &str, limit: usize, use_rows: impl FnOnce(&crate::catalog::Catalog, Vec<usize>) -> T) -> T {
    let mut slot = state.system.local_catalog.lock().unwrap_or_else(|p| p.into_inner());
    let prepared = slot.get_or_insert_with(|| {
        let mut catalog = crate::catalog::Catalog::new(base(state));
        catalog.prepare_recency(state.ranking.entries());
        catalog.learn_from(state.ranking.queries.reader());
        catalog.set_usage(state.activity.counts.clone());
        LocalCatalog { catalog, config_revision: state.configuration.revision,
            applications_revision: state.applications_revision,
            ranking_revision: state.ranking.revision, usage_revision: state.activity.usage_revision }
    });
    if prepared.config_revision != state.configuration.revision
        || prepared.applications_revision != state.applications_revision
    {
        prepared.catalog.replace(base(state));
        prepared.config_revision = state.configuration.revision;
        prepared.applications_revision = state.applications_revision;
    }
    if prepared.ranking_revision != state.ranking.revision {
        prepared.catalog.prepare_recency(state.ranking.entries());
        prepared.ranking_revision = state.ranking.revision;
    }
    if prepared.usage_revision != state.activity.usage_revision {
        prepared.catalog.set_usage(state.activity.counts.clone());
        prepared.usage_revision = state.activity.usage_revision;
    }
    use_rows(&prepared.catalog, prepared.catalog.search(query, limit))
}
/// The configured commands; `all` adds the standard commands, discovered
/// applications and System Settings panes, which `run` also accepts.
pub(in crate::runtime) fn cli_commands(state: &SharedState, all: bool) -> Vec<rustcast_core::Command> {
    let configured = &state.configuration.current().commands;
    let mut commands = configured.clone();
    if all {
        let ids: std::collections::HashSet<_> = configured.iter().map(|c| command_key(&c.id)).collect();
        commands.extend(base(state).into_iter().filter(|c| !ids.contains(&command_key(&c.id))));
    }
    commands
}
pub(in crate::runtime) fn cli_local_search(
    state: &SharedState,
    request: &serde_json::Value,
) -> Vec<rustcast_core::Command> {
    let query = request["query"].as_str().unwrap_or("");
    let mode = request["mode"].as_str().unwrap_or("commands");
    let limit = request["limit"].as_i64().unwrap_or(100);
    if mode == "snippets" {
        // Same order as the Search Snippets launcher scope.
        return with_local(state, query, 0, |catalog, mut rows| {
            rows.retain(|&i| catalog.command(i).kind == "snippet");
            if query.is_empty() {
                catalog.sort_recent_first(&mut rows);
            }
            rows.into_iter()
                .take(if limit <= 0 { usize::MAX } else { limit as usize })
                .map(|i| catalog.command(i).clone())
                .collect()
        });
    }
    local(state, query, 0)
        .into_iter()
        .filter(|command| match mode {
            "quicklinks" => crate::session::LauncherScope::Quicklinks.matches(command),
            _ => true,
        })
        .take(if limit <= 0 { usize::MAX } else { limit as usize })
        .collect()
}
pub(super) fn combine(
    state: &SharedState,
    scope: Scope,
    query: &str,
    results: &Results,
    local_limit: usize,
    limit: usize,
) -> Vec<rustcast_core::Command> {
    if scope == Scope::MainTabs {
        with_local(state, query, local_limit, |catalog, rows| combine_local_rows(catalog, &rows, query, &results.commands, limit))
    } else if scope == Scope::Shortcuts {
        os::apple_shortcuts::merged(
            &results.commands,
            &state.configuration.current().commands,
            query,
        )
    } else {
        results.commands.clone()
    }
}
pub(super) fn combine_local_rows(catalog: &crate::catalog::Catalog, rows: &[usize], query: &str, tabs: &[rustcast_core::Command], limit: usize) -> Vec<rustcast_core::Command> {
    let ids: std::collections::HashSet<_> = tabs.iter().map(|c| &c.id).collect();
    let leads = catalog.leading(query);
    let (first, other): (Vec<usize>, Vec<usize>) = rows.iter()
        .filter(|&&i| !ids.contains(&catalog.command(i).id))
        .partition(|&&i| leads(i));
    let local = |rows: Vec<usize>| rows.into_iter().map(|i| catalog.command(i));
    local(first).chain(tabs.iter()).chain(local(other)).take(if limit == 0 { usize::MAX } else { limit }).cloned().collect()
}
