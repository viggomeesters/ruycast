//! Serialized private usage and bounded operational metadata. No stdout,
//! arguments or input values are persisted. Failed operational metadata uses
//! the original bounded, sanitized diagnostic allowlist.
use crate::{private_storage, profile::SaveReceipt};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs::OpenOptions,
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub(crate) enum ResponseContext<'a> {
    Ordinary,
    Work(Option<&'a str>),
    Interrupted(&'a str),
}

pub(crate) struct ResponseLog<'a> {
    pub redaction: (&'a [String], &'a Path),
    pub context: ResponseContext<'a>,
}
fn bytes(path: &Path, limit: usize, restrict: bool) -> Result<Option<Vec<u8>>, String> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let info = file.metadata().map_err(|e| e.to_string())?;
    if !info.is_file()
        || info.uid() != unsafe { libc::getuid() }
        || info.nlink() != 1
        || info.len() > limit as u64
    {
        return Err("Invalid private activity file".into());
    }
    // Restrict the verified open descriptor before reading even malformed data.
    // Never chmod the path: a linked/replaced entry cannot redirect this repair.
    if restrict && unsafe { libc::fchmod(file.as_raw_fd(), 0o600) } != 0 {
        return Err("Could not restrict command log permissions".into());
    }
    let mut out = vec![];
    file.take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() > limit {
        return Err("Activity file is too large".into());
    }
    Ok(Some(out))
}
fn check_log_directory(root: &Path) -> Result<(), String> {
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)
        .map_err(|e| e.to_string())?;
    let info = directory.metadata().map_err(|e| e.to_string())?;
    if !info.is_dir() || info.uid() != unsafe { libc::getuid() } || info.mode() & 0o077 != 0 {
        return Err("Private profile required".into());
    }
    Ok(())
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LogEntry {
    date: String,
    #[serde(rename = "traceID")]
    trace_id: String,
    #[serde(rename = "commandID")]
    command_id: String,
    source: String,
    phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    success: Option<bool>,
    #[serde(rename = "durationMS", skip_serializing_if = "Option::is_none")]
    duration_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_status: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    applied: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    affected_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cancellation_reason: Option<String>,
}
fn valid_interruption_reason(reason: &str) -> bool {
    ["scope", "superseded", "visibility", "dismissed", "configuration", "shutdown", "multiple", "unknown"].contains(&reason)
}

/// The command log keeps everything for a week, as it always did. Failures
/// are also kept `failure_days` (30–90) in `command-failures.json`, with a
/// small per-day count of runs, so a flood of successes never pushes them
/// out. A separate file keeps the command log readable by older builds.
const FAILURE_LIMIT: usize = 500;
const FAILURE_FILE: &str = "command-failures.json";
pub const FAILURE_DAYS: std::ops::RangeInclusive<i64> = 30..=90;
/// Per UTC day and command: [finished runs, failures]. Bounded per day.
const DAILY_COMMANDS: usize = 300;
type Daily = BTreeMap<String, BTreeMap<String, [i64; 2]>>;
fn is_failure(entry: &Value) -> bool {
    entry["success"] == false
}
/// What a run says that ended before it was done, because somebody stopped it
/// or because its time was up.
pub(crate) fn cut_short(error: &str) -> bool {
    error.to_lowercase().ends_with("request expired or was cancelled.") || error.starts_with("Script cancelled;")
}
/// The user, or something else in Ruycast, stopped it before it was done. An
/// action has a code for that; a run has one when its time was up instead.
fn is_interrupted(entry: &Value) -> bool {
    entry["code"] == "interrupted" || entry["code"] != "timeout" && entry["message"].as_str().is_some_and(cut_short)
}
fn entry_time(entry: &Value) -> Option<f64> {
    entry["date"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp() as f64)
}
fn day_key(timestamp: f64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(timestamp as i64, 0)
        .expect("timestamp")
        .format("%Y-%m-%d")
        .to_string()
}
fn valid_daily(value: &Value) -> Option<Daily> {
    let daily: Daily = serde_json::from_value(value.clone()).ok()?;
    let valid = daily.len() <= 400
        && daily.iter().all(|(day, commands)| {
            chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
                && commands.len() <= DAILY_COMMANDS
                && commands.iter().all(|(id, [runs, failures])| {
                    id.len() <= 512 && *failures >= 0 && runs >= failures
                })
        });
    valid.then_some(daily)
}

fn valid_entries(entries: &[Value]) -> Result<Vec<Value>, String> {
    entries
        .iter()
        .map(|entry| {
            let entry: LogEntry =
                serde_json::from_value(entry.clone()).map_err(|_| "Invalid command log")?;
            if entry.command_id.len() > 512
                || chrono::DateTime::parse_from_rfc3339(&entry.date).is_err()
                || entry.message.as_ref().is_some_and(|s| s.len() > 4096)
                || entry.details.as_ref().is_some_and(|d| d.len() > 6)
                || entry.affected_file.as_ref().is_some_and(|s| s.len() > 1024)
                || entry.cancellation_reason.as_ref().is_some_and(|s| !valid_interruption_reason(s))
            {
                return Err("Invalid command log".into());
            }
            serde_json::to_value(entry).map_err(|e| e.to_string())
        })
        .collect()
}

pub struct Activity {
    root: PathBuf,
    pub counts: HashMap<String, i64>,
    entries: Vec<Value>,
    failures: Vec<Value>,
    daily: Daily,
    failure_days: i64,
    /// Bumped on every recorded entry, clear or retention change.
    pub log_revision: u64,
    writable: bool,
    pub storage_error: Option<String>,
    pub usage_revision: u64,
    /// Uses that `counts` has already and the file not yet.
    noted: Vec<String>,
}
impl Activity {
    fn clean(value: &str, secrets: &[String], home: &Path, limit: usize) -> String {
        use objc2_foundation::{NSCharacterSet, NSRange, NSString, NSStringCompareOptions};
        use unicode_segmentation::UnicodeSegmentation;
        objc2::rc::autoreleasepool(|_| {
            let mut text = value.graphemes(true).take(16384).collect::<String>();
            let mut secrets = secrets.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
            secrets.sort_by_key(|s| std::cmp::Reverse(s.graphemes(true).count()));
            for secret in secrets {
                text = text.replace(secret, "[redacted]");
            }
            if let Some(home) = home.to_str().filter(|s| !s.is_empty()) {
                text = text.replace(home, "~");
            }
            for (pattern, replacement) in [
                (r#"(?i)\b(?:https?|obsidian)://[^\s\"<>]+"#, "[url]"),
                (r#"(?i)\bBearer\s+[^\s\",;]+"#, "Bearer [redacted]"),
                (
                    r#"(?i)\b(password|passwd|token|secret|api[_-]?key|authorization)\b[\"']?\s*[:=]\s*[\"']?[^\s\"',;]+"#,
                    "$1=[redacted]",
                ),
            ] {
                let native = NSString::from_str(&text);
                text = native
                    .stringByReplacingOccurrencesOfString_withString_options_range(
                        &NSString::from_str(pattern),
                        &NSString::from_str(replacement),
                        NSStringCompareOptions::RegularExpressionSearch,
                        NSRange::new(0, native.length()),
                    )
                    .to_string();
            }
            let controls = NSCharacterSet::controlCharacterSet();
            let text = text
                .chars()
                .filter(|c| *c == '\n' || *c == '\t' || !controls.longCharacterIsMember(*c as u32))
                .collect::<String>();
            let mut remaining = limit;
            text.graphemes(true)
                .take_while(|s| {
                    if s.len() > remaining {
                        false
                    } else {
                        remaining -= s.len();
                        true
                    }
                })
                .collect()
        })
    }
    pub fn open(root: &Path) -> Result<Self, String> {
        let (counts, usage_error) = match Self::read_counts(root) {
            Ok(counts) => (counts, None),
            Err(error) => (HashMap::new(), Some(error)),
        };
        let load = || -> Result<Vec<Value>, String> {
            check_log_directory(root)?;
            let Some(data) = bytes(&root.join("command-log.json"), 2_000_000, true)? else {
                return Ok(vec![]);
            };
            let document: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let entries = document["entries"]
                .as_array()
                .ok_or("Invalid command log")?;
            if document["schema"] != 1 || entries.len() > 500 {
                return Err("Invalid command log".into());
            }
            valid_entries(entries)
        };
        let load_failures = |entries: &[Value]| -> Result<(Vec<Value>, Daily, i64), String> {
            check_log_directory(root)?;
            let Some(data) = bytes(&root.join(FAILURE_FILE), 2_000_000, true)? else {
                // First start with this file: the log's own failures seed it.
                let failures = entries.iter().filter(|e| is_failure(e)).cloned().collect();
                return Ok((failures, Daily::new(), *FAILURE_DAYS.start()));
            };
            let document: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let failures = document["failures"].as_array().ok_or("Invalid failure log")?;
            let failure_days = document["failureDays"]
                .as_i64()
                .filter(|n| FAILURE_DAYS.contains(n))
                .ok_or("Invalid failure log")?;
            if document["schema"] != 1 || failures.len() > FAILURE_LIMIT {
                return Err("Invalid failure log".into());
            }
            let daily = valid_daily(&document["daily"]).ok_or("Invalid failure log")?;
            Ok((valid_entries(failures)?, daily, failure_days))
        };
        let unreadable = || {
            Some("Command log could not be read. Use ruycast logs clear --confirm to reset it.".to_string())
        };
        let (entries, failures, daily, failure_days, writable, storage_error) = match load()
            .and_then(|entries| load_failures(&entries).map(|f| (entries, f)))
        {
            Ok((entries, (failures, daily, days))) => (entries, failures, daily, days, true, None),
            Err(_) => (vec![], vec![], Daily::new(), *FAILURE_DAYS.start(), false, unreadable()),
        };
        let mut activity = Self {
            root: root.to_path_buf(),
            counts,
            entries,
            failures,
            daily,
            failure_days,
            log_revision: 0,
            writable,
            storage_error: usage_error.or(storage_error),
            usage_revision: 0,
            noted: vec![],
        };
        activity.prune();
        Ok(activity)
    }
    pub fn usage_damaged(root: &Path) -> bool {
        Self::read_counts(root).is_err()
    }
    fn read_counts(root: &Path) -> Result<HashMap<String, i64>, String> {
        match bytes(&root.join("usage.json"), 1_000_000, false)? {
            Some(b) => serde_json::from_slice(&b).map_err(|_| "Invalid usage data".into()),
            None => Ok(HashMap::new()),
        }
    }
    /// Counts a use before `success` writes it, so that a view published in
    /// between has the order that it keeps.
    pub fn note_success(&mut self, id: &str) {
        let count = self.counts.entry(id.into()).or_default();
        *count = count.saturating_add(1);
        self.noted.push(id.into());
        self.usage_revision = self.usage_revision.wrapping_add(1);
    }
    /// Writes a use. One that was noted is not counted again.
    pub fn success(&mut self, id: &str) -> Result<(), String> {
        if let Some(at) = self.noted.iter().position(|noted| noted == id) {
            self.noted.remove(at);
        }
        let mut counts = Self::read_counts(&self.root)?;
        let count = counts
            .get(id)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Usage count overflow")?;
        counts.insert(id.into(), count);
        let data = serde_json::to_vec_pretty(&counts).map_err(|e| e.to_string())?;
        if data.len() > 1_000_000 {
            return Err("Usage data exceeds the supported size".into());
        }
        let receipt = SaveReceipt::from_outcome(private_storage::write_outcome(
            &self.root.join("usage.json"),
            &data,
            true,
        )?);
        for id in &self.noted {
            let count = counts.entry(id.clone()).or_default();
            *count = count.saturating_add(1);
        }
        if self.counts != counts {
            self.counts = counts;
            self.usage_revision = self.usage_revision.wrapping_add(1);
        }
        if let Some(warning) = receipt.warning {
            return Err(warning);
        }
        Ok(())
    }
    pub fn log_id(id: &str, values: &Value, home: &Path) -> String {
        let mut id = id.chars().take(16384).collect::<String>();
        let mut secrets = values
            .as_object()
            .into_iter()
            .flat_map(|v| v.values())
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for secret in secrets {
            id = id.replace(secret, "[redacted]");
        }
        if let Some(home) = home.to_str() {
            if !home.is_empty() {
                id = id.replace(home, "~");
            }
        }
        let lower = id.to_lowercase();
        let compact = lower
            .chars()
            .filter(|c| !c.is_whitespace() && !['\"', '\''].contains(c))
            .collect::<String>();
        if id.contains("://")
            || lower.split_whitespace().any(|w| w == "bearer")
            || [
                "password",
                "passwd",
                "token",
                "secret",
                "api_key",
                "api-key",
                "apikey",
                "authorization",
            ]
            .iter()
            .any(|key| compact.contains(&format!("{key}=")) || compact.contains(&format!("{key}:")))
        {
            id = "[redacted command]".into();
        }
        let mut bytes = 0;
        id.chars()
            .filter(|c| !c.is_control())
            .take_while(|c| {
                bytes += c.len_utf8();
                bytes <= 512
            })
            .collect()
    }
    pub fn record(
        &mut self,
        trace: &str,
        id: &str,
        source: &str,
        finish: Option<(bool, f64, Option<i64>)>,
    ) {
        self.record_entry(trace, id, source, finish, None);
    }
    pub fn record_response(
        &mut self,
        trace: &str,
        id: &str,
        source: &str,
        ms: f64,
        response: &Value,
        redaction: (&[String], &Path),
    ) {
        self.record_response_context(
            trace,
            id,
            source,
            ms,
            response,
            ResponseLog { redaction, context: ResponseContext::Ordinary },
        );
    }
    pub(crate) fn record_response_context(
        &mut self, trace: &str, id: &str, source: &str, ms: f64, response: &Value,
        logging: ResponseLog<'_>,
    ) {
        let ResponseLog { redaction, context } = logging;
        let trusted_work = matches!(context, ResponseContext::Work(_));
        let interruption = match context {
            ResponseContext::Interrupted(reason) => Some(reason),
            _ => None,
        };
        let (secrets, home) = redaction;
        let ok = response["ok"] == true;
        let error = response["error"].as_str().unwrap_or("Action failed");
        let code = if trusted_work { if ok { "success" } else { crate::analytics::failure_code(error) } } else { response["code"].as_str().unwrap_or_else(|| if ok { "success" } else { crate::analytics::failure_code(error) }) };
        let mut metadata = json!({"code": if trusted_work || (interruption.is_some() && code == "interrupted") { code.to_owned() } else { Self::clean(code, secrets, home, 80) }});
        if !ok && !trusted_work && code == "interrupted" {
            if let Some(reason) = interruption.filter(|r| valid_interruption_reason(r)) {
                metadata["cancellationReason"] = json!(reason);
            }
        }
        if !ok && !trusted_work {
            metadata["message"] = json!(Self::clean(error, secrets, home, 1800));
        }
        if !ok && trusted_work {
            if let ResponseContext::Work(Some(path)) = context {
                metadata["affectedFile"] = json!(path);
            }
        }
        if let Some(applied) = response["applied"]
            .as_bool()
            .or_else(|| response["actionCompleted"].as_bool())
        {
            metadata["applied"] = json!(applied);
        }
        let mut details = serde_json::Map::new();
        if let Some(raw) = response["diagnostics"].as_object().filter(|_| !trusted_work) {
            for key in [
                "provider",
                "providerExitCode",
                "providerStderr",
                "exception",
                "runnerError",
            ] {
                if let Some(value) = raw.get(key) {
                    let text = value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string());
                    details.insert(key.into(), json!(Self::clean(&text, secrets, home, 1000)));
                }
            }
        }
        if !details.is_empty() {
            metadata["details"] = Value::Object(details);
        }
        self.record_entry(
            trace,
            id,
            source,
            Some((ok, ms, response["exitCode"].as_i64())),
            Some(metadata),
        );
    }
    fn record_entry(
        &mut self,
        trace: &str,
        id: &str,
        source: &str,
        finish: Option<(bool, f64, Option<i64>)>,
        metadata: Option<Value>,
    ) {
        let timestamp = now();
        let date = chrono::DateTime::<chrono::Utc>::from_timestamp(timestamp as i64, 0)
            .expect("current timestamp")
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut entry = json!({"date":date,"traceID":trace,"commandID":id,"source":source,"phase":if finish.is_some(){"command.finish"}else{"command.start"}});
        if let Some((ok, ms, exit)) = finish {
            let commands = self.daily.entry(day_key(timestamp)).or_default();
            if commands.len() < DAILY_COMMANDS || commands.contains_key(id) {
                let counts = commands.entry(id.into()).or_default();
                counts[0] += 1;
                counts[1] += i64::from(!ok);
            }
            entry["success"] = json!(ok);
            entry["durationMS"] = json!(ms);
            entry["code"] = json!(if ok { "success" } else { "execution-failed" });
            if let Some(exit) = exit {
                entry["exitStatus"] = json!(exit);
            }
        }
        if let Some(metadata) = metadata {
            entry.as_object_mut().expect("log entry object").extend(
                metadata
                    .as_object()
                    .expect("bounded metadata object")
                    .clone(),
            );
        }
        if is_failure(&entry) {
            self.failures.push(entry.clone());
        }
        self.entries.push(entry);
        self.log_revision = self.log_revision.wrapping_add(1);
        self.prune();
        self.save();
    }
    fn prune(&mut self) {
        let now = now();
        // The command log itself: unchanged, a week and 500 entries.
        let cutoff = now - 7. * 86400.;
        self.entries.retain(|e| entry_time(e).is_some_and(|t| t >= cutoff));
        if self.entries.len() > 500 {
            self.entries.drain(..self.entries.len() - 500);
        }
        let mut cost = self
            .entries
            .iter()
            .map(|e| e.to_string().len() + 512)
            .sum::<usize>();
        while cost > 1_500_000 && self.entries.len() > 1 {
            cost -= self.entries.remove(0).to_string().len() + 512;
        }
        // Failures and daily counts: their own period, count and budget.
        let failure_cutoff = now - self.failure_days as f64 * 86400.;
        self.failures
            .retain(|e| entry_time(e).is_some_and(|t| t >= failure_cutoff));
        if self.failures.len() > FAILURE_LIMIT {
            self.failures.drain(..self.failures.len() - FAILURE_LIMIT);
        }
        let (first_day, today) = (day_key(failure_cutoff), day_key(now));
        // A day ahead of the clock (a clock set back) can never expire.
        self.daily
            .retain(|day, _| *day >= first_day && *day <= today);
        while self.daily.len() > 1
            && serde_json::to_vec_pretty(&self.daily).map_or(0, |v| v.len()) > 300_000
        {
            self.daily.pop_first();
        }
        let mut cost = self
            .failures
            .iter()
            .map(|e| e.to_string().len() + 512)
            .sum::<usize>();
        while cost > 1_200_000 && self.failures.len() > 1 {
            cost -= self.failures.remove(0).to_string().len() + 512;
        }
    }
    pub fn failure_days(&self) -> i64 {
        self.failure_days
    }
    pub fn set_failure_days(&mut self, days: i64) -> Result<(), String> {
        if !FAILURE_DAYS.contains(&days) {
            return Err("Keep failures for 30–90 days.".into());
        }
        if !self.writable {
            return Err(self
                .storage_error
                .clone()
                .unwrap_or_else(|| "Command log could not be read.".into()));
        }
        self.failure_days = days;
        self.log_revision = self.log_revision.wrapping_add(1);
        self.prune();
        self.save();
        self.storage_error.clone().map_or(Ok(()), Err)
    }
    /// Per command over the last `days` days (1–90): finished runs, failures,
    /// failure rate, first and last failure and the last error, most
    /// failures first. Uses only what the log already keeps.
    pub fn summary(&self, days: i64) -> Value {
        self.summary_of(days, |_| true)
    }
    /// The same, but what was interrupted is no failure.
    pub fn own_failures(&self, days: i64) -> Value {
        self.summary_of(days, |entry| !is_interrupted(entry))
    }
    fn summary_of(&self, days: i64, failed: impl Fn(&Value) -> bool) -> Value {
        let days = days.clamp(1, *FAILURE_DAYS.end());
        let now = now();
        let since = now - days as f64 * 86400.;
        let first_day = day_key(since);
        #[derive(Default)]
        struct Row {
            runs: i64,
            failures: i64,
            logged: i64,
            first: Option<f64>,
            last: Option<(f64, Value)>,
        }
        let mut rows: BTreeMap<String, Row> = BTreeMap::new();
        for (_, commands) in self.daily.range(first_day.clone()..) {
            for (id, [runs, failures]) in commands {
                let row = rows.entry(id.clone()).or_default();
                row.runs += runs;
                row.failures += failures;
            }
        }
        // Days from before daily counts existed: count the log's own runs.
        for entry in self.entries.iter().filter(|e| e["phase"] == "command.finish") {
            let Some(time) = entry_time(entry).filter(|t| *t >= since) else {
                continue;
            };
            if self.daily.contains_key(&day_key(time)) {
                continue;
            }
            if let Some(id) = entry["commandID"].as_str() {
                rows.entry(id.into()).or_default().runs += 1;
            }
        }
        for entry in &self.failures {
            if !failed(entry) {
                // The daily counts have it as a failure.
                let day = entry_time(entry).map(day_key).filter(|day| *day >= first_day && self.daily.contains_key(day));
                if let Some(row) = day.and_then(|_| rows.get_mut(entry["commandID"].as_str()?)) {
                    row.failures = (row.failures - 1).max(0);
                }
                continue;
            }
            let Some(time) = entry_time(entry).filter(|t| *t >= since) else {
                continue;
            };
            let Some(id) = entry["commandID"].as_str() else {
                continue;
            };
            let row = rows.entry(id.into()).or_default();
            if !self.daily.contains_key(&day_key(time)) {
                row.logged += 1;
            }
            row.first = Some(row.first.map_or(time, |t: f64| t.min(time)));
            if row.last.as_ref().is_none_or(|(t, _)| time >= *t) {
                row.last = Some((time, entry.clone()));
            }
        }
        let date = |t: f64| {
            chrono::DateTime::<chrono::Utc>::from_timestamp(t as i64, 0)
                .expect("timestamp")
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        let mut commands: Vec<Value> = rows
            .into_iter()
            .map(|(id, row)| {
                // Days from before daily counts still show their failures.
                let failures = row.failures + row.logged;
                let runs = row.runs.max(failures);
                let rate = if runs == 0 { 0. } else { failures as f64 / runs as f64 };
                let mut value = json!({
                    "commandID": id,
                    "runs": runs,
                    "failures": failures,
                    "failureRate": (rate * 1000.).round() / 1000.,
                });
                if let Some(first) = row.first {
                    value["firstFailure"] = json!(date(first));
                }
                if let Some((time, entry)) = row.last {
                    let mut last = json!({"date": date(time), "code": entry["code"]});
                    for key in ["message", "source", "traceID", "durationMS", "exitStatus"] {
                        if !entry[key].is_null() {
                            last[key] = entry[key].clone();
                        }
                    }
                    value["lastFailure"] = last;
                }
                value
            })
            .collect();
        commands.sort_by(|a, b| {
            b["failures"]
                .as_i64()
                .cmp(&a["failures"].as_i64())
                .then_with(|| b["lastFailure"]["date"].as_str().cmp(&a["lastFailure"]["date"].as_str()))
                .then_with(|| a["commandID"].as_str().cmp(&b["commandID"].as_str()))
        });
        let runs: i64 = commands.iter().filter_map(|c| c["runs"].as_i64()).sum();
        let failures: i64 = commands.iter().filter_map(|c| c["failures"].as_i64()).sum();
        json!({
            "sinceDays": days,
            "since": date(since),
            "failureDays": self.failure_days,
            "runs": runs,
            "failures": failures,
            "commands": commands,
        })
    }
    fn save(&mut self) {
        if !self.writable {
            return;
        }
        let result = (|| -> Result<(), String> {
            check_log_directory(&self.root)?;
            for (file, document) in [
                ("command-log.json", json!({"schema":1,"entries":self.entries})),
                (FAILURE_FILE, json!({"schema":1,"failureDays":self.failure_days,"failures":self.failures,"daily":self.daily})),
            ] {
                let data = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
                let receipt = SaveReceipt::from_outcome(private_storage::write_outcome(
                    &self.root.join(file),
                    &data,
                    true,
                )?);
                receipt.warning.map_or(Ok(()), Err)?;
            }
            Ok(())
        })();
        self.storage_error = result.err().map(|_| {
            "Command log could not be saved. Check disk space and profile permissions.".into()
        });
    }
    pub fn path(&self) -> PathBuf {
        self.root.join("command-log.json")
    }
    pub fn entries(&self, request: &Value) -> Vec<Value> {
        // Errors come from the failure log, which reaches further back.
        let source = if request["errorsOnly"] == true { &self.failures } else { &self.entries };
        source
            .iter()
            .rev()
            .filter(|e| {
                request["commandID"]
                    .as_str()
                    .is_none_or(|id| e["commandID"] == id)
                    && (request["errorsOnly"] != true || e["success"] == false)
            })
            .take(request["limit"].as_i64().unwrap_or(50).clamp(1, 500) as usize)
            .cloned()
            .collect()
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.failures.clear();
        self.daily.clear();
        self.log_revision = self.log_revision.wrapping_add(1);
        self.writable = true;
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_was_interrupted_is_no_failure_of_the_command_itself() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        let mut log = |id: &str, response: Value| activity.record_response("trace", id, "launcher", 1., &response, (&[], &dir.0));
        log("mixed", json!({"ok":false,"error":"No such file"}));
        log("mixed", json!({"ok":false,"code":"interrupted","error":"Action interrupted"}));
        log("mixed", json!({"ok":false,"error":"Request expired or was cancelled."}));
        log("left", json!({"ok":false,"code":"interrupted","error":"Action interrupted"}));
        log("left", json!({"ok":false,"error":"Script cancelled; execution may have already occurred."}));
        log("slow", json!({"ok":false,"code":"timeout","error":"Request expired or was cancelled."}));
        log("left", json!({"ok":false,"error":"Utilities request expired or was cancelled."}));
        log("slow", json!({"ok":false,"error":"Script timed out."}));
        log("slow", json!({"ok":false,"error":"Search cancelled or timed out. Refresh to retry."}));
        let row = |summary: &Value, id: &str| summary["commands"].as_array().unwrap().iter().find(|row| row["commandID"] == id).cloned().unwrap();
        // The dashboard keeps its numbers.
        let all = activity.summary(7);
        assert_eq!((&all["failures"], &row(&all, "mixed")["failures"], &row(&all, "left")["failures"]), (&json!(9), &json!(3), &json!(3)));
        let own = activity.own_failures(7);
        assert_eq!((&own["failures"], &row(&own, "mixed")["failures"], &row(&own, "slow")["failures"]), (&json!(4), &json!(1), &json!(3)));
        assert_eq!(row(&own, "mixed")["lastFailure"]["message"], "No such file");
        assert_eq!((&row(&own, "left")["failures"], &row(&own, "left")["lastFailure"]), (&json!(0), &Value::Null));
        assert_eq!(own["commands"][0]["commandID"], "slow");
    }
    #[test]
    fn interruption_reason_is_allowlisted_in_local_log() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        let safe = json!({"ok":false,"code":"interrupted","error":"Action interrupted"});
        activity.record_response_context(
            "trace",
            "fixture",
            "hotkey",
            1.,
            &safe,
            ResponseLog {
                redaction: (&[], &dir.0),
                context: ResponseContext::Interrupted("dismissed"),
            },
        );
        assert_eq!(activity.entries.last().unwrap()["cancellationReason"], "dismissed");
        let mut reopened = Activity::open(&dir.0).unwrap();
        assert_eq!(reopened.entries.last().unwrap()["cancellationReason"], "dismissed");
        let unsafe_reason = json!({"ok":false,"code":"interrupted","error":"Action interrupted","cancellationReason":"private content"});
        reopened.record_response("trace2", "fixture", "hotkey", 1., &unsafe_reason, (&[], &dir.0));
        assert!(reopened.entries.last().unwrap().get("cancellationReason").is_none());
        activity.record_response_context(
            "trace3",
            "fixture",
            "hotkey",
            1.,
            &safe,
            ResponseLog {
                redaction: (&[], &dir.0),
                context: ResponseContext::Interrupted("private content"),
            },
        );
        assert!(activity.entries.last().unwrap().get("cancellationReason").is_none());
        activity.record_response_context(
            "trace4",
            "fixture",
            "hotkey",
            1.,
            &safe,
            ResponseLog {
                redaction: (&["interrupted".into()], &dir.0),
                context: ResponseContext::Interrupted("scope"),
            },
        );
        assert_eq!(activity.entries.last().unwrap()["code"], "interrupted");
    }
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp() -> Temp {
        // Parallel tests in one process can read the same clock value, so a
        // per-process sequence number keeps each directory name unique.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ruycast-activity-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            now().to_bits()
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Temp(path)
    }
    fn entry() -> Value {
        json!({"date":chrono::DateTime::<chrono::Utc>::from_timestamp(now() as i64,0).unwrap().to_rfc3339(),
            "traceID":"trace","commandID":"fixture","source":"cli","phase":"command.finish","success":true})
    }
    #[test]
    fn trusted_work_failure_retains_only_bound_file_and_safe_metadata() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        let response = json!({"ok":false,"error":"PRIVATE text","exitCode":1,"diagnostics":{"providerStderr":"PRIVATE stderr"}});
        activity.record_response_context(
            "trace",
            "task",
            "launcher",
            1.,
            &response,
            ResponseLog {
                redaction: (&[], &dir.0),
                context: ResponseContext::Work(Some("00-inbox/demo/note.md")),
            },
        );
        let reopened = Activity::open(&dir.0).unwrap();
        let entries = reopened.entries(&json!({"errorsOnly":true}));
        assert_eq!(entries[0]["affectedFile"], "00-inbox/demo/note.md");
        let saved = fs::read_to_string(activity.path()).unwrap();
        assert!(!saved.contains("PRIVATE"));
        activity.record_response_context(
            "no-source",
            "task",
            "launcher",
            1.,
            &response,
            ResponseLog {
                redaction: (&[], &dir.0),
                context: ResponseContext::Work(None),
            },
        );
        let no_source = &activity.entries(&json!({"errorsOnly":true}))[0];
        assert!(no_source.get("affectedFile").is_none());
        assert!(no_source.get("message").is_none());
    }
    #[test]
    fn complete_metadata_budget_survives_save_reopen_and_retains_newest_entries() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        let response = json!({"ok":false,"code":"provider_failed","error":"m".repeat(1800),"diagnostics":{"provider":"a".repeat(1000),"providerExitCode":"b".repeat(1000),"providerStderr":"c".repeat(1000),"exception":"d".repeat(1000),"runnerError":"e".repeat(1000)}});
        activity.record_response("prototype", "fixture", "cli", 1., &response, (&[], &dir.0));
        let prototype = activity.entries.last().unwrap().clone();
        activity.entries = (0..500).map(|index| {
            let mut entry = prototype.clone();
            entry["traceID"] = json!(index.to_string());
            entry
        }).collect();
        activity.prune();
        activity.save();
        let mut loaded = Activity::open(&dir.0).unwrap();
        assert!(loaded.storage_error.is_none());
        assert!(loaded.writable);
        let entries = loaded.entries(&json!({"commandID":"fixture","limit":500}));
        assert!(fs::metadata(activity.path()).unwrap().len() <= 1_500_000);
        assert!(entries.len()>1 && entries.len()<500);
        assert_eq!(entries[0]["traceID"], "499");
        assert!(fs::metadata(activity.path()).unwrap().len() <= 2_000_000);
        loaded.record_response("after-reopen", "fixture", "cli", 1., &response, (&[], &dir.0));
        assert!(loaded.storage_error.is_none());
        assert_eq!(Activity::open(&dir.0).unwrap().entries(&json!({}))[0]["traceID"], "after-reopen");
    }
    #[test]
    fn response_metadata_redacts_inputs_credentials_urls_home_and_unlisted_details() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        let home = Path::new("/owned/private-home");
        let secrets = vec!["literal input Ω".to_owned()];
        let response = json!({"ok":false,"code":"provider_failed","exitCode":23,"actionCompleted":true,
            "error":"Status writer rejected literal input Ω at /owned/private-home token=sample-secret-value Bearer bearer-value https://example.invalid/private obsidian://private; password:'password-value'\u{0001}",
            "diagnostics":{"provider":"task-status.sh","providerExitCode":23,"providerStderr":"literal input Ω token=sample-secret-value","exception":"exception owned","runnerError":"/owned/private-home/runner","stdout":"UNLISTED_PRIVATE_PAYLOAD"},
            "stdout":"UNLISTED_PRIVATE_PAYLOAD"});
        activity.record_response("trace", "fixture", "cli", 1., &response, (&secrets, home));
        let entry = &activity.entries(&json!({"errorsOnly":true}))[0];
        assert_eq!(entry["code"], "provider_failed");
        assert_eq!(entry["exitStatus"], 23);
        assert_eq!(entry["applied"], true);
        assert_eq!(entry["details"].as_object().unwrap().len(), 5);
        assert_eq!(entry["details"]["providerExitCode"], "23");
        assert!(entry["message"]
            .as_str()
            .unwrap()
            .contains("Status writer rejected [redacted]"));
        let persisted = fs::read_to_string(activity.path()).unwrap();
        for secret in [
            "literal input Ω",
            "private-home",
            "sample-secret-value",
            "bearer-value",
            "example.invalid",
            "obsidian://",
            "password-value",
            "UNLISTED_PRIVATE_PAYLOAD",
        ] {
            assert!(!persisted.contains(secret), "{secret}");
        }
        assert!(!entry["message"].as_str().unwrap().contains('\u{0001}'));
    }
    #[test]
    fn response_metadata_respects_utf8_limits_and_success_never_records_stdout_or_error() {
        let dir = temp();
        assert_eq!(Activity::clean(&"e\u{301}".repeat(100), &[], &dir.0, 80), "e\u{301}".repeat(26));
        let mut activity = Activity::open(&dir.0).unwrap();
        let response = json!({"ok":false,"code":"🙂".repeat(100),"error":"🙂".repeat(1000),"diagnostics":{"exception":"Ω".repeat(1000)}});
        activity.record_response("trace", "fixture", "cli", 1., &response, (&[], &dir.0));
        let entry = &activity.entries(&json!({}))[0];
        assert_eq!(entry["code"].as_str().unwrap().len(), 80);
        assert_eq!(entry["message"].as_str().unwrap().len(), 1800);
        assert_eq!(entry["details"]["exception"].as_str().unwrap().len(), 1000);
        activity.record_response("success", "fixture", "cli", 1., &json!({"ok":true,"error":"PRIVATE_SUCCESS_ERROR","stdout":"PRIVATE_SUCCESS_OUTPUT","applied":false,"actionCompleted":true}), (&[], &dir.0));
        let loaded = Activity::open(&dir.0).unwrap();
        let entry = &loaded.entries(&json!({}))[0];
        assert_eq!(entry["code"], "success");
        assert_eq!(entry["applied"], false);
        assert!(entry.get("message").is_none());
        let persisted = fs::read_to_string(activity.path()).unwrap();
        assert!(!persisted.contains("PRIVATE_SUCCESS_"));
    }
    #[test]
    fn credential_patterns_input_and_home_are_redacted() {
        for id in [
            "Bearer abc123",
            "token:abc123",
            "passwd=abc123",
            "api-key = \"abc123\"",
            "secret='abc123'",
            "authorization:abc123",
            "https://example.invalid/abc123",
        ] {
            assert!(
                !Activity::log_id(id, &json!({}), Path::new("/Users/test")).contains("abc123"),
                "{id}"
            );
        }
        assert_eq!(
            Activity::log_id(
                "/Users/test/fixture-secret",
                &json!({"input":"secret"}),
                Path::new("/Users/test")
            ),
            "~/fixture-[redacted]"
        );
    }
    #[test]
    fn failures_outlive_successes_until_their_retention_and_never_yield_to_a_flood() {
        let dir = temp();
        let at = |days: f64| {
            chrono::DateTime::<chrono::Utc>::from_timestamp((now() - days * 86400.) as i64, 0)
                .unwrap()
                .to_rfc3339()
        };
        let mut success = entry();
        success["date"] = json!(at(10.));
        let mut failure = entry();
        failure["success"] = json!(false);
        failure["code"] = json!("action-failed");
        failure["message"] = json!("Fixture failed");
        let mut kept = failure.clone();
        kept["date"] = json!(at(20.));
        kept["traceID"] = json!("kept");
        let mut expired = failure.clone();
        expired["date"] = json!(at(31.));
        fs::write(
            dir.0.join("command-log.json"),
            serde_json::to_vec(&json!({"schema":1,"entries":[expired,success,kept]})).unwrap(),
        )
        .unwrap();
        let mut activity = Activity::open(&dir.0).unwrap();
        assert!(activity.storage_error.is_none());
        assert!(activity.entries(&json!({"limit":500})).is_empty(), "the log keeps a week");
        let entries = activity.entries(&json!({"errorsOnly":true,"limit":500}));
        assert_eq!(entries.len(), 1, "a 31-day failure expires, a 20-day one stays");
        assert_eq!(entries[0]["traceID"], "kept");
        // The command log keeps its original shape, readable by older builds.
        let log: Value = serde_json::from_slice(&fs::read(activity.path()).unwrap()).unwrap();
        assert_eq!(log.as_object().unwrap().len(), 2, "{log}");
        // Old logs have no daily counts: the logged failure still counts.
        let summary = activity.summary(30);
        assert_eq!(summary["commands"][0]["failures"], 1);
        assert_eq!(summary["commands"][0]["runs"], 1);
        assert_eq!(summary["commands"][0]["lastFailure"]["message"], "Fixture failed");
        assert!(activity.summary(7)["commands"].as_array().unwrap().is_empty());
        for index in 0..1200 {
            activity.record(&format!("s{index}"), "busy", "hotkey", Some((true, 1., None)));
        }
        let failures = activity.entries(&json!({"errorsOnly":true,"limit":500}));
        assert_eq!(failures.len(), 1, "1200 successes leave the failure in place");
        assert_eq!(activity.entries(&json!({"commandID":"busy","limit":500})).len(), 500);
        for index in 0..600 {
            activity.record(&format!("f{index}"), "broken", "cli", Some((false, 1., None)));
        }
        let reopened = Activity::open(&dir.0).unwrap();
        assert!(reopened.storage_error.is_none());
        let failures = reopened.entries(&json!({"errorsOnly":true,"limit":500}));
        assert_eq!(failures.len(), 500, "failures have their own limit");
        assert_eq!(failures[0]["traceID"], "f599");
        assert!(reopened.entries(&json!({"limit":500})).len() <= 500);
        assert!(fs::metadata(dir.0.join(FAILURE_FILE)).unwrap().len() <= 2_000_000);
    }
    #[test]
    fn summary_counts_runs_failures_and_the_last_error_per_command() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        for ok in [true, true, false, true] {
            activity.record_response(
                "t",
                "link.mail",
                "hotkey",
                12.,
                &json!({"ok":ok,"error":"Mail could not open"}),
                (&[], &dir.0),
            );
        }
        activity.record("start-only", "link.mail", "hotkey", None);
        activity.record("ok", "window.left", "hotkey", Some((true, 1., None)));
        let summary = Activity::open(&dir.0).unwrap().summary(7);
        assert_eq!(summary["sinceDays"], 7);
        assert_eq!(summary["failureDays"], 30);
        assert_eq!(summary["runs"], 5);
        assert_eq!(summary["failures"], 1);
        let first = &summary["commands"][0];
        assert_eq!(first["commandID"], "link.mail");
        assert_eq!(first["runs"], 4, "start entries are not runs");
        assert_eq!(first["failures"], 1);
        assert_eq!(first["failureRate"], 0.25);
        assert_eq!(first["lastFailure"]["message"], "Mail could not open");
        assert_eq!(first["lastFailure"]["source"], "hotkey");
        assert_eq!(first["firstFailure"], first["lastFailure"]["date"]);
        assert_eq!(summary["commands"][1]["failures"], 0);
        assert!(summary["commands"][1].get("lastFailure").is_none());
    }
    #[test]
    fn failure_retention_is_configurable_within_30_to_90_days_and_survives_reopen() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        assert!(activity.set_failure_days(29).is_err());
        assert!(activity.set_failure_days(91).is_err());
        activity.set_failure_days(90).unwrap();
        let mut old = entry();
        old["success"] = json!(false);
        old["date"] = json!(chrono::DateTime::<chrono::Utc>::from_timestamp((now() - 60. * 86400.) as i64, 0).unwrap().to_rfc3339());
        activity.failures.push(old);
        activity.save();
        let mut reopened = Activity::open(&dir.0).unwrap();
        assert_eq!(reopened.failure_days(), 90);
        assert_eq!(reopened.entries(&json!({"errorsOnly":true})).len(), 1);
        reopened.set_failure_days(30).unwrap();
        assert!(reopened.entries(&json!({"errorsOnly":true})).is_empty());
        let failures = dir.0.join(FAILURE_FILE);
        let mut invalid: Value = serde_json::from_slice(&fs::read(&failures).unwrap()).unwrap();
        invalid["failureDays"] = json!(7);
        fs::write(&failures, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(Activity::open(&dir.0).unwrap().storage_error.is_some());
    }
    #[test]
    fn load_prunes_retention_and_whitelists_unknown_payloads() {
        let dir = temp();
        let mut old = entry();
        old["date"] = json!("2020-01-01T00:00:00Z");
        let mut recent = entry();
        recent["stdout"] = json!("fixture secret payload");
        recent["arguments"] = json!(["fixture secret payload"]);
        fs::write(
            dir.0.join("command-log.json"),
            serde_json::to_vec(&json!({"schema":1,"entries":[old,recent]})).unwrap(),
        )
        .unwrap();
        let mut activity = Activity::open(&dir.0).unwrap();
        let entries = activity.entries(&json!({}));
        assert_eq!(entries.len(), 1);
        assert!(entries[0].get("stdout").is_none());
        activity.record("new", "fixture", "cli", None);
        let bytes = fs::read_to_string(dir.0.join("command-log.json")).unwrap();
        assert!(!bytes.contains("fixture secret payload"));
    }
    #[test]
    fn malformed_optional_types_preserve_existing_log_until_clear() {
        for invalid in [
            json!({"success":"true"}),
            json!({"details":{"key":["not a string"]}}),
        ] {
            let dir = temp();
            let mut value = entry();
            value
                .as_object_mut()
                .unwrap()
                .extend(invalid.as_object().unwrap().clone());
            let bytes = serde_json::to_vec(&json!({"schema":1,"entries":[value]})).unwrap();
            fs::write(dir.0.join("command-log.json"), &bytes).unwrap();
            let mut activity = Activity::open(&dir.0).unwrap();
            assert!(activity.storage_error.is_some());
            activity.record("new", "fixture", "cli", None);
            assert_eq!(fs::read(dir.0.join("command-log.json")).unwrap(), bytes);
            activity.clear();
            assert!(activity.storage_error.is_none());
        }
    }
    #[test]
    fn existing_log_is_restricted_before_decoding_and_unqualified_files_stay_untouched() {
        let dir = temp();
        let path = dir.0.join("command-log.json");
        let original = b"broken diagnostic file";
        fs::write(&path, original).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let mut activity = Activity::open(&dir.0).unwrap();
        assert!(activity.entries(&json!({})).is_empty());
        activity.record("own", "fixture", "cli", None);
        assert!(activity.storage_error.is_some());
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read(&path).unwrap(), original);

        let linked = temp();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&path, linked.0.join("command-log.json")).unwrap();
        let mut refused = Activity::open(&linked.0).unwrap();
        assert!(refused.storage_error.is_some());
        refused.record("own", "fixture", "cli", None);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o644);
        assert_eq!(fs::read(&path).unwrap(), original);

        let hardlinked = temp();
        fs::hard_link(&path, hardlinked.0.join("command-log.json")).unwrap();
        let refused = Activity::open(&hardlinked.0).unwrap();
        assert!(refused.storage_error.is_some());
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o644);
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    #[test]
    fn original_log_bounds_filters_reload_and_clear_contract() {
        let dir = temp();
        let mut activity = Activity::open(&dir.0).unwrap();
        for index in 0..600 {
            activity.record(
                &index.to_string(),
                "fixture",
                "cli",
                Some((index % 2 == 0, 1., None)),
            );
            if index == 0 {
                assert!(activity.storage_error.is_none());
                assert_eq!(
                    fs::metadata(activity.path()).unwrap().mode() & 0o777,
                    0o600
                );
            }
        }
        let path = activity.path();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let mut loaded = Activity::open(&dir.0).unwrap();
        assert!(loaded.storage_error.is_none());
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let entries = loaded.entries(&json!({"limit":500}));
        assert_eq!(entries.len(), 500);
        assert_eq!(entries[0]["traceID"], "599");
        assert_eq!(entries[499]["traceID"], "100");
        assert_eq!(
            loaded
                .entries(&json!({"commandID":"fixture","errorsOnly":true,"limit":3}))
                .iter()
                .map(|e| e["traceID"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["599", "597", "595"]
        );
        assert!(loaded
            .entries(&json!({"commandID":"other","limit":500}))
            .is_empty());
        let cleaned = Activity::log_id(&"🙂".repeat(1000), &json!({}), &dir.0);
        assert_eq!(cleaned.len(), 512);
        assert!(cleaned.chars().all(|c| c == '🙂'));
        let cleaned = Activity::clean(&"🙂".repeat(1000), &[], &dir.0, 512);
        assert_eq!(cleaned, "🙂".repeat(128));
        loaded.clear();
        assert!(loaded.storage_error.is_none());
        assert!(Activity::open(&dir.0)
            .unwrap()
            .entries(&json!({"limit":500}))
            .is_empty());
    }
    #[test]
    fn insecure_or_linked_profile_refuses_log_read_and_never_repairs_its_mode() {
        let dir = temp();
        let path = dir.0.join("command-log.json");
        let original = serde_json::to_vec(&json!({"schema":1,"entries":[entry()]})).unwrap();
        fs::write(&path, &original).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        let mut refused = Activity::open(&dir.0).unwrap();
        assert!(refused.storage_error.is_some());
        assert!(refused.entries(&json!({})).is_empty());
        refused.record("own", "fixture", "cli", None);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o644);
        assert_eq!(fs::metadata(&dir.0).unwrap().mode() & 0o777, 0o755);

        let empty = temp();
        let absent_log = empty.0.join("command-log.json");
        fs::set_permissions(&empty.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!absent_log.exists());
        let mut refused = Activity::open(&empty.0).unwrap();
        assert!(refused.storage_error.is_some());
        refused.record("own", "fixture", "cli", None);
        assert!(refused.storage_error.is_some());
        assert!(!absent_log.exists());
        assert_eq!(fs::metadata(&empty.0).unwrap().mode() & 0o777, 0o755);

        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o700)).unwrap();
        let link_owner = temp();
        let alias = link_owner.0.join("profile-alias");
        std::os::unix::fs::symlink(&dir.0, &alias).unwrap();
        let mut refused = Activity::open(&alias).unwrap();
        assert!(refused.storage_error.is_some());
        assert!(refused.entries(&json!({})).is_empty());
        refused.record("own", "fixture", "cli", None);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o644);
    }
}
