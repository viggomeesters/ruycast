//! The pinned commands, in the order the user gave them: `favorites` in the
//! configuration. An ID that has no command is kept and not shown.
use crate::Command;
use serde_json::Value;

/// More would be a list to search in.
pub const LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change<'a> {
    Add,
    Remove,
    /// To the other side of this one. Between them can be IDs that are not
    /// shown, so a step of one place would not always be seen.
    Past(&'a str),
    /// To this place, counted from 1.
    Place(usize),
}
/// Rows that are only there for a moment cannot be pinned.
pub fn can_pin(command: &Command) -> bool {
    !(command.id.starts_with("system.") || command.id.starts_with("utility.") || command.id.starts_with("apple-shortcut."))
}
/// Changes the list in a configuration and leaves the rest of it alone.
pub fn change(config: &mut Value, id: &str, change: Change<'_>) -> Result<(), String> {
    let mut list: Vec<String> = match &config["favorites"] {
        Value::Null => vec![],
        list => serde_json::from_value(list.clone()).map_err(|_| "favorites must be a list of command IDs.")?,
    };
    let at = list.iter().position(|known| known.eq_ignore_ascii_case(id));
    match (change, at) {
        (Change::Add, Some(_)) => {}
        (Change::Add, None) if list.len() >= LIMIT => return Err(format!("Up to {LIMIT} favorites. Remove one first.")),
        (Change::Add, None) => list.push(id.into()),
        (_, None) => return Err(format!("{id} is not a favorite.")),
        (Change::Remove, Some(at)) => drop(list.remove(at)),
        (Change::Past(other), Some(at)) => {
            let to = list.iter().position(|known| known.eq_ignore_ascii_case(other)).ok_or_else(|| format!("{other} is not a favorite."))?;
            let own = list.remove(at);
            list.insert(to, own);
        }
        (Change::Place(place), Some(at)) => {
            let own = list.remove(at);
            list.insert(place.saturating_sub(1).min(list.len()), own);
        }
    }
    config["favorites"] = list.into();
    Ok(())
}
pub fn validate(list: &[String]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    if list.len() > LIMIT || !list.iter().all(|id| !id.trim().is_empty() && id.len() <= 512 && seen.insert(id.to_lowercase())) {
        return Err(format!("favorites must be at most {LIMIT} different command IDs."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn the_order_is_the_users_and_other_settings_stay() {
        let mut config = json!({"theme":"dark"});
        for id in ["a", "b", "c", "B"] {
            change(&mut config, id, Change::Add).unwrap();
        }
        assert_eq!(config, json!({"theme":"dark","favorites":["a","b","c"]}));
        for (id, step, after) in [
            ("c", Change::Past("b"), ["a", "c", "b"]),
            ("a", Change::Past("a"), ["a", "c", "b"]),
            ("a", Change::Past("b"), ["c", "b", "a"]),
            ("a", Change::Place(1), ["a", "c", "b"]),
            ("a", Change::Place(99), ["c", "b", "a"]),
        ] {
            change(&mut config, id, step).unwrap();
            assert_eq!(config["favorites"], json!(after), "{id} {step:?}");
        }
        change(&mut config, "b", Change::Remove).unwrap();
        assert_eq!(config["favorites"], json!(["c", "a"]));
        assert!(change(&mut config, "b", Change::Past("a")).unwrap_err().contains("not a favorite"));
        assert!(change(&mut json!({"favorites":"a"}), "b", Change::Add).is_err());
        let mut full = json!({"favorites":(0..LIMIT).map(|n| n.to_string()).collect::<Vec<_>>()});
        assert!(change(&mut full, "one more", Change::Add).is_err());
        assert!(validate(&["a".into(), "A".into()]).is_err() && validate(&["".into()]).is_err() && validate(&["a".into()]).is_ok());
    }
}
