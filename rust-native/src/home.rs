//! What an empty search field shows: the pinned commands, and below them what
//! was opened last. Only the choices already kept for ranking are used.
use crate::catalog::Catalog;
use rustcast_core::{builtins, Command};

/// What the headings say, in the order they come.
pub const FAVORITES: &str = "Favorites";
pub const SUGGESTIONS: &str = "Suggestions";
/// Enough to be of use, few enough to see at a glance.
const SUGGESTED: usize = 5;

/// Rows of the catalogue, and how many of them are favorites.
pub fn rows(catalog: &Catalog, favorites: &[String]) -> (Vec<usize>, usize) {
    let enabled = |index: &usize| catalog.command(*index).enabled != Some(false);
    let start = |run| (0..catalog.len()).filter(enabled).find(|&index| builtins::of(catalog.command(index)).is_some_and(|builtin| builtin.run == run));
    let mut rows = shown(catalog, favorites);
    let pinned = rows.len();
    let mut recent: Vec<_> = (0..catalog.len()).filter(enabled).filter_map(|index| Some((catalog.opened_at(&catalog.command(index).id)?, index))).collect();
    recent.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for index in recent.into_iter().map(|(_, index)| index).chain(builtins::START.iter().filter_map(|run| start(*run))) {
        if rows.len() == pinned + SUGGESTED {
            break;
        }
        if !rows.contains(&index) {
            rows.push(index);
        }
    }
    (rows, pinned)
}
/// The favorites that exist and are enabled, in their order.
pub fn shown(catalog: &Catalog, favorites: &[String]) -> Vec<usize> {
    let find = |id: &String| (0..catalog.len()).find(|&index| catalog.command(index).id.eq_ignore_ascii_case(id));
    favorites.iter().filter_map(find).filter(|&index| catalog.command(index).enabled != Some(false)).collect()
}
/// The place of a command among the favorites that are shown, and their number.
pub fn place(catalog: &Catalog, favorites: &[String], command: &Command) -> Option<(usize, usize)> {
    let shown = shown(catalog, favorites);
    shown.iter().position(|&index| catalog.command(index).id == command.id).map(|at| (at, shown.len()))
}
/// The favorite one step up or down on screen.
pub fn neighbour(catalog: &Catalog, favorites: &[String], id: &str, up: bool) -> Option<String> {
    let shown = shown(catalog, favorites);
    let at = shown.iter().position(|&index| catalog.command(index).id == id)?;
    let to = if up { at.checked_sub(1)? } else { at + 1 };
    shown.get(to).map(|&index| catalog.command(index).id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    fn catalog(ids: &[&str]) -> Catalog {
        Catalog::new(ids.iter().map(|id| Command { id: (*id).into(), title: (*id).into(), kind: "url".into(), target: "https://example.test/".into(), ..Default::default() }).collect())
    }
    fn names(catalog: &Catalog, favorites: &[&str]) -> (Vec<String>, usize) {
        let favorites: Vec<String> = favorites.iter().map(|id| (*id).into()).collect();
        let (rows, pinned) = rows(catalog, &favorites);
        (rows.into_iter().map(|index| catalog.command(index).id.clone()).collect(), pinned)
    }
    #[test]
    fn favorites_keep_their_order_and_the_latest_choices_follow_once() {
        let mut catalog = catalog(&["a", "b", "c", "d", "e", "f", "g", "h", "clipboard"]);
        let recent: HashMap<_, _> = ["a", "c", "d", "e", "f", "g"].iter().enumerate().map(|(n, id)| (id.to_string(), 100. + n as f64)).collect();
        catalog.prepare_opened(&recent);
        let (rows, pinned) = names(&catalog, &["h", "gone", "c"]);
        assert_eq!((rows, pinned), (["h", "c", "g", "f", "e", "d", "a"].map(String::from).to_vec(), 2));
    }
    #[test]
    fn a_step_goes_past_the_next_favorite_that_is_shown() {
        let catalog = catalog(&["a", "b"]);
        let favorites: Vec<String> = ["a", "gone", "b"].map(String::from).to_vec();
        assert_eq!(place(&catalog, &favorites, catalog.command(1)), Some((1, 2)));
        assert_eq!(neighbour(&catalog, &favorites, "a", false).as_deref(), Some("b"));
        assert_eq!(neighbour(&catalog, &favorites, "b", true).as_deref(), Some("a"));
        assert_eq!(neighbour(&catalog, &favorites, "b", false), None);
    }
    #[test]
    fn someone_new_sees_where_to_begin() {
        let catalog = Catalog::new(builtins::ALL.iter().rev().map(|builtin| builtin.command()).collect());
        let (rows, pinned) = rows(&catalog, &[]);
        let runs: Vec<_> = rows.iter().map(|&index| builtins::of(catalog.command(index)).unwrap().run).collect();
        assert_eq!((runs.as_slice(), pinned), (&builtins::START[..], 0));
    }
}
