//! Finding a command, and telling whether it is still the same one.
use super::*;

pub(super) fn execution_identity(a: &rustcast_core::Command, b: &rustcast_core::Command) -> bool {
    a.id == b.id
        && a.kind == b.kind
        && a.target == b.target
        && a.arguments == b.arguments
        && a.timeout == b.timeout
        && a.input_prompt == b.input_prompt
        && a.application_id == b.application_id
        && a.folder_script == b.folder_script
        && a.bound_files == b.bound_files
        && b.enabled != Some(false)
}
pub(super) fn origin_valid_parts(
    config: &crate::profile::ConfigStore,
    apps: &[rustcast_core::Command],
    generation: u64,
    context: &ExecutionContext,
) -> bool {
    if context.file != config.file {
        return false;
    }
    if let Some(key) = &context.requested_key {
        let commands = &config.current().commands;
        if commands
            .iter()
            .any(|c| c.enabled == Some(false) && name_matches(c, key))
        {
            return false;
        }
        let saved = commands.iter().find(|c| name_matches(c, key));
        match (&context.origin, saved) {
            (ExecutionOrigin::Saved, Some(c)) if execution_identity(&context.command, c) => {}
            (ExecutionOrigin::Discovered(_) | ExecutionOrigin::Service(_), None) if command_key(&context.command.id) == *key => {}
            (ExecutionOrigin::Utility,None) if command_key(&context.command.id)==*key=>{}
            (ExecutionOrigin::Copy(original), Some(c)) if execution_identity(original, c) => {}
            _ => return false,
        }
    }
    match &context.origin {
        ExecutionOrigin::Clipboard(_) => false,
        ExecutionOrigin::Copy(original) => {
            // Copying runs nothing, so a disabled item or a discovered
            // System Settings pane may be copied while it still matches.
            let same = |c: &rustcast_core::Command| {
                execution_identity(
                    original,
                    &rustcast_core::Command {
                        enabled: None,
                        ..c.clone()
                    },
                )
            };
            answers::service(original)
                || crate::answers::is_answer(original)
                || config.current().commands.iter().any(same)
                || apps.iter().any(same)
        }
        ExecutionOrigin::Utility=>utilities::recognizes(&context.command)&&context.command.target.starts_with("utility.history:"),
        ExecutionOrigin::Service(pin)=>*pin==config.revision && answers::service(&context.command),
        ExecutionOrigin::Saved => {
            config
                .current()
                .commands
                .iter()
                .any(|c| execution_identity(&context.command, c))
                && (context.command.kind != "app"
                    || !crate::applications::disabled_target(
                        &config.current().commands,
                        &context.command.target,
                    ))
        }
        ExecutionOrigin::Discovered(pin) => {
            *pin == generation
                && apps.iter().any(|c| execution_identity(&context.command, c))
                && crate::applications::available(&config.current().commands, &context.command)
        }
    }
}
pub(super) fn origin_valid(state: &SharedState, context: &ExecutionContext) -> bool {
    if let ExecutionOrigin::Clipboard(revision)=context.origin {return state.clipboard.as_ref().is_some_and(|s|s.revision==revision&&s.items.iter().any(|c|format!("clipboard:{}",c.id)==context.command.id));}
    if matches!(context.origin,ExecutionOrigin::Utility){return context.file==state.configuration.file&&state.utility.command(&command_key(&context.command.id)).is_some_and(|command|execution_identity(command,&context.command)||crate::utilities::type_command(command).is_some_and(|typed|execution_identity(&typed,&context.command)));}
    origin_valid_parts(
        &state.configuration,
        &state.applications,
        state.applications_revision,
        context,
    )
}
pub(super) fn service_file(command:&rustcast_core::Command)->bool {command.kind=="path" && command.id==format!("system.file.{:x}",<sha2::Sha256 as sha2::Digest>::digest(command.target.as_bytes())) && command.enabled!=Some(false)}
pub(super) fn resolve_command(
    state: &SharedState,
    window: &WindowRuntime,
    id: &str,
) -> Result<(rustcast_core::Command, ExecutionOrigin), String> {
    let id = command_key(id);
    if state.configuration.current().commands.iter().any(|c| {
        c.enabled == Some(false)
            && (command_key(&c.id) == id || c.aliases.iter().any(|a| command_key(a) == id))
    }) {
        return Err("Command is disabled.".into());
    }
    let saved = state
        .configuration
        .current()
        .commands
        .iter()
        .find(|c| command_key(&c.id) == id || c.aliases.iter().any(|a| command_key(a) == id));
    let (command, origin) = match saved {
        Some(c) => (c.clone(), ExecutionOrigin::Saved),
        None if state.utility.command(&id).is_some() =>(state.utility.command(&id).unwrap().clone(),ExecutionOrigin::Utility),
        None => (
            (0..window.session.catalog.len())
                .map(|i| window.session.catalog.command(i))
                .find(|c| command_key(&c.id) == id || c.aliases.iter().any(|a|command_key(a)==id)).cloned().or_else(||state.system.command(&id).filter(service_file))
                .ok_or(if id.starts_with(crate::utilities::ROW) { crate::utilities::EXPIRED } else { "Unknown command." })?,
            ExecutionOrigin::Discovered(state.applications_revision),
        ),
    };
    if command.enabled == Some(false)
        || (command.kind == "app"
            && crate::applications::disabled_target(
                &state.configuration.current().commands,
                &command.target,
            ))
    {
        return Err("Command is disabled.".into());
    }
    let origin=if answers::service(&command) && matches!(origin,ExecutionOrigin::Discovered(_)){ExecutionOrigin::Service(state.configuration.revision)}else{origin};
    Ok((command, origin))
}
pub(crate) fn command_key(value: &str) -> String {
    objc2::rc::autoreleasepool(|_| {
        objc2_foundation::NSString::from_str(value)
            .lowercaseString()
            .precomposedStringWithCanonicalMapping()
            .to_string()
    })
}
pub(super) fn name_matches(command: &rustcast_core::Command, key: &str) -> bool {
    command_key(&command.id) == key || command.aliases.iter().any(|a| command_key(a) == key)
}
/// Every command by its current name, and how many come from the configuration.
pub(super) fn known_commands(state: &SharedState) -> (Vec<rustcast_core::Command>, usize) {
    let saved = &state.configuration.current().commands;
    (crate::management_commands::catalog(saved).into_iter().chain(state.applications.iter().cloned()).collect(), saved.len())
}
