//! The last value of arguments that say `remember`, so that the launcher can
//! fill them in again. Private to this Mac; never holds a password argument.
use crate::{private_storage, ranking::read_bytes, templates::Field};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

pub const FILE: &str = "argument-values.json";
/// A longer text is not something to repeat.
const MAX_VALUE: usize = 1000;
const MAX_COMMANDS: usize = 500;

type Values = BTreeMap<String, BTreeMap<String, String>>;
#[derive(Serialize, Deserialize)]
struct Saved {
    schema: u32,
    commands: Values,
}
pub struct ArgumentValues {
    file: PathBuf,
    commands: Values,
    /// The configuration that the commands were compared with.
    checked: Option<u64>,
}
impl ArgumentValues {
    /// A damaged file only loses what can be typed again.
    pub fn open(root: &Path) -> Self {
        let file = root.join(FILE);
        let saved = read_bytes(&file).and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok());
        let commands = saved.filter(|saved| saved.schema == 1).map(|saved| saved.commands).unwrap_or_default();
        Self { file, commands, checked: None }
    }
    /// The fields with their last values filled in, as far as they still fit.
    pub fn fill(&self, id: &str, fields: &mut [Field]) {
        let Some(values) = self.commands.get(id) else { return };
        for field in fields.iter_mut().filter(|field| field.remember && !field.secret) {
            if let Some(value) = values.get(&field.id).filter(|value| field.options.is_empty() || field.options.contains(value)) {
                field.default_value.clone_from(value);
            }
        }
    }
    pub fn record(&mut self, id: &str, fields: &[Field], values: &[(String, String)]) -> Result<(), String> {
        let mut commands = self.commands.clone();
        for field in fields.iter().filter(|field| field.remember && !field.secret) {
            let Some((_, value)) = values.iter().find(|(name, _)| *name == field.id) else { continue };
            if value.trim().is_empty() || value.len() > MAX_VALUE {
                if let Some(own) = commands.get_mut(id) {
                    own.remove(&field.id);
                }
            } else if commands.contains_key(id) || commands.len() < MAX_COMMANDS {
                commands.entry(id.into()).or_default().insert(field.id.clone(), value.clone());
            }
        }
        self.publish(commands)
    }
    /// Forgets one command, or all. Returns how many commands had values.
    pub fn clear(&mut self, id: Option<&str>) -> Result<usize, String> {
        let mut commands = self.commands.clone();
        match id {
            Some(id) => drop(commands.remove(id)),
            None => commands.clear(),
        }
        let gone = self.commands.len() - commands.len();
        self.publish(commands).map(|()| gone)
    }
    /// Forgets commands that are no longer in this configuration.
    pub fn follow<'a>(&mut self, revision: u64, ids: impl Iterator<Item = &'a str>) {
        if self.commands.is_empty() || self.checked == Some(revision) {
            return;
        }
        let known: HashSet<_> = ids.collect();
        let commands = self.commands.iter().filter(|(id, _)| known.contains(id.as_str())).map(|(id, own)| (id.clone(), own.clone())).collect();
        if self.publish(commands).is_ok() {
            self.checked = Some(revision);
        }
    }
    /// Commands and the names of their remembered arguments, without values.
    pub fn names(&self) -> impl Iterator<Item = (&str, Vec<&str>)> {
        self.commands.iter().map(|(id, own)| (id.as_str(), own.keys().map(String::as_str).collect()))
    }
    fn publish(&mut self, mut commands: Values) -> Result<(), String> {
        commands.retain(|_, own| !own.is_empty());
        if commands == self.commands {
            return Ok(());
        }
        let saved = Saved { schema: 1, commands };
        let bytes = serde_json::to_vec_pretty(&saved).map_err(|error| error.to_string())?;
        private_storage::write(&self.file, &bytes, true)?;
        self.commands = saved.commands;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    struct Root(PathBuf);
    impl Root {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().canonicalize().unwrap().join(format!("ruycast-arguments-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::create_dir(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn field(id: &str, change: impl FnOnce(&mut Field)) -> Field {
        let mut field = Field { id: id.into(), label: id.into(), remember: true, ..Default::default() };
        change(&mut field);
        field
    }
    fn given(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values.iter().map(|(name, value)| ((*name).into(), (*value).into())).collect()
    }
    #[test]
    fn only_arguments_that_ask_for_it_are_remembered_and_never_a_password() {
        let root = Root::new();
        let fields = [field("Project", |_| ()), field("Text", |field| field.remember = false), field("Token", |field| field.secret = true)];
        let mut store = ArgumentValues::open(&root.0);
        store.record("own", &fields, &given(&[("Project", "Launcher"), ("Text", "private words"), ("Token", "private key")])).unwrap();
        let bytes = std::fs::read_to_string(root.0.join(FILE)).unwrap();
        assert!(bytes.contains("Launcher") && !bytes.contains("private"), "{bytes}");
        assert_eq!(std::fs::metadata(root.0.join(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        let mut next = fields.clone();
        ArgumentValues::open(&root.0).fill("own", &mut next);
        assert_eq!(next.iter().map(|field| field.default_value.as_str()).collect::<Vec<_>>(), ["Launcher", "", ""]);
    }
    #[test]
    fn a_value_goes_with_its_option_its_command_and_an_empty_answer() {
        let root = Root::new();
        let mut store = ArgumentValues::open(&root.0);
        let choice = [field("Tone", |field| field.options = vec!["warm".into(), "short".into()])];
        for id in ["one", "two"] {
            store.record(id, &choice, &given(&[("Tone", "short")])).unwrap();
        }
        let mut other = [field("Tone", |field| field.options = vec!["warm".into()])];
        store.fill("one", &mut other);
        assert_eq!(other[0].default_value, "", "an option that is gone is not chosen");
        store.follow(1, ["two"].into_iter());
        assert_eq!(store.names().collect::<Vec<_>>(), [("two", vec!["Tone"])]);
        store.record("two", &choice, &given(&[("Tone", " ")])).unwrap();
        assert_eq!(store.names().count(), 0);
        store.record("two", &choice, &given(&[("Tone", "warm")])).unwrap();
        assert_eq!(store.clear(Some("one")), Ok(0));
        assert_eq!(store.clear(None), Ok(1));
        assert_eq!(ArgumentValues::open(&root.0).names().count(), 0);
        std::fs::write(root.0.join(FILE), "damaged").unwrap();
        assert_eq!(ArgumentValues::open(&root.0).names().count(), 0);
    }
}
