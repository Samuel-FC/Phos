//! Text from outside (FB-38): a text element can show what a URL returns,
//! or what another system pushes with `text.feed`. Fetching happens in the
//! app; picking the value out of the answer is here, so it is testable.

/// The text in a URL's answer: the whole body (trimmed) when `path` is
/// empty, else the value at `path` in its JSON, e.g. `number`, `data.count`
/// or `items.0.name` (a number picks an array entry).
pub fn pick(body: &str, path: &str) -> Result<String, String> {
    let path = path.trim();
    if path.is_empty() {
        return Ok(body.trim().to_owned());
    }
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("not JSON: {e}"))?;
    let mut at = &json;
    for step in path.split('.').filter(|s| !s.is_empty()) {
        let next = match at {
            serde_json::Value::Array(list) => step.parse::<usize>().ok().and_then(|i| list.get(i)),
            serde_json::Value::Object(map) => map.get(step),
            _ => None,
        };
        at = next.ok_or_else(|| format!("no \"{step}\" in the answer"))?;
    }
    Ok(match at {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn values_are_picked_from_json_or_plain_text() {
        assert_eq!(pick("  12\n", ""), Ok("12".into()));
        assert_eq!(pick(r#"{"number": 12}"#, "number"), Ok("12".into()));
        assert_eq!(
            pick(
                r#"{"data": {"calls": [{"name": "Noa"}, {"name": "Sem"}]}}"#,
                "data.calls.1.name"
            ),
            Ok("Sem".into())
        );
        assert_eq!(pick(r#"{"text": null}"#, "text"), Ok(String::new()));
        assert_eq!(pick(r#"{"ok": true}"#, "ok"), Ok("true".into()));
        assert!(pick(r#"{"number": 12}"#, "count").is_err());
        assert!(pick("12", "number").is_err(), "not JSON");
    }
}
