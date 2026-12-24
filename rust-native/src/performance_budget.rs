//! What Ruycast may cost, and whether this running process stays within it.
//! Everything is measured in memory; nothing is stored or sent.
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy)]
enum Statistic {
    P95,
    Median,
}
#[derive(Clone, Copy)]
struct Budget {
    name: &'static str,
    title: &'static str,
    limit: f64,
    unit: &'static str,
    statistic: Statistic,
    /// Fewer samples say too little to pass or fail.
    least: usize,
}
pub const OPENING_LIMIT_MS: f64 = 50.;
pub const TYPING_LIMIT_MS: f64 = 16.;
/// The one table of budgets; docs/PERFORMANCE.md explains the numbers. With
/// fewer than 20 samples a p95 is no more than the slowest one.
const BUDGETS: [Budget; 5] = [
    Budget { name: "opening", title: "Shortcut to launcher, p95", limit: OPENING_LIMIT_MS, unit: "ms", statistic: Statistic::P95, least: 20 },
    Budget { name: "typing", title: "Key to results, p95", limit: TYPING_LIMIT_MS, unit: "ms", statistic: Statistic::P95, least: 20 },
    Budget { name: "start", title: "Start to searchable apps", limit: 1000., unit: "ms", statistic: Statistic::Median, least: 1 },
    Budget { name: "memory", title: "Memory footprint", limit: 120., unit: "MB", statistic: Statistic::Median, least: 1 },
    Budget { name: "idleCpu", title: "Processor while idle, median", limit: 0.5, unit: "%", statistic: Statistic::Median, least: 3 },
];

/// Samples of this process, in the units of the table.
#[derive(Default)]
pub struct Samples {
    pub opening: Vec<f64>,
    pub typing: Vec<f64>,
    pub start: Vec<f64>,
    pub memory: Vec<f64>,
    pub idle_cpu: Vec<f64>,
    /// Openings and queries that passed their limit and then never finished:
    /// closed, or replaced by the next key. They have no duration to judge.
    pub unfinished_openings: u64,
    pub unfinished_queries: u64,
}
impl Samples {
    fn unfinished(&self, name: &str) -> Option<u64> {
        match name {
            "opening" => Some(self.unfinished_openings),
            "typing" => Some(self.unfinished_queries),
            _ => None,
        }
    }
    fn named(&self, name: &str) -> &[f64] {
        match name {
            "opening" => &self.opening,
            "typing" => &self.typing,
            "start" => &self.start,
            "memory" => &self.memory,
            "idleCpu" => &self.idle_cpu,
            _ => &[],
        }
    }
}
fn statistic(kind: Statistic, samples: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = samples.iter().copied().filter(|n| n.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let fraction = match kind {
        Statistic::P95 => 0.95,
        Statistic::Median => 0.5,
    };
    sorted.get(((sorted.len() as f64 * fraction).ceil() as usize).saturating_sub(1)).copied()
}
/// The reply of `performance.check`. Too few samples is not a failure.
pub fn check(samples: &Samples) -> Value {
    let mut within = true;
    let rows: Vec<_> = BUDGETS
        .iter()
        .map(|budget| {
            let unfinished = samples.unfinished(budget.name);
            let samples = samples.named(budget.name);
            let measured = statistic(budget.statistic, samples);
            let result = match measured {
                Some(measured) if samples.len() >= budget.least => {
                    if measured > budget.limit { "over budget" } else { "pass" }
                }
                _ => "too few samples",
            };
            within &= result != "over budget";
            json!({"name":budget.name,"title":budget.title,"measured":measured,"budget":budget.limit,"unit":budget.unit,"samples":samples.len(),"samplesNeeded":budget.least,"unfinished":unfinished,"result":result})
        })
        .collect();
    json!({"ok":true,"result":rows,"withinBudget":within})
}

const IDLE_INTERVAL: Duration = Duration::from_secs(30);
const IDLE_LIMIT: usize = 60;
/// Processor use over stretches in which nobody used Ruycast. It rides on the
/// passes the runtime makes anyway, so measuring causes no wakeups.
#[derive(Default)]
pub struct IdleMeter {
    since: Option<(Instant, Duration)>,
    samples: VecDeque<f64>,
}
impl IdleMeter {
    pub fn pass(&mut self, now: Instant, busy: bool, processor: impl FnOnce() -> Option<Duration>) {
        if busy {
            self.since = None;
            return;
        }
        let Some((since, used)) = self.since else {
            self.since = processor().map(|used| (now, used));
            return;
        };
        let elapsed = now.saturating_duration_since(since);
        if elapsed < IDLE_INTERVAL {
            return;
        }
        let Some(total) = processor() else {
            self.since = None;
            return;
        };
        if self.samples.len() == IDLE_LIMIT {
            self.samples.pop_front();
        }
        self.samples.push_back(100. * total.saturating_sub(used).as_secs_f64() / elapsed.as_secs_f64());
        self.since = Some((now, total));
    }
    pub fn samples(&self) -> Vec<f64> {
        self.samples.iter().copied().collect()
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Processor time this process used so far, on all cores.
pub fn processor_time() -> Option<Duration> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the owned structure when it returns zero.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let part = |time: libc::timeval| Duration::new(time.tv_sec.max(0) as u64, time.tv_usec.max(0) as u32 * 1000);
    Some(part(usage.ru_utime) + part(usage.ru_stime))
}
/// The memory macOS charges to this process, in the units of Activity Monitor,
/// where one MB is 1,048,576 bytes.
pub fn footprint_megabytes() -> Option<f64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the flavor matches the owned structure, filled on success.
    let usage = unsafe {
        if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    Some(usage.ri_phys_footprint as f64 / 1_048_576.)
}
/// Time since macOS created this process, so loading the program counts too.
pub fn process_age() -> Option<Duration> {
    let started = crate::system_search::native::identity(std::process::id() as i32)?;
    let started = UNIX_EPOCH + Duration::from_secs(started.seconds) + Duration::from_micros(started.micros);
    SystemTime::now().duration_since(started).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result<'a>(reply: &'a Value, name: &str) -> &'a Value {
        &reply["result"].as_array().unwrap().iter().find(|row| row["name"] == name).unwrap()["result"]
    }
    #[test]
    fn each_line_passes_fails_or_says_it_knows_too_little() {
        let mut samples = Samples { opening: vec![30.; 40], typing: vec![90.; 19], memory: vec![88.], ..Default::default() };
        let reply = check(&samples);
        assert_eq!(result(&reply, "opening"), "pass");
        assert_eq!(result(&reply, "typing"), "too few samples");
        assert_eq!(result(&reply, "idleCpu"), "too few samples");
        assert_eq!(result(&reply, "memory"), "pass");
        assert_eq!(reply["withinBudget"], true);
        // Three slow openings in forty are more than one in twenty.
        samples.opening[..3].fill(400.);
        let reply = check(&samples);
        assert_eq!(result(&reply, "opening"), "over budget");
        assert_eq!(reply["withinBudget"], false);
        // One slow opening in nineteen would decide the p95 on its own.
        let few = check(&Samples { opening: [vec![30.; 18], vec![400.]].concat(), unfinished_openings: 2, ..Default::default() });
        assert_eq!(result(&few, "opening"), "too few samples");
        assert_eq!((&few["result"][0]["unfinished"], &few["result"][3]["unfinished"]), (&json!(2), &Value::Null));
    }
    #[test]
    fn idle_processor_use_leaves_out_every_stretch_with_activity() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let used = |ms| move || Some(Duration::from_millis(ms));
        let mut meter = IdleMeter::default();
        meter.pass(at(0), false, used(0));
        meter.pass(at(10), false, || panic!("read before the interval ended"));
        meter.pass(at(60), false, used(300));
        assert_eq!(meter.samples(), [0.5]);
        // The launcher opens: this stretch does not count, the next one does.
        meter.pass(at(70), true, || panic!("read while in use"));
        meter.pass(at(80), false, used(9000));
        meter.pass(at(120), false, used(9040));
        assert_eq!(meter.samples(), [0.5, 0.1]);
    }
    #[test]
    fn this_process_reports_its_own_use() {
        assert!(processor_time().is_some());
        assert!(footprint_megabytes().is_some_and(|mb| mb > 0.5));
        assert!(process_age().is_some_and(|age| age < Duration::from_secs(3600)));
    }
}
