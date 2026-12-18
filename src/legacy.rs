use super::{BASE, Source, host};
use serde_json::{Value, json};
use url::Url;
const LIMIT: u32 = 2 * 1024 * 1024;

pub fn execute(cfg: &Value, source: &Source) -> Result<String, String> {
    if cfg["operation"].as_str().unwrap_or("send") != "send" {
        return Err("select a supported operation".into());
    }
    request(cfg, |key| super::render(key, source))
        .and_then(|r| host::http_fetch(&r))
        .and_then(envelope)
}
pub fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn request(
    config: &Value,
    render: impl Fn(&str) -> Result<Value, String>,
) -> Result<host::HttpRequest, String> {
    let mut url = Url::parse(BASE).unwrap();
    if config["channel"].is_null() {
        return Err(
            "Legacy send requires Channel; disable Legacy send to use Channel ID and Content"
                .into(),
        );
    }
    let channel = text(&render("channel")?);
    if matches!(channel.as_str(), "" | "." | "..") {
        return Err("invalid channel".into());
    }
    url.path_segments_mut()
        .unwrap()
        .extend(["api", "v10", "channels", &channel, "messages"]);
    if let Some(raw) = config["query"].as_array() {
        let rendered = render("query")?;
        let pairs = rendered
            .as_array()
            .filter(|a| a.len() == raw.len())
            .ok_or("Invalid query pairs")?;
        for (original, pair) in raw.iter().zip(pairs) {
            if original["name"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            {
                url.query_pairs_mut()
                    .append_pair(&text(&pair["name"]), &text(&pair["value"]));
            }
        }
    }
    let raw = if config["body"].is_string() {
        text(&render("body")?)
    } else {
        "{}".into()
    };
    let value: Value = if raw.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&raw).map_err(|_| "body is not valid JSON")?
    };
    Ok(host::HttpRequest {
        url: url.into(),
        method: "POST".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body: Some(value.to_string().into_bytes()),
        timeout_ms: 30000,
        max_response_bytes: LIMIT,
    })
}

fn envelope(reply: host::HttpResponse) -> Result<String, String> {
    let body: Value = if reply.body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&reply.body).map_err(|_| "response is not valid JSON")?
    };
    if !(200..300).contains(&reply.status) {
        return Err(format!(
            "request failed with status {}: {}",
            reply.status,
            String::from_utf8_lossy(&reply.body)
                .chars()
                .take(500)
                .collect::<String>()
        ));
    }
    let mut headers = std::collections::BTreeMap::<String, String>::new();
    for (name, value) in reply.headers {
        headers
            .entry(name)
            .and_modify(|previous| {
                previous.push_str(", ");
                previous.push_str(&value);
            })
            .or_insert(value);
    }
    Ok(json!({"status":reply.status,"headers":headers,"body":body}).to_string())
}

#[test]
fn legacy_channel_is_one_segment_and_body_is_typed() {
    let cfg = json!({"channel":"a/b","query":[{"name":"a","value":"1"},{"name":"a","value":"two words"}],"body":"{{ $json }}"});
    let payload = json!({"content":"hello","tts":false});
    let req = request(&cfg, |field| {
        Ok(if field == "body" {
            payload.clone()
        } else {
            cfg[field].clone()
        })
    })
    .unwrap();
    assert_eq!(
        req.url,
        "https://discord.com/api/v10/channels/a%2Fb/messages?a=1&a=two+words"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&req.body.unwrap()).unwrap(),
        payload
    );
}
