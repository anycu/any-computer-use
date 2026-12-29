//! What an agent writes to the bridge: each request gets one JSON-RPC answer under its own id, nothing
//! else gets any, however the bytes arrive. A message on the socket is read as what it says: no
//! field of another type or out of range is taken for something else.
#![no_main]
use anycu_protocol::{Reply, Request};
use libfuzzer_sys::fuzz_target;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

// The bridge is a program, not a library.
#[allow(dead_code)]
#[path = "../../crates/anycu-mcp/src/main.rs"]
mod bridge;

fn lines(bytes: &[u8]) -> impl Iterator<Item = Value> {
    bytes
        .split(|b| *b == b'\n')
        .filter_map(|l| serde_json::from_slice(l).ok())
}

fn agent(input: &[u8], piece: usize) {
    let answers: Vec<Value> = lines(&bridge::fuzzing::answer(input, piece)).collect();
    let cancelled = |id: &Value| {
        lines(input).any(|m| {
            m["method"] == "notifications/cancelled" && m.pointer("/params/requestId") == Some(id)
        })
    };
    // (An answer to a question of the bridge's is no request.)
    let response = |m: &Value| {
        m.get("method").is_none() && (m.get("result").is_some() || m.get("error").is_some())
    };
    let asked: Vec<Value> = lines(input)
        .filter(|m| !response(m))
        .filter_map(|m| Some((m.get("id")?.clone(), m["method"] == "tools/call")))
        .filter(|(id, call)| !(*call && cancelled(id)))
        .map(|(id, _)| id)
        .collect();
    let answered: Vec<&Value> = answers
        .iter()
        .filter(|a| a.get("id").is_some())
        .map(|a| &a["id"])
        .collect();
    // (A call cancelled before it came is still answered.)
    assert!(
        asked.iter().all(|id| answered.contains(&id)),
        "{asked:?} got {answers:?}"
    );
    let requests = lines(input).filter(|m| m.get("id").is_some()).count();
    assert!(
        answered.len() <= requests,
        "{requests} requests got {answers:?}"
    );
    for a in &answers {
        assert!(
            a["jsonrpc"] == "2.0" && a.get("result").is_some() != a.get("error").is_some(),
            "{a}"
        );
    }
}

/// What was read says the same as the line, field by field.
fn socket<T: DeserializeOwned + Serialize>(line: &str) {
    let (Ok(read), Ok(said)) = (
        serde_json::from_str::<T>(line),
        serde_json::from_str::<Value>(line),
    ) else {
        return;
    };
    let said = said
        .as_object()
        .unwrap_or_else(|| panic!("no object, and read: {line}"));
    for (k, v) in serde_json::to_value(read).unwrap().as_object().unwrap() {
        assert!(
            said.get(k).is_none_or(|s| s == v),
            "{k} of {line} was read as {v}"
        );
    }
}

fuzz_target!(init: {
    // No socket there: a call ends at once, and AnyCU is never started.
    unsafe { std::env::set_var("ANYCU_SOCKET", "/nonexistent/anycu-fuzz.sock") };
}, |input: &str| {
    agent(input.as_bytes(), 1 + input.len() % 7);
    for line in input.lines() {
        socket::<Request>(line);
        socket::<Reply>(line);
        bridge::fuzzing::handed_over(line.as_bytes());
    }
    assert_ne!(bridge::fuzzing::handed_over(input.as_bytes()), Some(false), "{input:?}");
    // A tool's number is the number that was sent.
    if let Ok(args) = serde_json::from_str::<Value>(input)
        && let Some(n) = anycu_runtime::fuzzing::number(&args, "element_index")
    {
        let said = &args["element_index"];
        assert!(
            said.as_f64() == Some(n.into()) || said.as_str().is_some_and(|s| s.trim().parse() == Ok(n)),
            "{said} is taken for {n}"
        );
    }
});
