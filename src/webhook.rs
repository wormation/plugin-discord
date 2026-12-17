use super::{BASE, Source, host, render, request, valid_id};
use serde_json::{Value, json};

const UNCERTAIN: &str = "delivery uncertain";
const INVALID: &str = "Message must be nonblank text of at most 2,000 UTF-16 units";

pub fn send(source: &Source) -> Result<String, String> {
    let message = render("message", source).map_err(|_| INVALID)?;
    let content = message
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 2000)
        .ok_or(INVALID)?;
    let req = request(
        BASE,
        json!({"content":content,"allowed_mentions":{"parse":[]}}),
    );
    receipt(host::http_fetch(&req).map_err(|_| UNCERTAIN)?)
}

fn receipt(reply: host::HttpResponse) -> Result<String, String> {
    match reply.status {
        200 => {
            let body: Value = serde_json::from_slice(&reply.body).map_err(|_| UNCERTAIN)?;
            let id = |name: &str| body[name].as_str().filter(|s| valid_id(s)).ok_or(UNCERTAIN);
            Ok(json!({"messageId":id("id")?,"channelId":id("channel_id")?}).to_string())
        }
        401 | 403 | 404 => Err("invalid or revoked Discord webhook".into()),
        429 => {
            let delay = reply
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                .map(|(_, v)| v)
                .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse::<u64>().ok());
            Err(delay.map_or_else(
                || "Discord rate limit".into(),
                |n| format!("Discord rate limit; retry after {n} seconds"),
            ))
        }
        201..=299 | 408 | 500..=599 => Err(UNCERTAIN.into()),
        status => Err(format!("Discord rejected the request (HTTP {status})")),
    }
}
#[test]
fn receipt_never_forwards_provider_text() {
    let reply = |status, body: Value| host::HttpResponse {
        status,
        body: body.to_string().into_bytes(),
        headers: vec![("Retry-After".into(), "17".into())],
    };
    let body = json!({"id":"3","channel_id":"2","url":"secret"});
    let item: Value = serde_json::from_str(&receipt(reply(200, body.clone())).unwrap()).unwrap();
    assert_eq!(item, json!({"messageId":"3","channelId":"2"}));
    for status in [400, 401, 403, 404, 429, 500, 204, 408] {
        let e = receipt(reply(status, body.clone())).unwrap_err();
        assert!(!e.contains("secret"));
        if status == 429 {
            assert!(e.contains("17 seconds"));
        }
    }
    assert_eq!(
        receipt(reply(200, json!({"id":"secret","channel_id":"2"}))).unwrap_err(),
        UNCERTAIN
    );
}
