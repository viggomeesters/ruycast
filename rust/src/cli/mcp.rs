//! `ruycast mcp`: the Model Context Protocol over standard input and output.
//!
//! Revision 2026-07-28 describes itself in every request; the revisions before
//! it open with `initialize`. Both are answered, each request on its own terms.
//! This process decides nothing: the app says which commands are allowed, asks
//! on screen when needed and runs them. See docs/OUTSIDE.md.
use rustcast_core::{product_version, script_folder::Input};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::Mutex,
};

const CURRENT: &str = "2026-07-28";
/// Newest first; the first is offered to a client that asks for another one.
const WITH_HANDSHAKE: &[&str] = &["2025-11-25", "2025-06-18"];
const MESSAGE_BYTES: u64 = 1024 * 1024;
const TEXT_BYTES: usize = 65_536;
const RUNNING: usize = 8;
const SEARCH: &str = "ruycast_search";
const STATUS: &str = "ruycast_status";
const PARSE: i64 = -32700;
const INVALID: i64 = -32600;
const UNKNOWN_METHOD: i64 = -32601;
const PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;
const VERSION: i64 = -32022;

/// The running app. `opened` receives the connection, so a call can be ended.
pub trait App: Sync {
    fn ask(&self, request: Value, opened: &dyn Fn(UnixStream)) -> Result<Value, String>;
}
struct Refusal {
    code: i64,
    message: String,
    data: Value,
}
fn refuse(code: i64, message: impl Into<String>) -> Refusal {
    Refusal { code, message: message.into(), data: Value::Null }
}
/// A name every client accepts, made from an ID or argument name.
fn name(text: &str) -> String {
    let name: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(56).collect();
    if name.is_empty() { "_".into() } else { name }
}
/// Commands by tool name. An ID that had to be changed gets a suffix of its
/// own, so a name never belongs to two commands or moves to another one.
fn named(tools: &[Value]) -> Vec<(String, &Value)> {
    tools
        .iter()
        .map(|tool| {
            let id = tool["id"].as_str().unwrap_or_default();
            let own = name(id);
            let taken = own != id || own.starts_with("ruycast_");
            (if taken { format!("{own}_{}", &format!("{:x}", Sha256::digest(id))[..6]) } else { own }, tool)
        })
        .collect()
}
fn inputs(tool: &Value) -> Vec<(String, Input)> {
    let mut inputs: Vec<Input> = serde_json::from_value(tool["inputs"].clone()).unwrap_or_default();
    // A password is typed by the user; an assistant does not even hear of it.
    inputs.retain(|input| !input.secret);
    let mut keys: Vec<(String, Input)> = Vec::new();
    for (index, input) in inputs.into_iter().enumerate() {
        let key = name(&input.name);
        let taken = keys.iter().any(|(known, _)| *known == key);
        keys.push((if taken { format!("{key}_{index}") } else { key }, input));
    }
    keys
}
fn describe((name, tool): (String, &Value)) -> Value {
    let mut properties = Map::new();
    let mut required = vec![];
    for (key, input) in inputs(tool) {
        let mut property = json!({"type":"string","description":input.name});
        if !input.options.is_empty() {
            property["enum"] = json!(input.options);
        }
        if let Some(default) = &input.default {
            property["default"] = json!(default);
        }
        if input.required() {
            required.push(key.clone());
        }
        properties.insert(key, property);
    }
    let mut schema = json!({"type":"object","properties":properties,"additionalProperties":false});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    let title = tool["title"].as_str().unwrap_or_default();
    let about = tool["subtitle"].as_str().filter(|text| !text.is_empty());
    let mut description = about.map_or_else(|| title.to_owned(), |about| format!("{title}. {about}"));
    description += &format!(" (Ruycast {}", tool["kind"].as_str().unwrap_or("command"));
    description += if tool["asks"] == true { "; the person at the Mac is asked first)" } else { ")" };
    json!({"name":name,"title":title,"description":description,"inputSchema":schema})
}
fn read_tools() -> [Value; 2] {
    let hints = json!({"readOnlyHint":true,"openWorldHint":false});
    [
        json!({"name":SEARCH,"title":"Search Ruycast","description":"Find Ruycast commands by name. Returns IDs, titles and kinds only.","annotations":hints,
            "inputSchema":{"type":"object","properties":{"query":{"type":"string","description":"Words to find"}},"required":["query"],"additionalProperties":false}}),
        json!({"name":STATUS,"title":"Ruycast status","description":"Version and health of the running Ruycast app.","annotations":hints,
            "inputSchema":{"type":"object","additionalProperties":false}}),
    ]
}
fn shorten(mut text: String) -> String {
    if text.len() > TEXT_BYTES {
        let end = (0..=TEXT_BYTES).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
        text.truncate(end);
        text += "\n[Output shortened]";
    }
    text
}
/// Only text the command itself produced, never the rest of the app's reply.
fn output(reply: &Value) -> Value {
    let find = |key: &str| reply["result"][key].as_str().or(reply[key].as_str()).filter(|text| !text.is_empty()).map(str::to_owned);
    let failed = reply["ok"] != true;
    let mut parts = vec![];
    if failed {
        parts.push(reply["error"].as_str().unwrap_or("The command failed.").to_owned());
        parts.extend(find("stderr").map(shorten));
        if reply["actionCompleted"] == true {
            parts.push("It may have been carried out. Check before you run it again.".into());
        }
    }
    // An envelope for the launcher holds its text in `detail` or `choices`.
    let choices = || reply["choices"]["items"].as_array().map(|items| {
        items.iter().filter_map(|item| item["title"].as_str()).collect::<Vec<_>>().join("\n")
    });
    parts.extend(find("detail").or_else(|| find("stdout")).or_else(choices));
    if parts.is_empty() {
        parts.push("Done.".into());
    }
    parts.extend(find("durabilityWarning"));
    said(parts.join("\n"), failed)
}
fn said(text: String, failed: bool) -> Value {
    json!({"content":[{"type":"text","text":shorten(text)}],"isError":failed})
}
fn allowed(app: &impl App, opened: &dyn Fn(UnixStream)) -> Result<(Vec<Value>, bool), String> {
    let mut reply = app.ask(json!({"op":"mcp.tools"}), opened)?;
    if reply["ok"] != true {
        return Err(reply["error"].as_str().unwrap_or("Ruycast did not answer.").into());
    }
    let Value::Array(tools) = reply["result"]["tools"].take() else { return Err("Ruycast is too old for this command.".into()) };
    Ok((tools, reply["result"]["readTools"] == true))
}
fn call(app: &impl App, params: &Value, opened: &dyn Fn(UnixStream)) -> Result<Value, Refusal> {
    let wanted = params["name"].as_str().ok_or_else(|| refuse(PARAMS, "Name a tool."))?;
    let given = match &params["arguments"] {
        Value::Null => Map::new(),
        Value::Object(given) => given.clone(),
        _ => return Err(refuse(PARAMS, "arguments must be an object.")),
    };
    let (tools, reads) = match allowed(app, opened) {
        Ok(known) => known,
        Err(error) => return Ok(said(error, true)),
    };
    let request = match wanted {
        SEARCH if reads => match (given.len(), given.get("query").and_then(Value::as_str)) {
            (1, Some(query)) => json!({"op":"mcp.search","query":query}),
            _ => return Ok(said("Give query as text.".into(), true)),
        },
        STATUS if reads && given.is_empty() => json!({"op":"mcp.status"}),
        _ => {
            let tools = named(&tools);
            let (_, tool) = tools.iter().find(|(name, _)| name == wanted).ok_or_else(|| refuse(PARAMS, format!("Unknown tool: {wanted}")))?;
            let known = inputs(tool);
            let mut values = Map::new();
            for (key, value) in given {
                let Some((_, input)) = known.iter().find(|(known, _)| *known == key) else {
                    return Ok(said(format!("Unknown argument: {key}."), true));
                };
                if !value.is_string() {
                    return Ok(said(format!("{key} must be text."), true));
                }
                values.insert(input.name.clone(), value);
            }
            json!({"op":"mcp.call","id":tool["id"],"values":values})
        }
    };
    let listing = [SEARCH, STATUS].contains(&wanted) && request["op"] != "mcp.call";
    Ok(match app.ask(request, opened) {
        Ok(reply) if listing && reply["ok"] == true => said(reply["result"].to_string(), false),
        Ok(reply) => output(&reply),
        Err(error) => said(error, true),
    })
}
fn server() -> Value {
    json!({"name":"ruycast","title":"Ruycast","version":product_version::CURRENT})
}
const INSTRUCTIONS: &str = "Runs the Ruycast commands its user allowed on this Mac. A call may wait for the user to answer a question on screen.";
/// `None` for a revision with a handshake; those requests carry no version.
fn revision(params: &Value) -> Result<Option<()>, Refusal> {
    let meta = &params["_meta"];
    let version = &meta["io.modelcontextprotocol/protocolVersion"];
    if version.is_null() {
        return Ok(None);
    }
    if version != CURRENT {
        let data = json!({"supported":[CURRENT, WITH_HANDSHAKE[0], WITH_HANDSHAKE[1]],"requested":version});
        return Err(Refusal { code: VERSION, message: "Unsupported protocol version".into(), data });
    }
    if !meta["io.modelcontextprotocol/clientCapabilities"].is_object() {
        return Err(refuse(PARAMS, "The request has no client capabilities."));
    }
    Ok(Some(()))
}
fn answer(app: &impl App, method: &str, params: &Value, opened: &dyn Fn(UnixStream)) -> Result<Value, Refusal> {
    let modern = revision(params)?.is_some();
    let mut result = match method {
        "server/discover" if modern => {
            json!({"supportedVersions":[CURRENT],"capabilities":{"tools":{}},"instructions":INSTRUCTIONS})
        }
        "server/discover" => return Err(refuse(PARAMS, "The request has no protocol version.")),
        "initialize" if !modern => {
            let version = WITH_HANDSHAKE.iter().find(|known| params["protocolVersion"] == **known).unwrap_or(&WITH_HANDSHAKE[0]);
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":server(),"instructions":INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => {
            let (tools, reads) = allowed(app, opened).map_err(|error| refuse(INTERNAL, error))?;
            let mut listed: Vec<Value> = if reads { read_tools().into() } else { vec![] };
            listed.extend(named(&tools).into_iter().map(describe));
            json!({"tools":listed})
        }
        "tools/call" => call(app, params, opened)?,
        _ => return Err(refuse(UNKNOWN_METHOD, format!("Unknown method: {method}"))),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":server()});
        if method != "tools/call" {
            // The user changes what is allowed at any moment.
            result["ttlMs"] = json!(0);
            result["cacheScope"] = json!("private");
        }
    }
    Ok(result)
}
#[derive(Default)]
struct Call {
    cancelled: bool,
    /// Runs a command, which must not go on for a client that is gone.
    runs: bool,
    stream: Option<UnixStream>,
}
impl Call {
    fn end(&mut self) {
        self.cancelled = true;
        if let Some(stream) = &self.stream {
            // The app ends a command whose caller is gone.
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// Serves until the input ends. Calls run beside each other, so a ping or a
/// cancellation is answered while a command waits.
pub fn serve(mut input: impl BufRead, output: impl Write + Send, app: &impl App) {
    let output = Mutex::new(output);
    let calls: Mutex<HashMap<String, Call>> = Mutex::default();
    let send = |message: Value| {
        let mut output = lock(&output);
        let _ = writeln!(output, "{message}").and_then(|()| output.flush());
    };
    let failure = |id: Value, refusal: Refusal| {
        let mut message = json!({"jsonrpc":"2.0","error":{"code":refusal.code,"message":refusal.message}});
        if !id.is_null() {
            message["id"] = id;
        }
        if !refusal.data.is_null() {
            message["error"]["data"] = refusal.data;
        }
        send(message);
    };
    std::thread::scope(|scope| {
        loop {
            let mut line = Vec::new();
            match (&mut input).take(MESSAGE_BYTES + 1).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if line.len() as u64 > MESSAGE_BYTES {
                // The rest of this message cannot be told from a next one.
                failure(Value::Null, refuse(PARSE, "The message is larger than 1 MiB."));
                break;
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                failure(Value::Null, refuse(PARSE, "The message is not JSON."));
                continue;
            };
            let id = message["id"].clone();
            let known_id = id.is_string() || id.is_i64() || id.is_u64();
            let Some(method) = message["method"].as_str().filter(|_| message["jsonrpc"] == "2.0" && (known_id || message.get("id").is_none())) else {
                failure(if known_id { id } else { Value::Null }, refuse(INVALID, "This is not a JSON-RPC 2.0 request."));
                continue;
            };
            if !known_id {
                if method == "notifications/cancelled" {
                    if let Some(call) = lock(&calls).get_mut(&message["params"]["requestId"].to_string()) {
                        call.end();
                    }
                }
                continue;
            }
            let key = id.to_string();
            {
                let mut calls = lock(&calls);
                if calls.contains_key(&key) || calls.len() >= RUNNING {
                    drop(calls);
                    failure(id, refuse(INVALID, "This request ID is in use, or too many requests are open."));
                    continue;
                }
                calls.insert(key.clone(), Call { runs: method == "tools/call", ..Call::default() });
            }
            let (method, params) = (method.to_owned(), message["params"].clone());
            let (calls, send, failure) = (&calls, &send, &failure);
            scope.spawn(move || {
                let opened = |stream: UnixStream| {
                    if let Some(call) = lock(calls).get_mut(&key) {
                        call.stream = Some(stream);
                        if call.cancelled {
                            call.end();
                        }
                    }
                };
                let reply = answer(app, &method, &params, &opened);
                let cancelled = lock(calls).remove(&key).is_none_or(|call| call.cancelled);
                match reply {
                    _ if cancelled => {}
                    Ok(result) => send(json!({"jsonrpc":"2.0","id":id,"result":result})),
                    Err(refusal) => failure(id, refusal),
                }
            });
        }
        lock(&calls).values_mut().filter(|call| call.runs).for_each(Call::end);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    /// `scripts/greet.sh` with its suffix.
    const GREET: &str = "scripts_greet_sh_17fdd4";
    struct Fake {
        reads: bool,
        asked: Mutex<Vec<Value>>,
    }
    impl App for Fake {
        fn ask(&self, request: Value, opened: &dyn Fn(UnixStream)) -> Result<Value, String> {
            lock(&self.asked).push(request.clone());
            Ok(match request["op"].as_str().unwrap() {
                "mcp.tools" => json!({"ok":true,"result":{"readTools":self.reads,"tools":[
                    {"id":"scripts/greet.sh","title":"Greet","subtitle":"Says hello","kind":"script","inputs":[
                        {"name":"Full name","optional":false},{"name":"Tone","options":["warm","short"],"optional":false,"default":"warm"}]},
                    {"id":"a.b","title":"One","kind":"url","inputs":[],"asks":true},{"id":"a/b","title":"Two","kind":"app","inputs":[]}]}}),
                "mcp.status" => json!({"ok":true,"result":{"version":"1"}}),
                "mcp.call" if request["values"]["Full name"] == "wait" => {
                    let (ours, theirs) = UnixStream::pair().unwrap();
                    opened(ours.try_clone().unwrap());
                    let _keep = theirs;
                    let mut byte = [0];
                    let _ = (&ours).read(&mut byte);
                    return Err("ended".into());
                }
                "mcp.call" if request["values"]["Full name"] == "fail" => json!({"ok":false,"error":"Exited with 1.","stderr":"why"}),
                "mcp.call" if request["values"]["Full name"] == "half" => json!({"ok":false,"error":"Copied, but not kept.","actionCompleted":true}),
                "mcp.call" if request["values"]["Full name"] == "later" => json!({"ok":true,"result":{"state":"copied"},"durabilityWarning":"Still waits."}),
                "mcp.call" if request["values"]["Full name"] == "long" => json!({"ok":true,"result":{"stdout":"é".repeat(60_000)}}),
                "mcp.call" if request["id"] == "a.b" => json!({"ok":true,"result":{"command":{"target":"private"}}}),
                "mcp.call" => json!({"ok":true,"result":{"stdout":"Hello\n","stderr":"noise","exitCode":0}}),
                other => panic!("{other}"),
            })
        }
    }
    fn fake(reads: bool) -> Fake {
        Fake { reads, asked: Mutex::default() }
    }
    /// A client that keeps its side open until the replies it expects are in.
    #[derive(Clone, Default)]
    struct Pipe(std::sync::Arc<(Mutex<Vec<u8>>, std::sync::Condvar)>);
    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            lock(&self.0 .0).extend_from_slice(bytes);
            self.0 .1.notify_all();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    struct Until(Pipe, usize);
    impl Read for Until {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            let few = |bytes: &mut Vec<u8>| bytes.iter().filter(|byte| **byte == b'\n').count() < self.1;
            let limit = std::time::Duration::from_secs(10);
            drop(self.0 .0 .1.wait_timeout_while(lock(&self.0 .0 .0), limit, few).unwrap());
            Ok(0)
        }
    }
    /// One scripted client session; replies by request ID.
    fn session(app: &Fake, lines: &[String], replies: usize) -> (HashMap<String, Value>, Vec<Value>) {
        let pipe = Pipe::default();
        let input = Cursor::new(lines.join("\n") + "\n").chain(Until(pipe.clone(), replies));
        serve(BufReader::new(input), pipe.clone(), app);
        let out = lock(&pipe.0 .0).clone();
        let (mut by_id, mut loose) = (HashMap::new(), vec![]);
        for line in String::from_utf8(out).unwrap().lines() {
            let message: Value = serde_json::from_str(line).unwrap();
            assert_eq!(message["jsonrpc"], "2.0");
            match message.get("id") {
                Some(id) => assert!(by_id.insert(id.to_string(), message).is_none()),
                None => loose.push(message),
            }
        }
        (by_id, loose)
    }
    fn legacy(id: u64, method: &str, params: Value) -> String {
        json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
    }
    fn modern(id: u64, method: &str, mut params: Value) -> String {
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":CURRENT,"io.modelcontextprotocol/clientCapabilities":{}});
        legacy(id, method, params)
    }
    /// Each request in a session of its own, because calls run side by side.
    fn one(app: &Fake, line: String) -> Value {
        session(app, &[line], 1).0.into_values().next().unwrap()
    }
    #[test]
    fn a_client_with_a_handshake_lists_and_calls_what_is_allowed() {
        let app = fake(false);
        let opened = one(&app, legacy(1, "initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}})));
        assert_eq!(opened["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(opened["result"]["capabilities"], json!({"tools":{}}));
        assert_eq!(one(&app, legacy(1, "initialize", json!({"protocolVersion":"1999-01-01"})))["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(one(&app, legacy(2, "ping", json!({})))["result"], json!({}));
        assert!(lock(&app.asked).is_empty());
        let tools = one(&app, legacy(3, "tools/list", json!({})))["result"]["tools"].clone();
        let names: Vec<_> = tools.as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
        assert_eq!(names[0], GREET);
        assert!(names[1] != names[2] && names[1].starts_with("a_b_") && names[2].starts_with("a_b_"));
        assert_eq!(tools[0]["inputSchema"], json!({"type":"object","additionalProperties":false,"required":["Full_name"],"properties":{
            "Full_name":{"type":"string","description":"Full name"},
            "Tone":{"type":"string","description":"Tone","enum":["warm","short"],"default":"warm"}}}));
        assert!(tools[1]["description"].as_str().unwrap().contains("asked first"));
        let reply = one(&app, legacy(4, "tools/call", json!({"name":GREET,"arguments":{"Full_name":"A"}})));
        assert_eq!(reply["result"], json!({"content":[{"type":"text","text":"Hello\n"}],"isError":false}));
        assert_eq!(lock(&app.asked).last().unwrap(), &json!({"op":"mcp.call","id":"scripts/greet.sh","values":{"Full name":"A"}}));
        let quiet = one(&app, legacy(5, "tools/call", json!({"name":names[1]})));
        assert_eq!(quiet["result"]["content"][0]["text"], "Done.", "the app's reply itself is never passed on");
    }
    #[test]
    fn the_current_revision_describes_each_request_and_result() {
        let app = fake(true);
        let found = one(&app, modern(1, "server/discover", json!({})))["result"].clone();
        assert_eq!((found["resultType"].as_str(), &found["supportedVersions"]), (Some("complete"), &json!([CURRENT])));
        assert_eq!(found["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "ruycast");
        let tools = one(&app, modern(2, "tools/list", json!({})))["result"].clone();
        assert_eq!((tools["tools"][0]["name"].as_str(), tools["cacheScope"].as_str()), (Some(SEARCH), Some("private")));
        let status = one(&app, modern(3, "tools/call", json!({"name":STATUS})));
        assert_eq!(status["result"]["content"][0]["text"], r#"{"version":"1"}"#);
        let other = legacy(4, "tools/list", json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}));
        assert_eq!(one(&app, other)["error"]["code"], VERSION);
        let bare = legacy(5, "tools/list", json!({"_meta":{"io.modelcontextprotocol/protocolVersion":CURRENT}}));
        assert_eq!(one(&app, bare)["error"]["code"], PARAMS);
        assert_eq!(one(&app, legacy(6, "server/discover", json!({})))["error"]["code"], PARAMS);
    }
    #[test]
    fn what_is_not_allowed_or_malformed_never_reaches_a_command() {
        let app = fake(false);
        for (name, arguments) in [(SEARCH, json!({"query":"a"})), ("scripts/greet.sh", json!({})), ("other", json!({}))] {
            assert_eq!(one(&app, legacy(1, "tools/call", json!({"name":name,"arguments":arguments})))["error"]["code"], PARAMS, "{name}");
        }
        for arguments in [json!({"Full name":"a"}), json!({"Full_name":1})] {
            assert_eq!(one(&app, legacy(1, "tools/call", json!({"name":GREET,"arguments":arguments})))["result"]["isError"], true);
        }
        assert_eq!(one(&app, legacy(1, "resources/list", json!({})))["error"]["code"], UNKNOWN_METHOD);
        assert!(lock(&app.asked).iter().all(|request| request["op"] == "mcp.tools"));
        let (_, loose) = session(&app, &["{".into(), "[]".into(), r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#.into(), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into()], 3);
        assert_eq!(loose.iter().map(|m| m["error"]["code"].as_i64().unwrap()).collect::<Vec<_>>(), [PARSE, INVALID, INVALID]);
        let (_, loose) = session(&app, &["x".repeat(MESSAGE_BYTES as usize + 10)], 1);
        assert_eq!(loose.len(), 1);
    }
    #[test]
    fn failures_are_told_and_long_output_is_cut_at_a_letter() {
        let app = fake(false);
        let call = |name: &str| one(&app, legacy(1, "tools/call", json!({"name":GREET,"arguments":{"Full_name":name}})))["result"].clone();
        assert_eq!(call("fail"), json!({"content":[{"type":"text","text":"Exited with 1.\nwhy"}],"isError":true}));
        assert_eq!(call("half"), json!({"content":[{"type":"text","text":"Copied, but not kept.\nIt may have been carried out. Check before you run it again."}],"isError":true}));
        assert_eq!(call("later"), json!({"content":[{"type":"text","text":"Done.\nStill waits."}],"isError":false}));
        let long = call("long")["content"][0]["text"].as_str().unwrap().to_owned();
        assert!(long.len() < TEXT_BYTES + 40 && long.ends_with("[Output shortened]"));
    }
    #[test]
    fn a_waiting_call_can_be_cancelled_and_ends_with_the_client() {
        let app = fake(false);
        let wait = |id| legacy(id, "tools/call", json!({"name":GREET,"arguments":{"Full_name":"wait"}}));
        let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}).to_string();
        let (replies, _) = session(&app, &[wait(1), legacy(2, "ping", json!({})), cancel, wait(3)], 1);
        assert_eq!(replies.len(), 1, "no reply follows a cancelled call");
        assert!(replies.contains_key("2"));
    }
}
