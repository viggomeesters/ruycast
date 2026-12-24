//! The calculator's answer as the first launcher row. The answer is made
//! again for each query and is never logged, ranked or stored.
use rustcast_core::{calculator, Command};

/// `system.` rows have no edit, alias or hotkey actions.
pub const ID: &str = "system.calculator";

pub fn is_answer(command: &Command) -> bool {
    command.id == ID
}
/// How the query was read, shown below the answer.
pub fn detail(command: &Command) -> Option<&str> {
    is_answer(command).then(|| command.arguments.first().map(String::as_str)).flatten()
}
pub fn row(query: &str) -> Option<Command> {
    // Skip the locale lookup for text the calculator refuses anyway.
    if query.trim().len() < 3 {
        return None;
    }
    let context = calculator::Context::system(crate::activity::now() as i64, decimal_mark());
    let answer = calculator::answer(query, &context)?;
    let mut row = crate::system_search::command(ID.into(), answer.text, None);
    row.arguments = vec![answer.detail];
    Some(row)
}
fn decimal_mark() -> char {
    objc2::rc::autoreleasepool(|_| {
        let mark = objc2_foundation::NSLocale::currentLocale().decimalSeparator().to_string();
        if mark == "," { ',' } else { '.' }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_answer_is_a_copyable_row_without_edit_actions() {
        let row = row("2 + 3 * 4").unwrap();
        assert_eq!((row.title.as_str(), detail(&row)), ("14", Some("2 + 3 × 4")));
        assert_eq!(crate::presentation::action_title(&row), "Copy");
        let items = crate::action_menu::available_actions(&crate::action_menu::Context::launcher(Some(&row), false));
        assert_eq!(items.iter().map(|i| i.id).collect::<Vec<_>>(), ["open"]);
        assert!(super::row("notes").is_none());
    }
}
