//! One rule for every client that sends a probe to a hidden host.
use serde_json::Value;
use std::time::{Duration, Instant};

/// The answer when a new view was published between the request and its turn on
/// the main thread. The host gives it before it does anything for the probe.
pub const UNPUBLISHED: &str = "Native view changed before probe dispatch.";
/// Sends `request`, and until `end` sends a probe again that the host refused
/// for a view it still had to show. Every other answer or error is final.
pub fn answered<E>(request: &Value, end: Instant, send: impl Fn(&Value) -> Result<Value, E>) -> Result<Value, E> {
    let pause = Duration::from_millis(10);
    loop {
        let answer = send(request)?;
        if request["op"] != "native.test" || answer["error"] != UNPUBLISHED || Instant::now() + pause >= end {
            return Ok(answer);
        }
        std::thread::sleep(pause);
    }
}
/// For a client that waits a few seconds for each answer.
#[allow(dead_code)]
pub fn soon() -> Instant {
    Instant::now() + Duration::from_secs(3)
}
