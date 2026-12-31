//! What may be started from outside Ruycast, and the question on screen.
//! Policy only: `runtime_outside` applies it. See docs/OUTSIDE.md.
use crate::templates::{Context, Limits, Plan};
pub use rustcast_core::trust::{refused, Caller};
use rustcast_core::{
    script_folder::{self, visible, Input},
    Command,
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// A question longer than this cannot be read, so it is not asked.
const READABLE: usize = 2000;

/// The arguments of any command that can start from outside. `command` has its
/// nested snippets in place.
pub fn inputs(command: &Command) -> Result<Vec<Input>, String> {
    if let Some(script) = &command.folder_script {
        return Ok(script.inputs.clone());
    }
    if let Some(fields) = crate::script_arguments::fields(command)? {
        return Ok(from_fields(&fields));
    }
    let template = matches!(command.kind.as_str(), "url" | "snippet");
    if command.input_prompt.is_some() && !template {
        // `input` is the name these commands know their text by.
        return Ok(vec![Input { name: "input".into(), ..Default::default() }]);
    }
    if !template {
        return Ok(vec![]);
    }
    Ok(from_fields(Plan::parse(command, Limits::application())?.fields()))
}
pub fn from_fields(fields: &[crate::templates::Field]) -> Vec<Input> {
    fields
        .iter()
        .map(|field| Input {
            name: field.id.clone(),
            options: field.options.iter().filter(|option| !option.is_empty()).cloned().collect(),
            optional: field.optional,
            secret: field.secret,
            remember: field.remember,
            default: Some(field.default_value.clone()).filter(|text| !text.is_empty()),
            ..Default::default()
        })
        .collect()
}
/// A password for which something was given.
pub fn given_secret<'a>(inputs: &'a [Input], given: &Value) -> Option<&'a str> {
    let single = inputs.len() == 1;
    let has = |name: &str| given.get(name).is_some_and(|value| value.as_str().is_none_or(|text| !crate::templates::blank(text)));
    inputs.iter().find(|input| input.secret && (has(&input.name) || single && has("input"))).map(|input| input.name.as_str())
}
/// Every argument with its value, defaults included. Text for a script must
/// not turn into an option of it.
pub fn values(command: &Command, inputs: &[Input], given: &Value) -> Result<Value, String> {
    if let Some(name) = given_secret(inputs, given) {
        return Err(format!("{name} is a password. You type it in Ruycast."));
    }
    let filled = script_folder::fill(inputs, given)?;
    if command.kind == "script" {
        if let Some((input, _)) = inputs.iter().zip(&filled).find(|(input, value)| value.starts_with('-') && !input.dash && input.options.is_empty() && input.default.as_ref() != Some(*value)) {
            return Err(format!("{} may not start with a dash when it comes from outside.", input.name));
        }
    }
    let values = Value::Object(inputs.iter().map(|input| input.name.clone()).zip(filled.into_iter().map(Value::from)).collect());
    if let Some(name) = crate::script_arguments::dashed(command, inputs, &values) {
        return Err(format!("{name} may not start with a dash when it comes from outside."));
    }
    Ok(values)
}
/// The text of a snippet for a caller that asked for it, without pasting.
pub fn snippet_text(command: &Command, values: &Value) -> Result<String, String> {
    let values: Vec<_> = values.as_object().into_iter().flatten().map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned())).collect();
    Ok(Plan::parse(command, Limits::application())?.render(&values, &Context::current(None))?.0)
}
/// Whether nobody but the user can give all that the command needs.
pub fn needs_password(inputs: &[Input]) -> bool {
    inputs.iter().any(|input| input.secret && input.required())
}
/// One allowed command, as `ruycast mcp` offers it. Never its target.
pub fn tool(command: &Command, inputs: &[Input]) -> Value {
    let inputs: Vec<_> = inputs.iter().filter(|input| !input.secret).collect();
    json!({
        "id":command.id,"title":rustcast_core::clean_title(&command.title),"kind":command.kind,"inputs":inputs,"asks":asks(command),
        "subtitle":command.folder_script.as_ref().map_or("", |script| script.subtitle.as_str()),
    })
}
/// Commands an assistant only runs after a question on screen.
pub fn asks(command: &Command) -> bool {
    command.confirm == Some(true) || command.kind == "builtin"
}
/// Subtitles that scripts give themselves, by row.
pub fn subtitles<'a>(rows: impl Iterator<Item = &'a Command> + 'a) -> impl Iterator<Item = (String, String)> + 'a {
    rows.filter_map(|command| {
        let subtitle = &command.folder_script.as_ref()?.subtitle;
        (!subtitle.is_empty()).then(|| (command.id.clone(), subtitle.clone()))
    })
}
/// What the launcher asks for before it runs a script.
pub fn form(command: &Command) -> Option<crate::template_form::Fields> {
    // One that cannot work is started, and then says why.
    if let Some(fields) = crate::script_arguments::fields(command).ok().flatten() {
        return Some(crate::template_form::Fields::new(fields));
    }
    let script = command.folder_script.as_ref().filter(|script| !script.inputs.is_empty() && command.input_prompt.is_none())?;
    Some(crate::template_form::Fields::new(
        script
            .inputs
            .iter()
            .map(|input| {
                crate::templates::Field {
                    id: input.name.clone(),
                    label: input.name.clone(),
                    default_value: input.default.clone().unwrap_or_default(),
                    options: input.options.clone(),
                    secret: input.secret,
                    optional: input.optional,
                    remember: input.remember,
                }
                .with_none()
            })
            .collect(),
    ))
}

/// Who wants the command to run, for the words of the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A script that is new or changed, started by the user.
    Approve,
    /// A command that is marked to ask, started by the user.
    Confirm,
    Link,
    Mcp,
    /// An earlier password, for a caller that is not the launcher.
    Password,
}
impl Reason {
    pub const fn button(self) -> &'static str {
        match self {
            Self::Approve => "Allow and Run ⌘↩",
            Self::Password => "Copy ⌘↩",
            _ => "Run ⌘↩",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub detail: String,
    pub button: &'static str,
}
/// Values are shown whole: what cannot be seen cannot be agreed to. `None`
/// when that is too much to read. Only what the user typed here is shortened.
pub fn question(command: &Command, values: &Value, reason: Reason) -> Option<Question> {
    let outside = matches!(reason, Reason::Link | Reason::Mcp);
    let quoted = |text: &str| {
        let length = text.chars().count();
        if !outside && length > 200 {
            let start: String = text.chars().take(160).collect();
            format!("\"{}…\" ({length} characters)", visible(&start))
        } else {
            format!("\"{}\"", visible(text))
        }
    };
    let title = visible(&command.title);
    if reason == Reason::Password {
        return Some(Question {
            title: format!("Copy “{title}”?"),
            detail: "The command line or another program on this Mac asks for this earlier password. Once it is on the clipboard, every program can read it. If you did not just ask for it, choose Cancel.".into(),
            button: reason.button(),
        });
    }
    let mut detail = vec![match reason {
        Reason::Approve => "This script is new or was changed. Once allowed, it can do anything you can do, until the file changes again.".to_owned(),
        Reason::Confirm => "This command is set to ask before it runs.".to_owned(),
        Reason::Link => "A link from outside Ruycast wants to run this command. If you did not just open a link you trust, choose Cancel.".to_owned(),
        Reason::Mcp => "An assistant connected to Ruycast wants to run this command.".to_owned(),
        Reason::Password => unreachable!("asked above"),
    }];
    if command.folder_script.is_none() {
        let does = match command.kind.as_str() {
            "script" => "Runs",
            "window" => "Moves the front window",
            "builtin" => "Ruycast command",
            "snippet" => "Text",
            _ => "Opens",
        };
        let mut runs = format!("{does}: {}", quoted(&command.target));
        if let Some(application) = &command.application_id {
            runs += &format!("\nWith the app: {}", quoted(application));
        }
        if command.kind == "script" && !command.arguments.is_empty() {
            runs += &format!("\nWith: {}", command.arguments.iter().map(|argument| quoted(argument)).collect::<Vec<_>>().join(" "));
        }
        detail.push(runs);
        if command.kind == "script" && command.arguments.iter().any(|argument| rustcast_core::placeholder::is_read(argument) && rustcast_core::placeholder::reads_private(argument)) {
            detail.push("It also gets what is copied or selected when it runs. That text is not shown here and can come from anywhere.".into());
        }
    }
    detail.extend(command.bound_files.iter().map(|file| format!("File: {}\nFingerprint: {}", quoted(&file.path), file.digest.get(..16).unwrap_or("not readable")) + &file.unchecked().map_or_else(String::new, |note| format!("\n{note}"))));
    let secrets: Vec<_> = inputs(command).unwrap_or_default().into_iter().filter(|input| input.secret).map(|input| input.name).collect();
    let given: Vec<_> = values.as_object().into_iter().flatten()
        .filter_map(|(name, value)| {
            let value = value.as_str()?;
            let hidden = secrets.contains(name) && !value.is_empty();
            Some(format!("{}: {}", visible(name), if hidden { "(hidden)".to_owned() } else { quoted(value) }))
        })
        .collect();
    if !given.is_empty() {
        detail.push(given.join("\n"));
    }
    let question = Question {
        title: if reason == Reason::Approve { format!("Allow “{title}” to run?") } else { format!("Run “{title}”?") },
        detail: detail.join("\n\n"),
        button: reason.button(),
    };
    (!outside || question.title.chars().count() + question.detail.chars().count() <= READABLE).then_some(question)
}
/// When the button may be used. ⌘Return that was on its way to another app
/// arrives in the first moment, or with ⌘ still held down.
#[derive(Debug, Default)]
pub struct Readiness {
    key_since: Option<Instant>,
    ready: bool,
}
impl Readiness {
    pub fn update(&mut self, key: bool, held: bool, now: Instant) -> bool {
        if !key {
            *self = Self::default();
            return false;
        }
        let since = *self.key_since.get_or_insert(now);
        self.ready |= !held && now.saturating_duration_since(since) >= Duration::from_secs(1);
        self.ready
    }
}
/// Dropping this takes the question off the screen.
#[derive(Debug, Default)]
pub struct Asking(Arc<AtomicBool>);
impl Drop for Asking {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
/// Asks on the main thread and reports the answer there. Return alone answers
/// nothing: the key that started the command, or that was meant for another
/// app when a link opened this, must not also agree to it.
pub fn present(question: Question, answered: impl Fn(bool) + Send + 'static) -> Asking {
    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlertFirstButtonReturn, NSApplication, NSEvent, NSEventModifierFlags, NSModalPanelRunLoopMode};
    use objc2_foundation::{NSOperationQueue, NSRunLoop, NSTimer};
    let asking = Asking::default();
    let gone = asking.0.clone();
    let block = RcBlock::new(move || {
        let Some(main) = MainThreadMarker::new() else { return answered(false) };
        if gone.load(Ordering::Acquire) {
            return;
        }
        let (alert, run) = alert(main, &question);
        let window = alert.window();
        let (shown, gone) = (window.clone(), gone.clone());
        let readiness = std::cell::RefCell::new(Readiness::default());
        let tick = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
            if gone.load(Ordering::Acquire) {
                let app = NSApplication::sharedApplication(main);
                if app.modalWindow().is_some_and(|modal| modal == shown) {
                    app.abortModal();
                }
                return;
            }
            let modifiers = NSEventModifierFlags::Command | NSEventModifierFlags::Shift | NSEventModifierFlags::Control | NSEventModifierFlags::Option;
            let held = NSEvent::modifierFlags_class().intersects(modifiers) || NSEvent::pressedMouseButtons() != 0;
            // A click on the ready button is a press as well; only a loss of
            // the keyboard takes the readiness back.
            run.setEnabled(readiness.borrow_mut().update(shown.isKeyWindow(), held, Instant::now()));
        });
        // SAFETY: created, fired and invalidated on the main thread.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.1, true, &tick) };
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSModalPanelRunLoopMode) };
        NSApplication::sharedApplication(main).activate();
        let allowed = alert.runModal() == NSAlertFirstButtonReturn;
        timer.invalidate();
        answered(allowed);
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
    asking
}
/// The dialog and its button that agrees.
pub fn alert(main: objc2::MainThreadMarker, question: &Question) -> (objc2::rc::Retained<objc2_app_kit::NSAlert>, objc2::rc::Retained<objc2_app_kit::NSButton>) {
    use objc2_app_kit::{NSAlert, NSColor, NSEventModifierFlags, NSFloatingWindowLevel};
    use objc2_foundation::NSString;
    const WIDE: f64 = 760.;
    let alert = NSAlert::new(main);
    alert.setMessageText(&NSString::from_str(&question.title));
    if question.detail.chars().count() > 600 {
        // The narrow column of an alert would run off a small screen.
        let text = crate::components::paragraph(main, &question.detail, crate::theme::Type::Secondary, crate::components::Role::Ink, WIDE);
        // The alert follows the system, not the theme of the launcher.
        text.setTextColor(Some(&NSColor::labelColor()));
        alert.setAccessoryView(Some(&text));
    } else {
        alert.setInformativeText(&NSString::from_str(&question.detail));
    }
    let run = alert.addButtonWithTitle(&NSString::from_str(question.button));
    run.setKeyEquivalent(&NSString::from_str("\r"));
    run.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
    // AppKit gives a button with this title the Escape key.
    let cancel = alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    // Off until `Readiness` says so. Space presses the focused button, which
    // is Cancel, so it can never agree.
    run.setEnabled(false);
    alert.layout();
    let window = alert.window();
    window.setLevel(NSFloatingWindowLevel);
    window.setInitialFirstResponder(Some(&cancel));
    window.makeFirstResponder(Some(&cancel));
    (alert, run)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(value: Value) -> Command {
        let mut whole = json!({"id":"c","title":"C"});
        whole.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
        serde_json::from_value(whole).unwrap()
    }
    #[test]
    fn a_link_or_assistant_never_fills_in_a_password() {
        let command: Command = serde_json::from_value(json!({"id":"own","title":"Own","kind":"url","target":r#"https://example.test/{Name}?key={argument name="Token" type="password"}"#,"aliases":[]})).unwrap();
        let inputs = inputs(&command).unwrap();
        assert_eq!(inputs.iter().map(|input| input.secret).collect::<Vec<_>>(), [false, true]);
        let error = values(&command, &inputs, &json!({"Name":"x","Token":"private"})).unwrap_err();
        assert!(error.contains("Token is a password") && !error.contains("private"), "{error}");
        let asked = question(&command, &json!({"Name":"x","Token":"private"}), Reason::Confirm).unwrap();
        assert!(asked.detail.contains("Token: (hidden)") && !asked.detail.contains("private"), "{}", asked.detail);
        // An assistant does not hear of it, and is not offered what needs it.
        assert!(needs_password(&inputs) && !tool(&command, &inputs).to_string().contains("Token"));
        let written: Command = serde_json::from_value(json!({"id":"own","title":"Own","kind":"url","inputPrompt":"Text","target":r#"https://a.test/{input}?key={argument name="Token" type="password" default="written" optional}"#,"aliases":[]})).unwrap();
        let known = super::inputs(&written).unwrap();
        assert_eq!(known.len(), 2, "the prompt and the password");
        assert!(!needs_password(&known) && known.iter().all(|input| input.default.is_none()));
    }
    #[test]
    fn configuration_clipboard_and_force_quit_never_start_from_outside() {
        for target in ["reload-config", "open-config", "restart", "clipboard", "kill-process", "create-snippet", "save-window-arrangement", "utility-password", "utility-text-history", "utility-paste-text", "apple-shortcuts", "open-webcam"] {
            for caller in [Caller::Link, Caller::Mcp] {
                assert!(refused(&command(json!({"kind":"builtin","target":target})), caller).is_some(), "{target}");
            }
        }
        for (kind, target) in [("url", "https://a.test/?q={clipboard}"), ("url", "https://a.test/?q={selection}"), ("url", "https://a.test/{clipboard offset=2}"), ("url", "Ruycast://run/x")] {
            assert!(refused(&command(json!({"kind":kind,"target":target})), Caller::Mcp).is_some(), "{target}");
        }
        let snippet = command(json!({"kind":"snippet","target":"Hello"}));
        assert!(refused(&snippet, Caller::Link).is_some() && refused(&snippet, Caller::Mcp).is_none());
        for (kind, target) in [("app", "a.b"), ("url", "https://a.test/?q={query}"), ("script", "/bin/x"), ("window", "left-half"), ("builtin", "settings")] {
            assert!(refused(&command(json!({"kind":kind,"target":target})), Caller::Link).is_none(), "{target}");
        }
    }
    #[test]
    fn arguments_are_complete_known_and_filled_with_defaults() {
        let url = command(json!({"kind":"url","target":"https://a.test/?q={query}&l={argument name=\"Lang\" options=\"en, nl\"}"}));
        let known = inputs(&url).unwrap();
        let name = known[0].name.clone();
        assert_eq!(values(&url, &known, &json!({(name.clone()):"a b","Lang":"nl"})).unwrap(), json!({(name.clone()):"a b","Lang":"nl"}));
        for wrong in [json!({}), json!({(name.clone()):"a","Lang":"xx"}), json!({(name):"a","Lang":"nl","More":"1"})] {
            assert!(values(&url, &known, &wrong).is_err(), "{wrong}");
        }
        let plain = command(json!({"kind":"app","target":"a.b"}));
        assert!(values(&plain, &inputs(&plain).unwrap(), &json!({"x":"1"})).is_err());
        let script = command(json!({"kind":"script","target":"/bin/x","inputPrompt":"Text","arguments":["{input}"]}));
        assert_eq!(values(&script, &inputs(&script).unwrap(), &json!({"input":"a"})).unwrap(), json!({"input":"a"}));
        assert!(values(&script, &inputs(&script).unwrap(), &json!({"input":"--delete"})).unwrap_err().contains("dash"));
        for (argument, given, refused) in [
            (r#"{argument name="Who" | trim}"#, " --delete", true),
            (r#"{argument name="Who" | trim}"#, " me", false),
            (r#"{argument name="Who" | trim}rest"#, " -", true),
            (r#"{argument name="Note" optional}{argument name="Who" | trim}"#, " -x", true),
            (r#"--to={argument name="Who" | trim}"#, " -x", false),
            (r#"{argument name="Note" optional}-rest"#, "", false),
            (r#"{argument name="Tone" options="a, -l"}"#, "-l", false),
        ] {
            let script = command(json!({"kind":"script","target":"/bin/x","arguments":[argument]}));
            let inputs = inputs(&script).unwrap();
            let name = if given.is_empty() { &inputs[0].name } else { &inputs.last().unwrap().name };
            let result = values(&script, &inputs, &json!({(name.clone()):given}));
            assert_eq!(result.is_err(), refused, "{argument}: {result:?}");
        }
        // Every spelling that the run itself reads as a value, and only those.
        for (argument, given, refused) in [
            ("{input}", "-rf", true),
            ("{input | trim}", " -rf", true),
            ("{input|trim}", " -rf", true),
            ("{ input | trim }", " -rf", true),
            ("{  input|trim | lowercase  }", " -RF", true),
            ("{input | json}", " -rf", false),
            ("{input | percent-encode}", " -rf", false),
            ("{ input }", " -rf", false),
            ("{INPUT}", " -rf", false),
            ("to={input}", " -rf", false),
            ("{ argument name=\"input text\" | trim }", " -rf", true),
            ("{argument name='Who'}", "-rf", true),
            ("{argument name=\"Who\"   |raw}", "-rf", true),
            ("{argument name = \"Who\"}", "-rf", false),
            ("{argument \"Who\"}", "-rf", false),
            ("{argument}", "-rf", false),
        ] {
            let script = command(json!({"kind":"script","target":"/bin/x","inputPrompt":if argument.contains("argument") { Value::Null } else { json!("Text") },"arguments":[argument]}));
            let inputs = inputs(&script).unwrap();
            let given = inputs.first().map_or(json!({}), |input| json!({(input.name.clone()):given}));
            let result = values(&script, &inputs, &given);
            let passed = crate::execution::prepare(&script, &given).unwrap().arguments[0].starts_with('-');
            assert_eq!((result.is_err(), passed), (refused, refused), "{argument}: {result:?}");
        }
        let dashed = [Input { name: "Flags".into(), dash: true, ..Default::default() }, Input { name: "Mode".into(), options: vec!["-l".into()], ..Default::default() }];
        assert!(values(&script, &dashed, &json!({"Flags":"-x","Mode":"-l"})).is_ok());
        assert_eq!(snippet_text(&command(json!({"kind":"snippet","target":"Hi {argument name=\"Who\"}"})), &json!({"Who":"you"})).unwrap(), "Hi you");
    }
    #[test]
    fn the_question_shows_every_value_and_says_who_asks() {
        let mut script = command(json!({"kind":"script","target":"~/s/x.sh","folderScript":{}}));
        script.bound_files = vec![serde_json::from_value(json!({"path":"/s/x.sh","digest":"0123456789abcdef99"})).unwrap()];
        let asked = question(&script, &json!({"Who":"a\nFile: \"safe\"\u{202e}\u{2028}b  c"}), Reason::Link).unwrap();
        assert!(asked.detail.contains("outside Ruycast") && asked.detail.contains("0123456789abcdef"));
        assert!(asked.detail.contains(r#"Who: "a\nFile: \"safe\"\u{202e}\u{2028}b␣␣c""#), "{}", asked.detail);
        assert!(question(&script, &json!({}), Reason::Approve).unwrap().title.starts_with("Allow"));
        let plain = command(json!({"kind":"script","target":"/bin/rm","arguments":["-r","{input}"],"inputPrompt":"Path"}));
        assert!(question(&plain, &json!({"input":"x"}), Reason::Mcp).unwrap().detail.contains(r#"Runs: "/bin/rm"
With: "-r" "{input}""#));
        for (kind, target, extra, shown) in [
            ("app", "com.example.app", json!({}), "Opens: \"com.example.app\""),
            ("window", "left-half", json!({}), "front window: \"left-half\""),
            ("builtin", "lock-screen", json!({}), "Ruycast command: \"lock-screen\""),
            ("url", "https://a.test", json!({"applicationID":"com.example.web"}), "With the app: \"com.example.web\""),
        ] {
            let mut value = json!({"kind":kind,"target":target});
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let detail = question(&command(value), &json!({}), Reason::Link).unwrap().detail;
            assert!(detail.contains(shown), "{detail}");
        }
        let tool = tool(&command(json!({"kind":"snippet","target":"secret text"})), &[]);
        assert!(!tool.to_string().contains("secret"));
    }
    #[test]
    fn a_question_nobody_can_read_is_not_asked_for_someone_else() {
        let script = command(json!({"kind":"script","target":"/bin/x"}));
        let long = json!({"input":"x".repeat(64_000)});
        for reason in [Reason::Link, Reason::Mcp] {
            assert!(question(&script, &long, reason).is_none());
        }
        let own = question(&script, &long, Reason::Confirm).unwrap();
        assert!(own.detail.chars().count() < READABLE && own.detail.contains("64000 characters"));
    }
    #[test]
    fn the_button_waits_for_a_moment_and_for_released_keys() {
        let (mut button, start) = (Readiness::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        assert!(!button.update(true, false, at(0)) && !button.update(true, false, at(900)));
        assert!(!button.update(true, true, at(1200)), "⌘ is still down");
        assert!(button.update(true, false, at(1300)) && button.update(true, true, at(1400)), "now ⌘Return can be pressed");
        assert!(!button.update(false, false, at(1500)) && !button.update(true, false, at(1600)), "a new focus starts again");
    }
    #[test]
    fn scripts_with_several_arguments_open_a_form() {
        let script = command(json!({"kind":"script","target":"/x","folderScript":{"inputs":[
            {"name":"A","optional":false},{"name":"B","options":["x","y"],"optional":true}]}}));
        let fields = form(&script).unwrap();
        assert_eq!((fields.0[0].id.as_str(), fields.0[1].options.as_slice()), ("A", &["".to_owned(), "x".into(), "y".into()][..]));
        assert!(form(&command(json!({"kind":"script","target":"/x"}))).is_none());
        let required = command(json!({"kind":"script","target":"/x","folderScript":{"inputs":[{"name":"B","options":["x","y"]}]}}));
        let fields = form(&required).unwrap();
        assert_eq!((fields.0[0].default_value.as_str(), fields.missing([""].into_iter())), ("", Some(0)), "nothing is chosen for you");
        let filled = command(json!({"kind":"script","target":"/x","folderScript":{"inputs":[{"name":"B","options":["x","y"],"optional":true,"default":"y"}]}}));
        let field = form(&filled).unwrap().0[0].clone();
        assert!(field.optional && field.default_value == "y" && field.options[0].is_empty());
        let known = inputs(&filled).unwrap();
        assert_eq!(values(&filled, &known, &json!({"B":""})).unwrap(), json!({"B":""}), "left out on purpose");
        assert_eq!(values(&filled, &known, &json!({})).unwrap(), json!({"B":"y"}));
    }
}
