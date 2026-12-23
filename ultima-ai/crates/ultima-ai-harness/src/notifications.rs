//! Local `notifications_summary` tool ("What did I miss?") reading `org.ultima.Hub.GetSnapshot`.

use serde_json::{json, Value};

pub const HUB_BUS_NAME: &str = "org.ultima.Hub";
pub const HUB_OBJECT_PATH: &str = "/org/ultima/Hub";
pub const HUB_INTERFACE: &str = "org.ultima.Hub";

/// Filter and summarize a raw `HubSnapshot` JSON payload returned by `org.ultima.Hub.GetSnapshot`.
pub fn summarize_hub_snapshot_json(
    snapshot_json: &str,
    filter: &str,
    limit: usize,
) -> Result<(String, String), String> {
    let val: Value = serde_json::from_str(snapshot_json)
        .map_err(|e| format!("Invalid org.ultima.Hub snapshot JSON: {e}"))?;
    let limit = limit.clamp(1, 30);
    let filter_low = filter.trim().to_ascii_lowercase();

    let dnd = val.get("dnd_enabled").and_then(Value::as_bool).unwrap_or(false);
    let counts = val.get("counts").cloned().unwrap_or_else(|| json!({}));
    let future = val.get("future").and_then(Value::as_array).cloned().unwrap_or_default();
    let now_today = val
        .get("now_today")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let earlier = val
        .get("earlier")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let matches_class = |item: &Value, expected: &str| -> bool {
        item.get("class")
            .and_then(Value::as_str)
            .is_some_and(|c| c.eq_ignore_ascii_case(expected))
    };

    let mut selected: Vec<Value> = match filter_low.as_str() {
        "now" => now_today,
        "earlier" => earlier,
        "messages" => now_today
            .into_iter()
            .chain(earlier)
            .filter(|i| matches_class(i, "Action"))
            .collect(),
        "alerts" => now_today
            .into_iter()
            .chain(earlier)
            .filter(|i| matches_class(i, "Live") || matches_class(i, "Passive"))
            .collect(),
        "system" => now_today
            .into_iter()
            .chain(earlier)
            .filter(|i| matches_class(i, "System"))
            .collect(),
        _ => now_today.into_iter().chain(earlier).collect(),
    };
    selected.truncate(limit);

    let compact_items: Vec<Value> = selected
        .iter()
        .map(|i| {
            json!({
                "id": i.get("id"),
                "app": i.get("app_name"),
                "summary": i.get("summary"),
                "body": i.get("body"),
                "class": i.get("class"),
                "urgency": i.get("urgency_score"),
            })
        })
        .collect();

    let trace = format!(
        "Read {} recent notification(s) from The Hub (filter={})",
        compact_items.len(),
        if filter_low.is_empty() { "all" } else { &filter_low }
    );
    let obs = json!({
        "ok": true,
        "dnd_enabled": dnd,
        "counts": counts,
        "upcoming_future_events": future.into_iter().take(5).collect::<Vec<_>>(),
        "notifications": compact_items,
    })
    .to_string();
    Ok((trace, obs))
}

/// Query `org.ultima.Hub.GetSnapshot()` over the session D-Bus.
pub async fn execute_notifications_summary(
    filter: &str,
    limit: usize,
) -> Result<(String, String), String> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("Session D-Bus unavailable for org.ultima.Hub: {e}"))?;
    let reply = conn
        .call_method(
            Some(HUB_BUS_NAME),
            HUB_OBJECT_PATH,
            Some(HUB_INTERFACE),
            "GetSnapshot",
            &(),
        )
        .await
        .map_err(|e| format!("org.ultima.Hub.GetSnapshot failed: {e}"))?;
    let raw = reply
        .body()
        .deserialize::<String>()
        .map_err(|e| format!("Invalid GetSnapshot reply: {e}"))?;
    summarize_hub_snapshot_json(&raw, filter, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_summarizes_hub_snapshot_json() {
        let snap = json!({
            "dnd_enabled": false,
            "counts": {"all": 3, "future": 1, "messages": 1, "alerts": 1, "system": 1},
            "future": [{"title": "Team Sync", "time_label": "12:30"}],
            "now_today": [
                {"id": 1, "app_name": "Signal", "summary": "Alex", "body": "Meet at 8?", "class": "Action", "urgency_score": 92},
                {"id": 2, "app_name": "Uber", "summary": "Arriving", "body": "2 mins", "class": "Live", "urgency_score": 98}
            ],
            "earlier": [
                {"id": 3, "app_name": "System", "summary": "Update", "body": "Ready", "class": "System", "urgency_score": 55}
            ]
        })
        .to_string();

        let (trace, all_json) = summarize_hub_snapshot_json(&snap, "all", 10).unwrap();
        assert!(trace.contains("3 recent notification"));
        let parsed: Value = serde_json::from_str(&all_json).unwrap();
        assert_eq!(parsed["notifications"].as_array().unwrap().len(), 3);

        let (_, msg_json) = summarize_hub_snapshot_json(&snap, "messages", 10).unwrap();
        let parsed_msg: Value = serde_json::from_str(&msg_json).unwrap();
        assert_eq!(parsed_msg["notifications"].as_array().unwrap().len(), 1);
        assert_eq!(parsed_msg["notifications"][0]["app"], "Signal");
    }
}
