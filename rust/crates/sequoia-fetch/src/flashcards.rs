use sequoia_core::cache::cached_call;
use sequoia_core::config::load_theme;
use serde_json::{json, Map, Value};
use std::time::Duration;

pub fn fetch_kandly_summary() -> Value {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(400))
        .build();
    if let Ok(resp) = agent
        .get("http://127.0.0.1:8765/api/desktop/summary?recent_limit=4")
        .set("Accept", "application/json")
        .call()
    {
        if resp.status() == 200 {
            if let Ok(Value::Object(mut obj)) = resp.into_json::<Value>() {
                obj.insert("online".to_string(), Value::Bool(true));
                return Value::Object(obj);
            }
        }
    }
    json!({"online": false})
}

fn fetch_flashcards_raw() -> Result<Map<String, Value>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(500))
        .build();
    let resp = agent
        .get("http://127.0.0.1:8765/api/desktop/flashcards?limit=5")
        .set("Accept", "application/json")
        .call()
        .map_err(|e| e.to_string())?;
    if resp.status() == 200 {
        let val: Value = resp.into_json().map_err(|e| e.to_string())?;
        if let Value::Object(mut obj) = val {
            obj.insert("online".to_string(), Value::Bool(true));
            return Ok(obj);
        }
    }
    Err("Kandly server returned unexpected response".to_string())
}

pub fn build_flashcards_payload(force: bool) -> Value {
    let data = cached_call("flashcards", 15.0, force, fetch_flashcards_raw).unwrap_or_else(|_| {
        let mut m = Map::new();
        m.insert("online".to_string(), Value::Bool(false));
        m
    });
    let mut out = Map::new();
    out.insert(
        "theme".to_string(),
        serde_json::to_value(load_theme()).unwrap_or_else(|_| json!({})),
    );
    for (k, v) in data {
        out.insert(k, v);
    }
    Value::Object(out)
}
