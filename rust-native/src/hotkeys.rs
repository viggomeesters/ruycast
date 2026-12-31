//! Configuration-derived registration plan and transactional native ownership.
//! Only canonical bindings/action IDs cross this boundary, never command text.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub action: String,
    pub code: u32,
    pub modifiers: u32,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub carbon: BTreeMap<String, Binding>,
    pub sided: BTreeMap<String, String>,
    pub modifier_taps: BTreeMap<u32, String>,
    pub hyper: bool,
}
impl Plan {
    pub fn from_config(config: &rustcast_core::Config) -> Result<Self, String> {
        let mut desired = BTreeMap::new();
        desired.insert(
            rustcast_core::shortcut(&config.launcher_hotkey)?,
            "@launcher".into(),
        );
        desired.insert(
            rustcast_core::shortcut(&config.clipboard_hotkey)?,
            "@clipboard".into(),
        );
        for command in config.commands.iter().filter(|c| c.enabled != Some(false)) {
            if let Some(key) = &command.hotkey {
                desired.insert(rustcast_core::shortcut(key)?, command.id.clone());
            }
        }
        let mut plan = Self {
            hyper: config.hyper_key_enabled,
            ..Self::default()
        };
        for (canonical, action) in desired {
            if canonical == "fn" || canonical.starts_with("double:") {
                plan.sided.insert(canonical, action);
                continue;
            }
            let mut parts = canonical.split('+').collect::<Vec<_>>();
            let key = parts.pop().expect("validated shortcut has a key");
            if parts.iter().any(|m| ["left-cmd", "right-cmd"].contains(m)) {
                if config.separate_command_keys.unwrap_or(true) {
                    plan.sided.insert(canonical, action);
                }
                continue;
            }
            if parts.iter().any(|m| ["right-alt", "fn"].contains(m)) {
                plan.sided.insert(canonical, action);
                continue;
            }
            if ["left-control", "left-option"].contains(&key) {
                let expected = if key == "left-control" { "ctrl" } else { "alt" };
                if parts != [expected] {
                    return Err(
                        "Use Ctrl+Left-Control or Alt+Left-Option for modifier taps.".into(),
                    );
                }
                plan.modifier_taps
                    .insert(if key == "left-control" { 0xe0 } else { 0xe2 }, action);
                continue;
            }
            let code = (0..=127)
                .find(|code| {
                    crate::recorder::key_name(*code)
                        == Some(if key == "backspace" { "delete" } else { key })
                })
                .ok_or_else(|| format!("Unsupported hotkey key: {key}"))?;
            let modifiers = parts.iter().fold(0, |flags, m| {
                flags
                    | match *m {
                        "cmd" => 1 << 8,
                        "shift" => 1 << 9,
                        "alt" => 1 << 11,
                        "ctrl" => 1 << 12,
                        _ => 0,
                    }
            });
            plan.carbon.insert(
                canonical,
                Binding {
                    action,
                    code: u32::from(code),
                    modifiers,
                },
            );
        }
        Ok(plan)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub generation: u64,
    pub canonical: String,
    pub action: String,
}
/// One bounded callback message. No downstream owner/native calls occur in
/// the Carbon callback; these clocks reject queued events across recording/UI.
#[derive(Clone, Debug)]
pub struct RoutedPress {
    pub hook_epoch: Option<u64>,
    pub press: Press,
    pub received: std::time::Instant,
    pub recording_epoch: u64,
    pub ui_epoch: u64,
    pub ui_intent: u64,
    pub ui_dismissal: u64,
}
pub trait Platform {
    type Handle;
    fn register(&mut self, code: u32, modifiers: u32, id: u32) -> Result<Self::Handle, i32>;
    fn unregister(&mut self, handle: Self::Handle) -> Result<(), (Self::Handle, i32)>;
    /// Preserve ownership if the final teardown retry cannot retire a reference.
    fn quarantine(&mut self, handle: Self::Handle);
    /// Called before releasing obsolete native references. Native callbacks
    /// must snapshot these routes without borrowing the registry across SDK calls.
    fn routes(&mut self, routes: BTreeMap<u32, Press>);
    fn cleanup(&mut self) -> bool {
        true
    }
}
/// What `hotkey_conflict` reads and puts in the words of the user.
fn refusal(refused: &[(String, i32)]) -> String {
    refused.iter().map(|(key, status)| format!("Hotkey {key} is unavailable ({status}); choose another binding.")).collect::<Vec<_>>().join(" ")
}
struct Registration<H> {
    id: u32,
    handle: H,
}
struct Staged<H> {
    generation: u64,
    plan: Plan,
    added: BTreeMap<String, Registration<H>>,
    refused: Vec<(String, i32)>,
}
pub struct Registry<P: Platform> {
    platform: P,
    active: BTreeMap<String, Registration<P::Handle>>,
    pending: Option<Staged<P::Handle>>,
    retired: Vec<P::Handle>,
    next_id: u32,
    next_generation: u64,
    current: Plan,
    current_generation: u64,
    suspended: bool,
    /// The current plan is not one of the user: it replaces a configuration that
    /// could not be read. What comes after it is adopted as at the start.
    pub stand_in: bool,
    warnings: Vec<String>,
    /// The hotkeys of the current plan that macOS does not give out, and its
    /// reason. The others work.
    refused: Vec<(String, i32)>,
}
impl<P: Platform> Registry<P> {
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            active: BTreeMap::new(),
            pending: None,
            retired: vec![],
            next_id: 1,
            next_generation: 1,
            current: Plan::default(),
            current_generation: 0,
            suspended: false,
            stand_in: false,
            warnings: vec![],
            refused: vec![],
        }
    }
    pub fn generation(&self) -> u64 {
        self.current_generation
    }
    pub fn current(&self) -> &Plan {
        &self.current
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    /// The hotkeys that are off because macOS refused them.
    pub fn unavailable(&self) -> Option<String> {
        (!self.refused.is_empty()).then(|| refusal(&self.refused))
    }
    /// A plan is prepared, and its writer has not decided yet.
    pub fn is_staged(&self) -> bool {
        self.pending.is_some()
    }
    pub fn suspension_clean(&mut self) -> bool {
        self.suspended
            && self.active.is_empty()
            && self.retired.is_empty()
            && self.pending.as_ref().is_none_or(|p| p.added.is_empty())
            && self.platform.cleanup()
    }
    fn release(&mut self, handle: P::Handle) {
        if let Err((handle, status)) = self.platform.unregister(handle) {
            self.retired.push(handle);
            self.warnings.push(format!(
                "Could not release a hotkey ({status}). Reload configuration to retry."
            ));
        }
    }
    fn retry_retired(&mut self) {
        let handles = std::mem::take(&mut self.retired);
        for handle in handles {
            self.release(handle);
        }
    }
    pub fn stage(&mut self, plan: Plan) -> Result<u64, String> {
        self.stage_if(plan, || true)
    }
    /// A hotkey that macOS refuses is no reason to refuse the plan when it does
    /// what it did, or at the start: it is off until macOS gives in. Given to
    /// a command that did not have it, it would be saved and not work.
    pub fn stage_if(&mut self, plan: Plan, live: impl Fn() -> bool) -> Result<u64, String> {
        if self.pending.is_some() {
            return Err("A keyboard configuration is already pending.".into());
        }
        let generation = self.next_generation;
        self.next_generation = generation
            .checked_add(1)
            .ok_or("Keyboard generation exhausted.")?;
        self.warnings.clear();
        let mut refused = vec![];
        self.retry_retired();
        if !self.warnings.is_empty() {
            return Err(self.warnings.join(" "));
        }
        let mut added: BTreeMap<String, Registration<P::Handle>> = BTreeMap::new();
        if !self.suspended {
            for (key, binding) in &plan.carbon {
                if !live() {
                    for reg in added.into_values() {
                        self.release(reg.handle);
                    }
                    return Err("Keyboard configuration was cancelled.".into());
                }
                if self.active.contains_key(key) {
                    continue;
                }
                let Some(next) = self.next_id.checked_add(1) else {
                    for reg in added.into_values() {
                        let Registration { handle, .. } = reg;
                        self.release(handle);
                    }
                    return Err("Hotkey registration sequence exhausted.".into());
                };
                let id = self.next_id;
                self.next_id = next;
                match self.platform.register(binding.code, binding.modifiers, id) {
                    Ok(handle) => {
                        added.insert(key.clone(), Registration { id, handle });
                    }
                    Err(status) => refused.push((key.clone(), status)),
                }
            }
        }
        if !live() {
            for reg in added.into_values() {
                self.release(reg.handle);
            }
            return Err("Keyboard configuration was cancelled.".into());
        }
        let action = |plan: &Plan, key: &str| plan.carbon.get(key).map(|binding| binding.action.clone());
        let new: Vec<_> = refused
            .iter()
            .filter(|(key, _)| self.current_generation != 0 && !self.stand_in && action(&plan, key) != action(&self.current, key))
            .cloned()
            .collect();
        if !new.is_empty() {
            for reg in added.into_values() {
                self.release(reg.handle);
            }
            return Err(refusal(&new));
        }
        self.pending = Some(Staged {
            generation,
            plan,
            added,
            refused,
        });
        Ok(generation)
    }
    pub fn rollback(&mut self) {
        if let Some(staged) = self.pending.take() {
            for reg in staged.added.into_values() {
                self.release(reg.handle);
            }
        }
    }
    pub fn commit(&mut self) {
        let Some(staged) = self.pending.take() else {
            return;
        };
        self.active.extend(staged.added);
        self.route(&staged.plan, staged.generation);
        let old = std::mem::take(&mut self.active);
        for (key, reg) in old {
            if !self.suspended && staged.plan.carbon.contains_key(&key) {
                self.active.insert(key, reg);
            } else {
                self.release(reg.handle);
            }
        }
        self.current_generation = staged.generation;
        self.current = staged.plan;
        self.refused = if self.suspended { vec![] } else { staged.refused };
    }
    fn route(&mut self, plan: &Plan, generation: u64) {
        let routes = if self.suspended {
            BTreeMap::new()
        } else {
            plan.carbon
                .iter()
                .filter_map(|(key, b)| {
                    self.active.get(key).map(|reg| {
                        (
                            reg.id,
                            Press {
                                generation,
                                canonical: key.clone(),
                                action: b.action.clone(),
                            },
                        )
                    })
                })
                .collect()
        };
        self.platform.routes(routes);
    }
    /// Asks again for the hotkeys that macOS refused. The others stay as they are.
    pub fn retry_refused(&mut self, live: impl Fn() -> bool) {
        if self.suspended || self.pending.is_some() {
            return;
        }
        let mut back = false;
        for (key, status) in std::mem::take(&mut self.refused) {
            let (Some(binding), Some(next)) = (self.current.carbon.get(&key), self.next_id.checked_add(1)) else {
                continue;
            };
            if !live() {
                self.refused.push((key, status));
                continue;
            }
            let id = std::mem::replace(&mut self.next_id, next);
            match self.platform.register(binding.code, binding.modifiers, id) {
                Ok(handle) => {
                    self.active.insert(key, Registration { id, handle });
                    back = true;
                }
                Err(status) => self.refused.push((key, status)),
            }
        }
        if back {
            let plan = std::mem::take(&mut self.current);
            self.route(&plan, self.current_generation);
            self.current = plan;
        }
    }
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.refused.clear();
        self.platform.routes(BTreeMap::new());
        self.retry_retired();
        for reg in std::mem::take(&mut self.active).into_values() {
            self.release(reg.handle);
        }
        if let Some(pending) = &mut self.pending {
            let added = std::mem::take(&mut pending.added);
            for reg in added.into_values() {
                self.release(reg.handle);
            }
        }
    }
    pub fn resume(&mut self) -> Result<(), String> {
        self.resume_if(|| true)
    }
    pub fn resume_if(&mut self, live: impl Fn() -> bool) -> Result<(), String> {
        if !self.suspended {
            return Ok(());
        }
        if self.pending.is_some() {
            return Err("Keyboard configuration is pending.".into());
        }
        self.suspended = false;
        match self.stage_if(self.current.clone(), live) {
            Ok(_) => {
                if let Some(stage) = self.pending.as_mut() {
                    stage.generation = self.current_generation;
                }
                self.commit();
                Ok(())
            }
            Err(error) => {
                self.suspended = true;
                Err(error)
            }
        }
    }
}
impl<P: Platform> Drop for Registry<P> {
    fn drop(&mut self) {
        self.suspend();
        self.rollback();
        self.retry_retired();
        for handle in std::mem::take(&mut self.retired) {
            self.platform.quarantine(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Default)]
    struct State {
        trace: Vec<String>,
        live: BTreeMap<usize, (u32, u32, u32)>,
        routes: BTreeMap<u32, Press>,
        fail_code: Vec<u32>,
        fail_release: bool,
    }
    struct Fake(Rc<RefCell<State>>);
    impl Platform for Fake {
        type Handle = usize;
        fn register(&mut self, code: u32, mods: u32, id: u32) -> Result<usize, i32> {
            let mut s = self.0.borrow_mut();
            s.trace.push(format!("register:{id}"));
            assert!(!s.routes.contains_key(&id), "staged IDs cannot dispatch");
            if s.fail_code.contains(&code) || s.live.values().any(|&(c, m, _)| c == code && m == mods)
            {
                return Err(-9878);
            }
            s.live.insert(id as usize, (code, mods, id));
            Ok(id as usize)
        }
        fn unregister(&mut self, handle: usize) -> Result<(), (usize, i32)> {
            let mut s = self.0.borrow_mut();
            s.trace.push(format!("unregister:{handle}"));
            if s.fail_release {
                return Err((handle, -50));
            }
            assert!(s.live.remove(&handle).is_some());
            Ok(())
        }
        fn routes(&mut self, routes: BTreeMap<u32, Press>) {
            let mut s = self.0.borrow_mut();
            s.trace.push("routes".into());
            s.routes = routes;
        }
        fn quarantine(&mut self, handle: usize) {
            self.0
                .borrow_mut()
                .trace
                .push(format!("quarantine:{handle}"));
        }
    }
    fn plan(keys: &[(&str, u32, &str)]) -> Plan {
        Plan {
            carbon: keys
                .iter()
                .map(|(k, c, a)| {
                    (
                        k.to_string(),
                        Binding {
                            action: a.to_string(),
                            code: *c,
                            modifiers: 256,
                        },
                    )
                })
                .collect(),
            ..Plan::default()
        }
    }
    fn actions(state: &Rc<RefCell<State>>) -> Vec<String> {
        state.borrow().routes.values().map(|press| press.action.clone()).collect()
    }
    #[test]
    fn a_start_with_a_refused_hotkey_keeps_the_others_and_later_saves() {
        let state = Rc::new(RefCell::new(State { fail_code: vec![38], ..State::default() }));
        let mut registry = Registry::new(Fake(state.clone()));
        let first = registry.stage(plan(&[("j", 38, "sketch"), ("k", 40, "notes")])).unwrap();
        assert!(registry.unavailable().is_none(), "nothing is decided yet");
        registry.commit();
        assert_eq!((registry.generation(), actions(&state)), (first, vec!["notes".to_owned()]));
        assert!(registry.unavailable().unwrap().contains("Hotkey j is unavailable (-9878)"));
        let saved = registry.stage(plan(&[("j", 38, "sketch"), ("k", 40, "notes"), ("m", 46, "canvas")])).unwrap();
        registry.commit();
        assert_eq!(actions(&state), ["notes", "canvas"]);
        // It comes back by itself, in the generation that was saved.
        registry.retry_refused(|| true);
        assert_eq!(actions(&state).len(), 2);
        state.borrow_mut().fail_code.clear();
        registry.retry_refused(|| false);
        assert_eq!(actions(&state).len(), 2, "not when it is cancelled");
        registry.retry_refused(|| true);
        assert_eq!(actions(&state), ["notes", "canvas", "sketch"]);
        assert!(registry.unavailable().is_none());
        assert!(state.borrow().routes.values().all(|press| press.generation == saved));
    }
    #[test]
    fn only_a_command_that_did_not_have_the_refused_hotkey_is_refused() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut registry = Registry::new(Fake(state.clone()));
        registry.stage(plan(&[("j", 38, "sketch"), ("k", 40, "notes"), ("l", 37, "canvas")])).unwrap();
        registry.commit();
        registry.suspend();
        state.borrow_mut().fail_code = vec![38, 40];
        registry.resume().unwrap();
        assert_eq!(actions(&state), ["canvas"]);
        // One of the two goes, and the other one is still told.
        registry.stage(plan(&[("j", 38, "sketch")])).unwrap();
        registry.commit();
        let told = registry.unavailable().unwrap();
        assert!(told.contains("Hotkey j ") && !told.contains("Hotkey k "), "{told}");
        // For another command it is a new hotkey, and only that one is told.
        let error = registry.stage(plan(&[("j", 38, "sketch"), ("k", 40, "canvas")])).unwrap_err();
        assert!(error.contains("Hotkey k ") && !error.contains("Hotkey j "), "{error}");
        registry.stage(plan(&[("j", 38, "canvas")])).unwrap_err();
        assert_eq!(registry.current().carbon["j"].action, "sketch");
        assert_eq!(registry.unavailable().unwrap(), told, "a refused save changes nothing");
        registry.stand_in = true;
        registry.stage(plan(&[("j", 38, "sketch"), ("k", 40, "canvas")])).unwrap();
        registry.rollback();
        registry.stand_in = false;
        // Not while a save is being prepared, or while somebody records.
        registry.stage(plan(&[])).unwrap();
        state.borrow_mut().fail_code.clear();
        registry.retry_refused(|| true);
        assert!(actions(&state).is_empty());
        registry.rollback();
        registry.suspend();
        registry.retry_refused(|| true);
        assert!(state.borrow().live.is_empty() && registry.unavailable().is_none());
        registry.resume().unwrap();
        assert_eq!(actions(&state), ["sketch"]);
    }
    #[test]
    fn staged_additions_preserve_old_routes_until_commit_and_failures_rollback() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut r = Registry::new(Fake(state.clone()));
        let a = plan(&[("cmd+a", 0, "old")]);
        r.stage(a.clone()).unwrap();
        r.commit();
        let old = state.borrow().routes.clone();
        let b = plan(&[("cmd+a", 0, "new"), ("cmd+s", 1, "other")]);
        r.stage(b.clone()).unwrap();
        assert_eq!(state.borrow().routes, old);
        r.rollback();
        assert_eq!(state.borrow().routes, old);
        assert_eq!(state.borrow().live.len(), 1);
        state.borrow_mut().fail_code = vec![2];
        let c = plan(&[("cmd+s", 1, "stage"), ("cmd+d", 2, "conflict")]);
        assert!(r.stage(c).is_err());
        assert_eq!(r.current(), &a);
        assert_eq!(state.borrow().live.len(), 1);
        assert_eq!(state.borrow().routes, old);
        state.borrow_mut().fail_code.clear();
        r.stage(b).unwrap();
        r.commit();
        let snapshot = state.borrow();
        assert_eq!(
            snapshot
                .routes
                .values()
                .find(|p| p.canonical == "cmd+a")
                .unwrap()
                .action,
            "new"
        );
        assert_eq!(snapshot.live.len(), 2);
        drop(snapshot);
        r.stage(plan(&[("cmd+s", 1, "remaining")])).unwrap();
        state.borrow_mut().trace.clear();
        r.commit();
        assert_eq!(state.borrow().trace[0], "routes");
        assert!(state.borrow().trace[1].starts_with("unregister:"));
        drop(r);
        assert!(state.borrow().live.is_empty());
        assert!(state.borrow().routes.is_empty());
    }
    #[test]
    fn suspend_cancels_physical_keys_and_resume_uses_latest_plan_without_new_config_generation() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut r = Registry::new(Fake(state.clone()));
        let gen = r.stage(plan(&[("cmd+a", 0, "first")])).unwrap();
        r.commit();
        r.suspend();
        assert!(state.borrow().live.is_empty());
        assert!(state.borrow().routes.is_empty());
        let next = plan(&[("cmd+s", 1, "latest")]);
        let gen2 = r.stage(next).unwrap();
        r.commit();
        assert!(gen2 > gen);
        assert!(state.borrow().live.is_empty());
        r.resume().unwrap();
        assert_eq!(state.borrow().live.len(), 1);
        let press = state.borrow().routes.values().next().unwrap().clone();
        assert_eq!(press.generation, gen2);
        assert_eq!(press.action, "latest");
        r.suspend();
        state.borrow_mut().fail_code = vec![1];
        r.resume().unwrap();
        assert!(state.borrow().routes.is_empty() && r.unavailable().is_some());
        state.borrow_mut().fail_code.clear();
        r.retry_refused(|| true);
        assert_eq!(
            state.borrow().routes.values().next().unwrap().generation,
            gen2
        );
    }
    #[test]
    fn suspension_between_stage_and_commit_releases_every_reference() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut r = Registry::new(Fake(state.clone()));
        r.stage(plan(&[("cmd+a", 0, "old")])).unwrap();
        r.commit();
        r.stage(plan(&[("cmd+s", 1, "new")])).unwrap();
        r.suspend();
        r.commit();
        assert!(state.borrow().live.is_empty());
        r.resume().unwrap();
        assert_eq!(state.borrow().live.len(), 1);
        assert_eq!(state.borrow().routes.values().next().unwrap().action, "new");
    }
    #[test]
    fn ids_never_wrap_and_failed_unregister_stays_owned_until_retry() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut r = Registry::new(Fake(state.clone()));
        r.stage(plan(&[("cmd+a", 0, "old")])).unwrap();
        r.commit();
        r.next_id = u32::MAX;
        assert!(r.stage(plan(&[("cmd+s", 1, "new")])).is_err());
        assert_eq!(state.borrow().live.len(), 1);
        r.next_id = 20;
        state.borrow_mut().fail_release = true;
        r.suspend();
        assert_eq!(r.retired.len(), 1);
        assert_eq!(state.borrow().live.len(), 1);
        state.borrow_mut().fail_release = false;
        r.resume().unwrap();
        assert!(r.retired.is_empty());
        assert_eq!(state.borrow().live.len(), 1);
    }
    #[test]
    fn unresolved_retired_references_block_new_additions_without_growing_ownership() {
        let state = Rc::new(RefCell::new(State::default()));
        let mut r = Registry::new(Fake(state.clone()));
        r.stage(plan(&[("cmd+a", 0, "old")])).unwrap();
        r.commit();
        state.borrow_mut().fail_release = true;
        r.suspend();
        assert_eq!(r.retired.len(), 1);
        state.borrow_mut().trace.clear();
        for (key, code) in [("cmd+s", 1), ("cmd+d", 2), ("cmd+f", 3)] {
            assert!(r.stage(plan(&[(key, code, "new")])).is_err());
            assert_eq!(r.retired.len(), 1);
        }
        assert!(!state
            .borrow()
            .trace
            .iter()
            .any(|s| s.starts_with("register:")));
        assert_eq!(state.borrow().live.len(), 1);
        state.borrow_mut().fail_release = false;
        r.resume().unwrap();
        assert!(r.retired.is_empty());
        assert_eq!(state.borrow().live.len(), 1);
    }
    #[test]
    fn plan_preserves_carbon_flags_sided_policy_modifier_taps_and_disabled_items() {
        let mut value = rustcast_core::default_config();
        value["separateCommandKeys"] = serde_json::json!(true);
        value["commands"] = serde_json::json!([
            {"id":"a","title":"A","kind":"snippet","target":"not put in plan","hotkey":"RIGHT-CMD+a"},
            {"id":"b","title":"B","kind":"snippet","target":"private","hotkey":"ctrl+left-control"},
            {"id":"c","title":"C","kind":"snippet","target":"private","hotkey":"cmd+backspace"},
            {"id":"d","title":"D","kind":"snippet","target":"private","hotkey":"ctrl+alt+shift+cmd+f12","enabled":false}
        ]);
        let c = rustcast_core::validate(&value).unwrap();
        let p = Plan::from_config(&c).unwrap();
        assert_eq!(p.sided["right-cmd+a"], "a");
        assert_eq!(p.modifier_taps[&0xe0], "b");
        assert_eq!(p.carbon["cmd+backspace"].code, 51);
        assert_eq!(p.carbon["cmd+backspace"].modifiers, 256);
        assert!(!format!("{p:?}").contains("private"));
        assert!(!p.carbon.contains_key("alt+cmd+ctrl+shift+f12"));
        let mut c = c;
        c.separate_command_keys = None;
        assert_eq!(
            Plan::from_config(&c).unwrap().sided["right-cmd+a"],
            "a"
        );
        c.separate_command_keys = Some(false);
        assert!(Plan::from_config(&c).unwrap().sided.is_empty());
        c.commands[1].hotkey = Some("cmd+left-control".into());
        assert!(Plan::from_config(&c).is_err());
    }
}
