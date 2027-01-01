//! Starts `pairbase mcp` as an AI tool would, without the app.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

use serde_json::{Value, json};

#[test]
fn introduces_itself_and_stops_with_the_ai_tool() {
    let dir = tempfile::tempdir().unwrap();
    let mut relay = Command::new(env!("CARGO_BIN_EXE_pairbase-app"))
        .args(["mcp", "codex"])
        .env("PAIRBASE_DIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = relay.stdin.take().unwrap();
    let mut from = BufReader::new(relay.stdout.take().unwrap()).lines();
    let mut say = |message: Value| writeln!(to, "{message}").unwrap();
    let mut hear = || -> Value { serde_json::from_str(&from.next().unwrap().unwrap()).unwrap() };

    say(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}}));
    let hello = hear();
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(hello["result"]["serverInfo"]["name"], "pairbase");
    say(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    say(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let tools = hear()["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 9);
    assert!(
        !names.iter().any(|n| n.contains("approve") || n.contains("apply") || n.contains("undo")),
        "{names:?}"
    );
    // Only those that write are marked as such, so AI tools can ask first.
    for tool in &tools {
        let writes = tool["name"].as_str().unwrap().starts_with("suggest_");
        assert_eq!(tool["annotations"]["readOnlyHint"], !writes, "{tool}");
        assert_eq!(tool["inputSchema"]["type"], "object");
    }
    say(
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ai_approve", "arguments": {}}}),
    );
    assert_eq!(hear()["result"]["isError"], true);
    drop(to);
    assert!(relay.wait().unwrap().success());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "the app wasn't needed");
}
