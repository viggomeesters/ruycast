//! Rust host domain and persistence, without native handles or UI startup.
pub mod artifact_lease;
pub mod benchmark_host;
pub mod actions;
pub mod activity;
pub mod auto_quit;
pub mod analytics;
pub mod analytics_dashboard;
pub mod insights;
pub mod caps_io;
pub mod caps_lock;
pub mod carbon_hotkeys;
pub mod catalog;
pub mod clipboard_items;
pub mod clipboard_join;
pub mod clipboard_ownership;
pub mod clipboard_text;
pub mod undo;
pub mod quick_look;
pub mod file_actions;
pub mod clipboard_pace;
pub mod clipboard_import;
pub mod clipboard_history;
pub mod clipboard_queries;
pub mod clipboard_image;
pub mod command_identity;
pub mod config_effects;
pub mod configuration_jobs;
pub mod connected;
pub mod control;
mod deadline;
pub mod execution;
mod hid_io;
pub mod hid_service;
pub mod hotkeys;
pub mod hotkey_conflict;
pub mod keyboard_service;
pub mod keyboard_state;
pub mod keyword_capture;
pub mod keyword_effects;
mod keyword_io;
pub mod keyword_matcher;
pub mod keyword_target;
pub mod native_text;
pub mod observe;
pub mod outside;
pub mod presentation;
pub mod profile;
pub mod permissions;
pub mod performance_budget;
pub mod performance_trace;
mod performance_signposts;
pub mod answers;
pub mod home;
pub mod argument_values;
pub mod fallback;
pub mod query_ranking;
pub mod ranking;
pub mod recorder;
mod request_values;
pub mod runtime;
pub mod runtime_health;
pub mod components;
pub mod action_menu;
pub mod launcher_layout;
pub mod open_with;
pub mod session;
pub mod theme;
pub mod snippet_days;
pub mod state;
pub mod storage_recovery;
pub mod script_arguments;
pub mod empty_states;
pub mod first_run;
pub mod system_hotkeys;
pub mod crash_record;
pub mod background;
pub mod startup;
pub mod system_search;
pub mod supervision;
pub mod workspace_activation;
// One reviewed implementation serves the existing CLI and new host.
#[path = "../../rust/src/private_storage.rs"]
pub mod private_storage;

pub mod creation;

pub mod library;
pub mod management_commands;
pub mod optional_commands;
pub mod settings_surface;
pub mod menu_bar;

pub mod script_result;

pub mod script_session;
mod secure_input_holder;

pub mod app_choice;
pub mod applications;
mod application_watch;
pub mod system_settings;

pub mod utilities;
pub mod utility_storage;
pub mod password_history;
pub mod utility_jobs;
pub mod workspace;
pub mod window_placement;
pub mod displays;
pub mod window_arrangement;
pub mod window_cycle;
pub mod window_layout;
pub mod os_command;
pub mod file_index;
pub mod file_search;
pub mod processes;
pub mod resource_sampler;
pub mod local_icons;
pub mod monitor;
pub mod system_actions;
pub mod webcam;
pub mod builtin_effects;

pub mod main_services;
pub mod selection;
pub mod templates;

pub mod template_form;
pub mod form_rules;
pub mod form_parts;

pub mod paste;
pub mod snippet_choice;
pub mod snippet_choice_request;
pub mod snippet_clipboard;
pub mod snippet_output;

pub mod responder_edit;
#[path = "native_snippet_choice.rs"]
pub mod snippet_choice_window;

pub mod clipboard_preview;
pub mod website_icons;
pub mod task_date;
#[cfg(any(test, feature = "test-tools"))]
pub mod test_fixtures;
#[cfg(feature = "test-tools")]
pub mod layout_parts;
#[cfg(any(test, feature = "test-tools"))]
pub mod layout_rules;

pub mod raycast_import;

mod failure_context;
