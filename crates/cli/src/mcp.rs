//! `kaeru mcp`: what a program with an AI in it starts to talk to Kaeru, in the Model Context Protocol.
//!
//! It speaks over its own input and output and opens no port. It understands the protocol of 2026-07-28, in which every
//! message stands for itself, and the older ones, which begin with a greeting. It decides nothing: the service knows which
//! folders an agent may see, and what needs a yes.

use link::{Client, Home};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;

const NOW: &str = "2026-07-28";
const OLDER: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Longer is no message.
const LONGEST: u64 = 4 << 20;
/// So long a tool waits for the user before it says that it still waits. Many programs give up after a minute.
const WAIT: Duration = Duration::from_secs(45);
const TOOLS: &str = include_str!("mcp_tools.json");
const ABOUT: &str = "Kaeru copies large files so that nothing is lost, makes backups and checks files on this computer. Begin with overview. \
You see only the folders that the user chose. Whatever changes something is a request: the user reads it in Kaeru's window and says yes or no there. \
Tell them that it waits. If they say no, do not ask again without talking to them. Nothing here deletes files or shows what is in them.";

/// Where to call what, and who is at the other end.
struct Desk {
    home: Home,
    out: Mutex<Box<dyn Write + Send>>,
    /// What the other side calls itself, from its greeting. The newer protocol says it with every question.
    greeted: Mutex<Option<String>>,
}

impl Desk {
    fn say(&self, message: &Value) {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        // Nobody listens any more: the end of the input comes too.
        let _ = writeln!(out, "{message}").and_then(|()| out.flush());
    }
}

fn tools() -> Vec<Value> {
    let all: Vec<Value> = serde_json::from_str(TOOLS).unwrap_or_default();
    let here = |mut tool: Value| {
        let only = tool.as_object_mut().and_then(|t| t.remove("windows"));
        (only.is_none() || cfg!(windows)).then_some(tool)
    };
    all.into_iter().filter_map(here).collect()
}

fn failure(code: i64, message: &str) -> Value {
    json!({ "code": code, "message": message })
}

/// How a question has to be answered.
#[derive(Debug, PartialEq)]
struct Way {
    modern: bool,
    agent: String,
}

/// Which protocol this question speaks. An error: none that is known here.
fn way(params: &Value, greeted: Option<&String>) -> Result<Way, Value> {
    let meta = |name: &str| params["_meta"].get(format!("io.modelcontextprotocol/{name}"));
    let Some(version) = meta("protocolVersion") else {
        return match greeted {
            Some(agent) => Ok(Way { modern: false, agent: agent.clone() }),
            None => Err(failure(-32602, "Say the protocol version in _meta, or begin with initialize.")),
        };
    };
    if version != NOW {
        let supported: Vec<&str> = [NOW].into_iter().chain(OLDER).collect();
        let mut no = failure(-32022, "Unsupported protocol version");
        no["data"] = json!({ "supported": supported, "requested": version });
        return Err(no);
    }
    if !meta("clientCapabilities").is_some_and(Value::is_object) {
        return Err(failure(-32602, "_meta needs io.modelcontextprotocol/clientCapabilities."));
    }
    let agent = meta("clientInfo").and_then(|c| c["name"].as_str()).or(greeted.map(String::as_str));
    Ok(Way { modern: true, agent: agent.unwrap_or_default().into() })
}

fn myself() -> Value {
    json!({ "name": "kaeru", "title": "Kaeru", "version": engine::VERSION })
}

/// The newer protocol wants to know a little more with every answer.
fn finished(mut result: Value, modern: bool, lasts: bool) -> Value {
    if modern && let Some(result) = result.as_object_mut() {
        result.insert("resultType".into(), "complete".into());
        result.insert("_meta".into(), json!({ "io.modelcontextprotocol/serverInfo": myself() }));
        if lasts {
            result.insert("ttlMs".into(), 3_600_000.into());
            result.insert("cacheScope".into(), "public".into());
        }
    }
    result
}

/// The user's wishes and what came of them, as an agent reads it.
fn told(said: &Value) -> Value {
    let (value, bad) = if said["ok"] != true {
        (json!({ "error": said["code"], "why": said["why"], "can_be_tried_again_later": said["later"] }), true)
    } else if let Some(id) = said["waits"].as_i64() {
        let next = format!(
            "The user has not answered yet. Tell them to look at Kaeru's window, then call request_status with {id}."
        );
        (json!({ "waits_for_the_user": true, "request": id, "what": said["title"], "next": next }), false)
    } else {
        // An object, because the older protocols allow nothing else here.
        (if said["value"].is_object() { said["value"].clone() } else { json!({ "result": said["value"] }) }, false)
    };
    json!({ "content": [{ "type": "text", "text": value.to_string() }], "structuredContent": value, "isError": bad })
}

/// Opens the window's program beside the clock, so that there is somebody who can ask the user.
#[cfg(windows)]
fn wake_the_window() {
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.parent()?.join("Kaeru.exe")));
    if let Some(program) = beside.filter(|p| p.is_file()) {
        let nothing = std::process::Stdio::null;
        // A second one sees that the first is there and ends.
        let _ = std::process::Command::new(program)
            .arg("--background")
            .stdin(nothing())
            .stdout(nothing())
            .stderr(nothing())
            .spawn();
    }
}

#[cfg(not(windows))]
fn wake_the_window() {}

/// A request that is given back if nobody waits for its answer any more.
struct Open {
    desk: Arc<Desk>,
    id: Option<i64>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let desk = self.desk.clone();
            tokio::spawn(async move {
                if let Ok((client, _)) = Client::connect(&desk.home).await {
                    let _ = client.call("agents_withdraw", json!({ "id": id })).await;
                }
            });
        }
    }
}

/// Calls a tool. Its request to the user is waited for as long as the other side has patience.
async fn call(
    desk: &Arc<Desk>,
    agent: &str,
    name: &str,
    mut args: Value,
    token: Option<Value>,
) -> Result<Value, String> {
    let (client, _events) = Client::connect_or_start(&desk.home, engine::VERSION).await?;
    let key = args.as_object_mut().and_then(|a| a.remove("key"));
    let again = name == "request_status";
    let mut said = if again {
        let Some(id) = args["request"].as_i64() else {
            return Ok(
                json!({ "ok": false, "code": "wrong_arguments", "why": "\"request\" is a number.", "later": false }),
            );
        };
        client.call("agents_request", json!({ "id": id })).await?
    } else {
        client.call("agents_call", json!({ "agent": agent, "tool": name, "args": args, "key": key })).await?
    };
    let Some(id) = said["waits"].as_i64() else { return Ok(said) };
    if !again {
        wake_the_window();
    }
    // Whoever cancels while it waits takes the request back. What was only looked at again stays.
    let mut open = Open { desk: desk.clone(), id: (!again).then_some(id) };
    let (began, mut steps) = (Instant::now(), 0);
    while said["waits"].is_i64() && began.elapsed() < WAIT {
        if let Some(token) = &token
            && began.elapsed().as_secs() >= steps * 5
        {
            steps += 1;
            let params = json!({ "progressToken": token, "progress": steps, "message": "Waits for your yes in Kaeru's window." });
            desk.say(&json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": params }));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        said = client.call("agents_request", json!({ "id": id })).await?;
    }
    open.id = None;
    Ok(said)
}

async fn answer(desk: &Arc<Desk>, method: &str, params: Value) -> Result<Value, Value> {
    if method == "initialize" {
        let wanted = params["protocolVersion"].as_str().unwrap_or_default();
        let version = OLDER.into_iter().find(|v| *v == wanted).unwrap_or(OLDER[0]);
        let agent = params["clientInfo"]["name"].as_str().unwrap_or_default();
        *desk.greeted.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.into());
        return Ok(
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": myself(), "instructions": ABOUT }),
        );
    }
    let greeted = desk.greeted.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if method == "ping" && params["_meta"].get("io.modelcontextprotocol/protocolVersion").is_none() {
        return Ok(json!({}));
    }
    let way = way(&params, greeted.as_ref())?;
    match method {
        "server/discover" => {
            let versions: Vec<&str> = [NOW].into_iter().chain(OLDER).collect();
            let result =
                json!({ "supportedVersions": versions, "capabilities": { "tools": {} }, "instructions": ABOUT });
            Ok(finished(result, true, true))
        }
        "tools/list" => Ok(finished(json!({ "tools": tools() }), way.modern, true)),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !tools().iter().any(|t| t["name"] == name) {
                return Err(failure(-32602, &format!("Unknown tool: {name}")));
            }
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(args) if args.is_object() => args.clone(),
                _ => return Err(failure(-32602, "arguments is an object.")),
            };
            let token = params["_meta"].get("progressToken").filter(|t| t.is_string() || t.is_i64()).cloned();
            let said = call(desk, &way.agent, name, args, token)
                .await
                .unwrap_or_else(|why| json!({ "ok": false, "code": "kaeru_is_not_there", "why": why, "later": true }));
            Ok(finished(told(&said), way.modern, false))
        }
        _ => Err(failure(-32601, &format!("Method not found: {method}"))),
    }
}

/// Every message is one line. What is longer than any message is read to its end and thrown away.
fn lines(tell: impl Fn(Result<Vec<u8>, ()>) -> bool) {
    let mut from = std::io::BufReader::new(std::io::stdin());
    loop {
        let mut line = Vec::new();
        match from.by_ref().take(LONGEST).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let whole = line.ends_with(b"\n") || (line.len() as u64) < LONGEST;
        if !whole {
            loop {
                let rest = match from.fill_buf() {
                    Ok([]) | Err(_) => return,
                    Ok(rest) => rest,
                };
                let end = rest.iter().position(|b| *b == b'\n');
                let used = end.map_or(rest.len(), |at| at + 1);
                from.consume(used);
                if end.is_some() {
                    break;
                }
            }
        }
        if !tell(if whole { Ok(line) } else { Err(()) }) {
            return;
        }
    }
}

pub async fn run() -> Result<(), String> {
    let home = Home::usual().map_err(|e| e.to_string())?;
    let (tell, hear) = unbounded_channel();
    std::thread::spawn(move || lines(|line| tell.send(line).is_ok()));
    let desk = Desk { home, out: Mutex::new(Box::new(std::io::stdout())), greeted: Mutex::default() };
    serve(Arc::new(desk), hear).await;
    Ok(())
}

async fn serve(desk: Arc<Desk>, mut hear: UnboundedReceiver<Result<Vec<u8>, ()>>) {
    let mut running: HashMap<String, JoinHandle<()>> = HashMap::new();
    while let Some(line) = hear.recv().await {
        let message = line.ok().map(|l| (l.trim_ascii().is_empty(), serde_json::from_slice::<Value>(&l)));
        let message = match message {
            Some((true, _)) => continue,
            Some((_, Ok(message))) => message,
            _ => {
                desk.say(&json!({ "jsonrpc": "2.0", "id": null, "error": failure(-32700, "This is no message.") }));
                continue;
            }
        };
        running.retain(|_, work| !work.is_finished());
        let params = message.get("params").cloned().unwrap_or(Value::Object(Map::new()));
        let id = message.get("id").filter(|id| id.is_string() || id.is_number()).cloned();
        let Some(method) = message["method"].as_str().map(String::from) else {
            // An answer to something is not expected here, and is not answered.
            if message.get("result").is_none() && message.get("error").is_none() {
                desk.say(&json!({ "jsonrpc": "2.0", "id": id, "error": failure(-32600, "This is no request.") }));
            }
            continue;
        };
        let Some(id) = id else {
            // Nothing is said about it afterwards.
            if method == "notifications/cancelled"
                && let Some(work) = running.remove(&params["requestId"].to_string())
            {
                work.abort();
            }
            continue;
        };
        let (desk, name) = (desk.clone(), id.to_string());
        if method == "initialize" {
            // What comes behind it may lean on it.
            let came = answer(&desk, &method, params).await;
            desk.say(&reply(&id, came));
            continue;
        }
        let work = tokio::spawn(async move {
            let came = answer(&desk, &method, params).await;
            desk.say(&reply(&id, came));
        });
        running.insert(name, work);
    }
    // Nobody is there any more. What still waits for the user is taken back.
    for work in running.values() {
        work.abort();
    }
    for (_, work) in running {
        let _ = work.await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
}

fn reply(id: &Value, came: Result<Value, Value>) -> Value {
    match came {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_says_what_it_needs() {
        let all = tools();
        assert!(all.len() >= 4);
        for tool in &all {
            let name = tool["name"].as_str().unwrap();
            assert!(name.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{name}");
            assert!(tool["description"].as_str().is_some_and(|d| d.len() > 40), "{name}");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
            assert!(tool["annotations"]["readOnlyHint"].is_boolean() && tool.get("windows").is_none(), "{name}");
            for needed in tool["inputSchema"]["required"].as_array().into_iter().flatten() {
                assert!(tool["inputSchema"]["properties"].get(needed.as_str().unwrap()).is_some(), "{name}: {needed}");
            }
        }
    }

    #[test]
    fn old_and_new_protocols() {
        let new = |version: &str| json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": version, "io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/clientInfo": { "name": "New" } } });
        assert_eq!(way(&new(NOW), None), Ok(Way { modern: true, agent: "New".into() }));
        let no = way(&new("1900-01-01"), None).unwrap_err();
        assert_eq!((&no["code"], &no["data"]["supported"][0]), (&json!(-32022), &json!(NOW)));
        assert_eq!(way(&json!({}), None).unwrap_err()["code"], -32602);
        assert_eq!(way(&json!({}), Some(&"Old".to_string())), Ok(Way { modern: false, agent: "Old".into() }));
        assert!(finished(json!({}), false, true).as_object().unwrap().is_empty());
        assert_eq!(finished(json!({}), true, true)["cacheScope"], "public");
    }

    #[test]
    fn what_an_agent_is_told() {
        let waits = told(&json!({ "ok": true, "waits": 4, "title": "Copy" }));
        assert_eq!((&waits["isError"], &waits["structuredContent"]["request"]), (&json!(false), &json!(4)));
        let no = told(&json!({ "ok": false, "code": "refused", "why": "No.", "later": false }));
        assert_eq!((&no["isError"], &no["structuredContent"]["error"]), (&json!(true), &json!("refused")));
        assert_eq!(told(&json!({ "ok": true, "value": [1] }))["structuredContent"], json!({ "result": [1] }));
    }
}
