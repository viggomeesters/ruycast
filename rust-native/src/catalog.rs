//! Immutable enabled catalog and prepared ranking; no filesystem/UI access.
use rustcast_core::{Command, SearchIndex};
use std::collections::HashMap;

#[cfg(test)]
std::thread_local! {
    static WORK: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
}
#[cfg(test)]
pub(crate) fn preparation_work() -> (usize, usize, usize) {
    WORK.with(std::cell::Cell::get)
}

fn same_command(a: &Command, b: &Command) -> bool {
    // Exhaustive typed projection: metadata used by execution is part of the
    // snapshot too. Adding a Command field must update this comparison.
    let Command { id, title, kind, target, aliases, arguments, hotkey, timeout,
        input_prompt, keyword, application_id, enabled, snippet_output, imported_hotkey, windows, confirm, bound_files, folder_script, secrets } = a;
    let Command { id: bid, title: btitle, kind: bkind, target: btarget,
        aliases: baliases, arguments: barguments, hotkey: bhotkey, timeout: btimeout,
        input_prompt: binput_prompt, keyword: bkeyword, application_id: bapplication_id,
        enabled: benabled, snippet_output: bsnippet_output, imported_hotkey: bimported_hotkey, windows: bwindows,
        confirm: bconfirm, bound_files: bbound_files, folder_script: bfolder_script, secrets: bsecrets } = b;
    id == bid && title == btitle && kind == bkind && target == btarget
        && aliases == baliases && arguments == barguments && hotkey == bhotkey
        && timeout == btimeout && input_prompt == binput_prompt && keyword == bkeyword
        && application_id == bapplication_id && enabled == benabled
        && snippet_output == bsnippet_output && imported_hotkey == bimported_hotkey && windows == bwindows
        && confirm == bconfirm && bound_files == bbound_files && folder_script == bfolder_script && secrets == bsecrets
}

pub struct Catalog {
    commands: Vec<Command>,
    include_disabled: bool,
    index: SearchIndex,
    weights: Vec<f64>,
    recency: HashMap<String, f64>,
    /// When a command was last used, without edits of its text.
    opened: HashMap<String, f64>,
    learned: Option<crate::query_ranking::Reader>,
    positions: std::sync::OnceLock<HashMap<String, usize>>,
    usage: HashMap<String, i64>,
    empty_order: std::sync::OnceLock<Vec<usize>>,
}

impl Catalog {
    pub fn new(commands: Vec<Command>) -> Self {
        Self::with_disabled(commands, false)
    }
    pub fn with_disabled(mut commands: Vec<Command>, include_disabled: bool) -> Self {
        if !include_disabled {
            commands.retain(|command| command.enabled != Some(false));
        }
        let index = SearchIndex::new(&commands);
        #[cfg(test)]
        WORK.with(|work| { let (index, recency, search) = work.get(); work.set((index + 1, recency, search)); });
        Self {
            commands,
            include_disabled,
            index,
            weights: vec![],
            recency: HashMap::new(),
            opened: HashMap::new(),
            learned: None,
            positions: Default::default(),
            usage: HashMap::new(),
            empty_order: Default::default(),
        }
    }
    /// Lets choices made for a typed query rise in this catalog's results.
    pub fn learn_from(&mut self, choices: crate::query_ranking::Reader) {
        self.learned = Some(choices);
    }
    pub fn position(&self, id: &str) -> Option<usize> {
        self.positions
            .get_or_init(|| self.commands.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect())
            .get(id)
            .copied()
    }
    /// Items that stay above results of other sources, such as Safari tabs:
    /// an exact alias, and what was chosen before for exactly this query.
    pub fn leading(&self, query: &str) -> impl Fn(usize) -> bool + '_ {
        let query = query.trim().to_lowercase();
        let chosen: Vec<usize> = self.learned(&query).into_iter().filter(|l| l.exact).map(|l| l.index).collect();
        move |index| {
            chosen.contains(&index)
                || (!query.is_empty() && self.commands[index].aliases.iter().any(|alias| alias.to_lowercase() == query))
        }
    }
    fn learned(&self, query: &str) -> Vec<rustcast_core::Learned> {
        self.learned.as_ref().map_or(vec![], |choices| {
            choices.learned(query, crate::activity::now(), |id| self.position(id))
        })
    }
    /// Whether the query is this item's exact ID, alias or title.
    pub fn is_exact(&self, query: &str, index: usize) -> bool {
        self.index.is_exact(query, index)
    }
    /// Whether the best result only matches loosely, or there is none.
    pub fn matches_poorly(&self, query: &str, results: &[usize]) -> bool {
        !results.iter().any(|&index| self.index.matches_well(query, index))
    }
    pub fn command(&self, index: usize) -> &Command {
        &self.commands[index]
    }
    pub fn len(&self) -> usize {
        self.commands.len()
    }
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
    pub fn set_usage(&mut self, usage: HashMap<String, i64>) {
        if self.usage != usage {
            self.usage = usage;
            self.empty_order.take();
        }
    }
    pub fn prepare_recency(&mut self, entries: &HashMap<String, f64>) {
        #[cfg(test)]
        WORK.with(|work| { let (index, recency, search) = work.get(); work.set((index, recency + 1, search)); });
        self.recency = entries.clone();
        self.weights = if entries.is_empty() {
            vec![]
        } else {
            self.commands
                .iter()
                .map(|command| {
                    entries
                        .get(&command.id)
                        .copied()
                        .filter(|weight| weight.is_finite() && *weight >= 0.)
                        .unwrap_or(0.)
                })
                .collect()
        };
    }
    pub fn replace(&mut self, mut commands: Vec<Command>) -> bool {
        if !self.include_disabled {
            commands.retain(|command| command.enabled != Some(false));
        }
        if self.commands.len() == commands.len()
            && self.commands.iter().zip(&commands).all(|(a, b)| same_command(a, b))
        {
            return false;
        }
        let usage = std::mem::take(&mut self.usage);
        let recency = std::mem::take(&mut self.recency);
        let opened = std::mem::take(&mut self.opened);
        let learned = self.learned.take();
        *self = Self::with_disabled(commands, self.include_disabled);
        self.usage = usage;
        self.learned = learned;
        self.prepare_recency(&recency);
        self.opened = opened;
        true
    }
    pub fn prepare_opened(&mut self, opened: &HashMap<String, f64>) {
        self.opened.clone_from(opened);
    }
    pub fn opened_at(&self, id: &str) -> Option<f64> {
        self.opened.get(id).copied().filter(|time| time.is_finite() && *time > 0.)
    }
    /// Last successful use or change (Unix seconds), when one is recorded.
    pub fn recent_at(&self, id: &str) -> Option<f64> {
        self.recency.get(id).copied().filter(|time| time.is_finite() && *time > 0.)
    }
    /// Snippets scope order: most recent use or change first, then usage
    /// count, then title. Rows without either signal stay alphabetical.
    pub fn sort_recent_first(&self, rows: &mut [usize]) {
        rows.sort_by_cached_key(|&index| {
            let command = &self.commands[index];
            let recent = self.recent_at(&command.id).unwrap_or(0.);
            (
                // Non-negative finite floats order like their bit patterns.
                std::cmp::Reverse(recent.to_bits()),
                std::cmp::Reverse(*self.usage.get(&command.id).unwrap_or(&0)),
                command.title.to_lowercase(),
                index,
            )
        });
    }
    pub fn search(&self, query: &str, limit: usize) -> Vec<usize> {
        #[cfg(test)]
        WORK.with(|work| { let (index, recency, search) = work.get(); work.set((index, recency, search + 1)); });
        let _timing = crate::performance_trace::shared().scope(crate::performance_trace::Stage::SearchModel);
        if query.is_empty() {
            let count = if limit == 0 { self.commands.len() } else { limit.min(self.commands.len()) };
            if self.usage.is_empty() {
                return (0..count).collect();
            }
            let order = self.empty_order.get_or_init(|| {
                let mut rows: Vec<_> = (0..self.commands.len()).collect();
                // Stable sorting retains catalog order within equal usage counts.
                rows.sort_by_cached_key(|&index| {
                    std::cmp::Reverse(*self.usage.get(&self.commands[index].id).unwrap_or(&0))
                });
                rows
            });
            return order[..count].to_vec();
        }
        let learned = self.learned(query);
        if !learned.is_empty() {
            return self.index.search_learned(query, &self.weights, &learned, limit);
        }
        self.index.search_with_recency_limit(query, &self.weights, limit)
            .expect("weights are prepared for this immutable catalog")
    }
}

/// Existing successful-choice policy: 512 entries, 90 days, no query text.
pub fn bounded_recency(entries: HashMap<String, f64>, now: f64) -> HashMap<String, f64> {
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter(|(id, time)| {
            !id.is_empty()
                && id.len() <= 512
                && time.is_finite()
                && *time >= 0.
                && *time > now - 90. * 86400.
                && *time <= now + 60.
        })
        .collect();
    entries.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries.truncate(512);
    entries.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fixture;
    #[test]
    fn a_choice_for_a_query_rises_and_survives_a_replaced_catalog() {
        let root = std::env::temp_dir().join(format!("ruycast-learned-catalog-{}", std::process::id()));
        crate::private_storage::secure_directory(&root).unwrap();
        let mut choices = crate::query_ranking::QueryRanking::open(&root, crate::activity::now());
        let mut catalog = Catalog::new(fixture(12));
        catalog.learn_from(choices.reader());
        let first = |catalog: &Catalog, query: &str| catalog.command(catalog.search(query, 5)[0]).id.clone();
        assert_eq!(first(&catalog, "microsoft"), "fixture.0");
        choices.record("mic", "fixture.8", crate::activity::now());
        assert_eq!(first(&catalog, "mic"), "fixture.8");
        assert_eq!((0..12).filter(|&index| catalog.leading("mic")(index)).collect::<Vec<_>>(), [8]);
        assert!(!catalog.leading("microsoft")(8) && catalog.leading("ALIAS4 ")(4));
        assert_eq!(first(&catalog, "microsoft"), "fixture.8");
        // Other queries and an exact alias keep their order.
        assert_eq!(first(&catalog, "m"), "fixture.0");
        assert_eq!(first(&catalog, "alias4"), "fixture.4");
        assert!(catalog.replace(fixture(11)));
        assert_eq!(first(&catalog, "micro"), "fixture.8");
        choices.reset().unwrap();
        assert_eq!(first(&catalog, "micro"), "fixture.0");
        drop(choices);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn prepared_ids_stay_aligned_after_filtering_and_reordering() {
        let mut commands = fixture(12);
        commands[0].enabled = Some(false);
        commands.reverse();
        let mut catalog = Catalog::new(commands);
        catalog.prepare_recency(&HashMap::from([("fixture.8".into(), 100.)]));
        let matches = catalog.search("microsoft", 0);
        assert_eq!(catalog.command(matches[0]).id, "fixture.8");
        assert!(!matches
            .iter()
            .any(|&i| catalog.command(i).id == "fixture.0"));
        catalog.prepare_recency(&HashMap::from([("fixture.4".into(), 200.)]));
        assert_eq!(
            catalog.command(catalog.search("microsoft", 0)[0]).id,
            "fixture.4"
        );
        assert_eq!(
            catalog.command(catalog.search("alias8", 0)[0]).id,
            "fixture.8"
        );
    }
    #[test]
    fn usage_only_reorders_empty_query_with_stable_ties() {
        let mut catalog = Catalog::new(fixture(12));
        let before = catalog.search("microsoft", 0);
        catalog.set_usage(HashMap::from([
            ("fixture.8".into(), 5),
            ("fixture.4".into(), 5),
        ]));
        let empty = catalog.search("", 2);
        assert_eq!(empty, vec![4, 8]);
        assert_eq!(catalog.search("microsoft", 0), before);
        assert_eq!(catalog.search(" ", 0), (0..12).collect::<Vec<_>>());

        let mut projection = Catalog::new(fixture(4));
        projection.set_usage(HashMap::from([
            ("fixture.1".into(), 4),
            ("fixture.2".into(), 4),
            ("unknown".into(), 100),
        ]));
        assert_eq!(projection.search("", 0), vec![1, 2, 0, 3]);
        assert_eq!(projection.search("", 2), vec![1, 2]);
        projection.set_usage(HashMap::new());
        assert_eq!(projection.search("", 100), (0..4).collect::<Vec<_>>());
        assert_eq!(projection.search("", 0), (0..4).collect::<Vec<_>>());
        assert_eq!(projection.search("", usize::MAX), (0..4).collect::<Vec<_>>());
        let mut empty = Catalog::new(vec![]);
        empty.set_usage(HashMap::from([("unknown".into(), 100)]));
        assert!(empty.search("", 100).is_empty());
    }
    #[test]
    fn empty_order_is_lazy_and_invalidates_when_catalog_or_usage_changes() {
        let mut catalog = Catalog::new(fixture(4));
        catalog.set_usage(HashMap::from([("fixture.1".into(), 2)]));
        assert!(catalog.empty_order.get().is_none());
        assert_eq!(catalog.search("", 1), vec![1]);
        assert!(catalog.empty_order.get().is_some());
        assert!(catalog.replace(fixture(6)));
        assert!(catalog.empty_order.get().is_none());
        assert_eq!(catalog.search("", 1), vec![1]);
        catalog.set_usage(HashMap::from([("fixture.5".into(), 2)]));
        assert!(catalog.empty_order.get().is_none());
        assert_eq!(catalog.search("", 2), vec![5, 0]);
    }

    #[test]
    fn recency_bounds_and_ties_match_previous_policy() {
        let mut entries: HashMap<_, _> = (0..600).map(|n| (format!("{n:04}"), 1000.)).collect();
        for (id, time) in [
            ("future", 2000.),
            ("old", 0.),
            ("nan", f64::NAN),
            ("", 1000.),
        ] {
            entries.insert(id.into(), time);
        }
        let bounded = bounded_recency(entries, 1000. + 90. * 86400. - 1.);
        assert_eq!(bounded.len(), 512);
        assert!(!bounded.contains_key("old"));
        assert!(!bounded.contains_key("nan"));
        assert!(bounded.contains_key("0000"));
        assert!(!bounded.contains_key("0599"));
    }
    #[test]
    fn typed_ranked_entry_matches_existing_abi_and_rejects_bad_snapshots() {
        let commands = fixture(30);
        let index = SearchIndex::new(&commands);
        let weights: Vec<_> = (0..30).map(|n| if n == 12 { 100. } else { 0. }).collect();
        for query in ["", "m", "alias4", "missing Ω", "a\0b", "pro das"] {
            let mut output = vec![0usize; commands.len()];
            // SAFETY: all pointers borrow live separate buffers for this call.
            let count = unsafe {
                rustcast_core::rustcast_index_search_ranked_into(
                    &index,
                    query.as_ptr(),
                    query.len(),
                    weights.as_ptr(),
                    weights.len(),
                    output.as_mut_ptr(),
                    output.len(),
                )
            };
            assert!(count >= 0);
            output.truncate(count as usize);
            assert_eq!(index.search_with_recency(query, &weights).unwrap(), output);
        }
        assert!(index.search_with_recency("m", &[1.]).is_err());
        assert!(index.search_with_recency("m", &vec![f64::NAN; 30]).is_err());
        assert!(index.search_with_recency("m", &vec![-1.; 30]).is_err());
    }
}
