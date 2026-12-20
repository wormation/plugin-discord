use super::message::{self, Input};
use super::{BASE, NodeResult, Outcome, Source, host, output, valid_id};
use chrono::Duration;
use http::Method;
use serde_json::{Value, json};
use url::Url;
pub(super) mod resources;
const INVALID: &str = "malformed Discord response";

// Validate static fields once before any writes. Per-item expressions are
// evaluated only for the selected operation, with the original input index.
pub fn validate(cfg: &Value, total: u32) -> Result<bool, String> {
    let r = build(cfg, None)?;
    if r.resource == "message" && r.op == "dm" && total > 8 {
        return Err("Direct messages require two HTTP calls each; use at most eight inputs".into());
    }
    if r.wait.is_some() && total != 1 {
        return Err("Discord wait requires exactly one input".into());
    }
    Ok(r.wait.is_some())
}

fn prompt(mut r: Request) -> Result<host::HttpRequest, String> {
    let modal = r.wait.ok_or("expected Discord wait")?;
    let button = |action: &str, label: &str| json!({"type":2,"style":1,"label":label,"custom_id":{"$response":action}});
    let buttons = if modal {
        vec![button("open", &r.labels[0])]
    } else {
        vec![button("yes", &r.labels[0]), button("no", &r.labels[1])]
    };
    r.body["components"] = json!([{"type":1,"components":buttons}]);
    Ok(super::request(r.url.as_str(), r.body))
}

pub fn wait(cfg: &Value, source: Source) -> Result<NodeResult, String> {
    let req = prompt(build(cfg, Some(&source))?)?;
    let reply = host::http_fetch(&req).map_err(|e| format!("Discord wait: {e}"))?;
    if reply.status != 200 {
        return Err(INVALID.into());
    }
    let data: Value = serde_json::from_slice(&reply.body).map_err(|_| INVALID)?;
    if let Some(time) = data["until"].as_str() {
        chrono::DateTime::parse_from_rfc3339(time).map_err(|_| INVALID)?;
        return Ok(NodeResult::Suspend(time.into()));
    }
    if !data["item"].is_object() {
        return Err(INVALID.into());
    }
    Ok(NodeResult::Output(vec![output(
        data["item"].to_string(),
        source,
    )]))
}

fn operation(resource: &str) -> Result<(&'static str, &'static str), String> {
    match resource {
        "channel" => Ok(("channelOperation", "get")),
        "member" => Ok(("memberOperation", "list")),
        "message" => Ok(("operation", "send")),
        _ => resources::operation(resource),
    }
}

pub fn execute(cfg: &Value, source: &Source) -> Result<Value, String> {
    let (key, default) = operation(cfg["resource"].as_str().unwrap_or("message"))?;
    let op = cfg[key].as_str().unwrap_or(default);
    build(cfg, Some(source))
        .and_then(|mut r| {
            if r.op == "dm" && r.resource == "message" {
                let req = super::request(
                    &format!("{BASE}/api/v10/users/@me/channels"),
                    json!({"recipient_id":r.ids["userId"]}),
                );
                let reply = host::http_fetch(&req)?;
                if !(200..300).contains(&reply.status) {
                    return Err(format!(
                        "HTTP {}: cannot open direct message channel",
                        reply.status
                    ));
                }
                let channel: Value = serde_json::from_slice(&reply.body).map_err(|_| INVALID)?;
                let id = snowflake(&channel["id"])?;
                if channel["type"] != 1
                    || !channel["recipients"]
                        .as_array()
                        .is_some_and(|a| a.len() == 1 && a[0]["id"] == r.ids["userId"])
                {
                    return Err(INVALID.into());
                }
                r.ids["channelId"] = json!(id);
                r.url.set_path(&format!("/api/v10/channels/{id}/messages"));
            }
            let mut out = dispatch(&r)?;
            if cfg["includeMetadata"] == true {
                let mut meta = json!({"resource":r.resource,"operation":r.op,"ids":r.ids});
                message_link(&out, &mut meta);
                out["_discord"] = meta;
            }
            Ok(out)
        })
        .map_err(|e| format!("Discord {op}: {e}"))
}

fn message_link(row: &Value, meta: &mut Value) {
    if meta["resource"] == "message"
        && let (Some(channel), Some(id)) = (row["channel_id"].as_str(), row["id"].as_str())
    {
        let server = row["guild_id"]
            .as_str()
            .filter(|s| valid_id(s))
            .or(meta["ids"]["linkServerId"].as_str())
            .unwrap_or("@me");
        if server != "@me" || meta["operation"] == "dm" {
            meta["messageUrl"] = json!(format!(
                "https://discord.com/channels/{server}/{channel}/{id}"
            ));
        }
    }
}

struct Request {
    resource: String,
    op: String,
    method: Method,
    url: Url,
    body: Value,
    reason: String,
    ids: Value,
    limit: usize,
    wait: Option<bool>,
    labels: [String; 2],
    files: message::Files,
}

fn build(cfg: &Value, source: Option<&Source>) -> Result<Request, String> {
    let input = Input { cfg, source };
    let mut labels = ["Yes".into(), "No".into()];
    let mut files = Vec::new();
    let setting = |key: &str, default: &str| {
        cfg.get(key).map_or_else(
            || Ok(default.to_owned()),
            |v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("invalid {key}"))
            },
        )
    };
    let text = |key: &str, max: usize, required: bool| -> Result<String, String> {
        let raw = setting(key, "")?;
        let s = if raw.contains("{{") {
            let Some(source) = source else {
                return Ok("1".into());
            };
            match super::render(key, source) {
                Ok(Value::String(s)) => s,
                _ => return Err(format!("expected text for {key}")),
            }
        } else {
            raw
        };
        if (required && s.trim().is_empty()) || s.encode_utf16().count() > max {
            return Err(format!("invalid {key} (maximum {max} characters)"));
        }
        Ok(s)
    };
    let number = |key: &str, default: i64, min: i64, max: i64| {
        cfg.get(key)
            .map_or(Some(default), Value::as_i64)
            .filter(|n| (min..=max).contains(n))
            .ok_or_else(|| format!("{key} must be {min}–{max}"))
    };
    let id = |key: &str, required: bool| -> Result<String, String> {
        let s = text(key, 20, required)?;
        if valid_id(&s) || (!required && s.is_empty()) {
            Ok(s)
        } else {
            Err(format!("invalid Discord {key}"))
        }
    };
    let mut url = Url::parse(BASE).unwrap();

    let resource = setting("resource", "message")?;
    let (key, default) = operation(&resource)?;
    let op = setting(key, default)?;
    let mut ids = json!({});
    let mut target = |key: &str| -> Result<String, String> {
        let v = id(key, true)?;
        ids[key] = json!(v);
        Ok(v)
    };
    let mut body = json!({});
    let mut limit = 0;
    let mut wait = None;
    let mut audit = false;
    let (method, path) = match resource.as_str() {
        "channel" if matches!(op.as_str(), "setPermission" | "deletePermission") => {
            audit = true;
            let path = format!(
                "channels/{}/permissions/{}",
                target("channelId")?,
                target("overwriteId")?
            );
            if op == "setPermission" {
                body = resources::options(
                    &input,
                    &["type", "allow", "deny"],
                    &["type", "allow", "deny"],
                )?;
                (Method::PUT, path)
            } else {
                (Method::DELETE, path)
            }
        }
        "channel" => {
            let create = op == "create";
            let path = if create || op == "list" {
                format!("guilds/{}/channels", target("serverId")?)
            } else {
                format!("channels/{}", target("channelId")?)
            };
            let method = match op.as_str() {
                "get" | "list" => Method::GET,
                "delete" => {
                    audit = true;
                    Method::DELETE
                }
                "create" | "update" => {
                    audit = true;
                    let name = text("name", 100, create)?;
                    if !name.trim().is_empty() {
                        body["name"] = json!(name)
                    }
                    let kind = if create {
                        match setting("channelType", "text")?.as_str() {
                            "text" => 0,
                            "voice" => 2,
                            "category" => 4,
                            _ => return Err("invalid channel type".into()),
                        }
                    } else {
                        0
                    };
                    if create {
                        body["type"] = json!(kind)
                    }
                    if kind != 4 {
                        let parent = id("parentId", false)?;
                        if !parent.is_empty() {
                            body["parent_id"] = json!(parent)
                        } else if !create && cfg["detach"] == true {
                            body["parent_id"] = Value::Null
                        }
                    }
                    if kind == 0 {
                        let topic = text("topic", 1024, false)?;
                        if !topic.is_empty() || (!create && cfg["clearTopic"] == true) {
                            body["topic"] = json!(topic)
                        }
                    }
                    let extra = resources::options(
                        &input,
                        &[
                            "rate_limit_per_user",
                            "nsfw",
                            "position",
                            "permission_overwrites",
                        ],
                        &[],
                    )?;
                    body.as_object_mut()
                        .unwrap()
                        .extend(extra.as_object().unwrap().clone());
                    if body == json!({}) && !input.deferred("options") {
                        return Err("provide a channel change".into());
                    }
                    if create { Method::POST } else { Method::PATCH }
                }
                _ => return Err("invalid channel operation".into()),
            };
            (method, path)
        }
        "message" if op == "dm" => {
            target("userId")?;
            body = input.payload("dm")?;
            files = input.files()?;
            (Method::POST, "users/@me/channels".into())
        }
        "message" => {
            let mut path = format!("channels/{}/messages", target("channelId")?);
            let method = match op.as_str() {
                "send" | "wait" | "poll" => {
                    body = input.payload(&op)?;
                    if op == "wait" {
                        target("responderId")?;
                        let modal = match setting("mode", "choice")?.as_str() {
                            "choice" => false,
                            "text" => true,
                            _ => return Err("invalid response mode".into()),
                        };
                        number("minutes", 1440, 1, 10080)?;
                        labels[0] = text(if modal { "openLabel" } else { "yesLabel" }, 80, false)?;
                        if labels[0].is_empty() {
                            labels[0] = if modal { "Respond" } else { "Yes" }.into();
                        }
                        if !modal {
                            let no = text("noLabel", 80, false)?;
                            if !no.is_empty() {
                                labels[1] = no;
                            }
                        }
                        wait = Some(modal);
                    } else if op == "send" {
                        files = input.files()?;
                        let reply = id("replyId", false)?;
                        if !reply.is_empty() {
                            body["message_reference"] = json!({"message_id":reply})
                        }
                    }
                    Method::POST
                }
                "list" => Method::GET,
                "pin" | "unpin" => {
                    audit = true;
                    path.push_str(&format!("/pins/{}", target("messageId")?));
                    if op == "pin" {
                        Method::PUT
                    } else {
                        Method::DELETE
                    }
                }
                "get" | "delete" | "react" | "removeReaction" | "reactions" | "edit"
                | "publish" => {
                    path.push_str(&format!("/{}", target("messageId")?));
                    match op.as_str() {
                        "get" => Method::GET,
                        "edit" => {
                            body = input.payload("edit")?;
                            Method::PATCH
                        }
                        "publish" => {
                            path.push_str("/crosspost");
                            Method::POST
                        }
                        "delete" => {
                            audit = true;
                            Method::DELETE
                        }
                        // Only a rendered item has an emoji to validate and encode.
                        "react" | "removeReaction" | "reactions"
                            if source.is_none()
                                && cfg["emoji"].as_str().is_some_and(|s| s.contains("{{")) =>
                        {
                            Method::PUT
                        }
                        _ => {
                            let emoji = text("emoji", 80, true)?;
                            let custom = emoji.split_once(':').is_some_and(|(name, n)| {
                                valid_id(n)
                                    && (2..=32).contains(&name.len())
                                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                            });
                            if !custom && emojis::get(&emoji).is_none() {
                                return Err("enter one Unicode emoji or name:id".into());
                            }
                            const SEGMENT: &percent_encoding::AsciiSet =
                                &percent_encoding::NON_ALPHANUMERIC.remove(b'_');
                            let encoded = percent_encoding::utf8_percent_encode(&emoji, SEGMENT);
                            path.push_str(&format!("/reactions/{encoded}"));
                            if op == "reactions" {
                                Method::GET
                            } else {
                                path.push_str("/@me");
                                if op == "react" {
                                    Method::PUT
                                } else {
                                    Method::DELETE
                                }
                            }
                        }
                    }
                }
                _ => return Err("invalid message operation".into()),
            };
            (method, path)
        }
        "member" => {
            let server = target("serverId")?;
            if op == "list" {
                (Method::GET, format!("guilds/{server}/members"))
            } else if op == "search" {
                limit = number("limit", 25, 1, 100)? as usize;
                url.query_pairs_mut()
                    .append_pair("query", &text("queryText", 100, true)?)
                    .append_pair("limit", &limit.to_string());
                (Method::GET, format!("guilds/{server}/members/search"))
            } else {
                audit = op != "get";
                let user = target("userId")?;
                let member = format!("guilds/{server}/members/{user}");
                match op.as_str() {
                    "get" => (Method::GET, member),
                    "nickname" => {
                        let nick = text("nickname", 32, cfg["clearNickname"] != true)?;
                        body["nick"] = if cfg["clearNickname"] == true {
                            Value::Null
                        } else {
                            json!(nick)
                        };
                        (Method::PATCH, member)
                    }
                    "ban" | "unban" => {
                        if op == "ban" {
                            body["delete_message_seconds"] =
                                json!(number("deleteSeconds", 0, 0, 604800)?)
                        }
                        (
                            if op == "ban" {
                                Method::PUT
                            } else {
                                Method::DELETE
                            },
                            format!("guilds/{server}/bans/{user}"),
                        )
                    }
                    "kick" => (Method::DELETE, member),
                    "addRole" | "removeRole" => (
                        if op == "addRole" {
                            Method::PUT
                        } else {
                            Method::DELETE
                        },
                        format!("{member}/roles/{}", target("roleId")?),
                    ),
                    "timeout" => {
                        body["communication_disabled_until"] =
                            match setting("timeoutMode", "set")?.as_str() {
                                "clear" => Value::Null,
                                "set" => {
                                    json!(
                                        chrono::DateTime::from_timestamp_millis(
                                            if source.is_some() { host::now_ms()? } else { 0 }
                                        )
                                        .ok_or("invalid clock")?
                                            + Duration::seconds(number("seconds", 60, 1, 2419200)?)
                                    )
                                }
                                _ => return Err("invalid timeout mode".into()),
                            };
                        (Method::PATCH, member)
                    }
                    _ => return Err("invalid member operation".into()),
                }
            }
        }
        _ => resources::build(
            &resource, &op, &input, &mut ids, &mut body, &mut audit, &mut url,
        )?,
    };
    if resource == "message" && cfg["includeMetadata"] == true && op != "dm" {
        let server = id("linkServerId", false)?;
        if !server.is_empty() {
            ids["linkServerId"] = json!(server);
        }
    }
    url.set_path(&format!("/api/v10/{path}"));
    if (op == "list" && matches!(resource.as_str(), "member" | "message")) || op == "reactions" {
        limit = number("limit", 25, 1, 100)? as usize;
        let key = if resource == "member" || op == "reactions" {
            "after"
        } else {
            "before"
        };
        let cursor = id(key, false)?;
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
        if !cursor.is_empty() {
            url.query_pairs_mut().append_pair(key, &cursor);
        }
    }
    let reason = if audit {
        text("reason", 512, false)?
    } else {
        String::new()
    };
    Ok(Request {
        resource,
        op,
        method,
        url,
        body,
        reason,
        ids,
        limit,
        wait,
        labels,
        files,
    })
}

fn snowflake(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or_else(|| INVALID.into())
}

const MAX_ITEMS: usize = 100_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct SplitBudget {
    items: usize,
    bytes: usize,
}

pub fn split(
    cfg: &Value,
    mut page: Value,
    origin: Source,
    budget: &mut SplitBudget,
    output_rows: &mut Vec<Outcome>,
) -> Result<(), String> {
    let resource = cfg["resource"].as_str().unwrap_or("message");
    let (field, default) = operation(resource)?;
    let key = match cfg[field].as_str().unwrap_or(default) {
        "list" | "search" => format!("{resource}s"),
        "reactions" => "users".into(),
        _ => {
            output_rows.push(output(page.to_string(), origin));
            return Ok(());
        }
    };
    let Value::Array(rows) = page.get_mut(&key).ok_or(INVALID)?.take() else {
        return Err(INVALID.into());
    };
    if rows.len() > MAX_ITEMS - budget.items {
        return Err("Discord output exceeds 100,000 items".into());
    }
    for mut row in rows {
        if cfg["includeMetadata"] == true
            && let Some(meta) = page.get("_discord")
        {
            let mut meta = meta.clone();
            if key == "messages" {
                message_link(&row, &mut meta);
            }
            row["_discord"] = meta;
        }
        let item = row.to_string();
        // Count UTF-8 bytes after metadata and JSON escaping, including commas and [].
        budget.bytes += item.len() + usize::from(budget.items != 0);
        if budget.bytes > MAX_BYTES - 2 {
            return Err("Discord output exceeds 16 MiB".into());
        }
        budget.items += 1;
        output_rows.push(output(item, origin.clone()));
    }
    Ok(())
}

impl Request {
    fn response_id<'a>(&self, row: &'a Value) -> Result<&'a str, String> {
        match self.resource.as_str() {
            "message" => {
                if !row["content"].is_string() || row["channel_id"] != self.ids["channelId"] {
                    return Err(INVALID.into());
                }
                snowflake(&row["id"])
            }
            "member" => snowflake(&row["user"]["id"]),
            "channel" => snowflake(&row["id"]),
            _ => Err(INVALID.into()),
        }
    }
}

fn dispatch(r: &Request) -> Result<Value, String> {
    if r.wait.is_some() {
        return Err("Discord wait requires host-managed signed interactions".into());
    }
    let mut req = message::request(r.url.as_str(), r.body.clone(), r.files.clone())?;
    req.method = r.method.to_string();
    if !r.reason.is_empty() {
        req.headers.push((
            "X-Audit-Log-Reason".into(),
            percent_encoding::utf8_percent_encode(&r.reason, percent_encoding::NON_ALPHANUMERIC)
                .to_string(),
        ));
    }
    response(r, host::http_fetch(&req)?)
}

fn response(r: &Request, reply: host::HttpResponse) -> Result<Value, String> {
    let status = reply.status;
    let success = (200..300).contains(&status);
    let result: Value = match serde_json::from_slice(&reply.body) {
        Ok(v) => v,
        Err(_) if !success || (status == 204 && reply.body.is_empty()) => Value::Null,
        Err(_) => return Err("response is not valid JSON".into()),
    };
    if !success {
        let mut message = match status {
            401 => "authentication failed; test the Discord Bot credential and enter the raw token without the Bot prefix",
            403 => match (r.resource.as_str(),r.op.as_str()){
                ("message","pin"|"unpin")=>"missing permission: check Pin Messages",
                ("message","dm")=>"cannot send direct message; check recipient privacy settings",
                ("message","edit")=>"cannot edit this message; the bot must be its author",
                ("role",_)|("member","addRole"|"removeRole")|("channel","setPermission"|"deletePermission")=>"missing permission: check Manage Roles and bot role hierarchy",
                ("channel",_)=>"missing permission: check View Channel, Manage Channels and overrides",
                ("thread",_)=> "missing permission: check Create Threads and Manage Threads",
                ("ban",_)|("member","ban"|"unban")=>"missing permission: check Ban Members and role hierarchy",
                _=>"missing permission; check channel overrides, bot role hierarchy and operation permissions",
            },
            404 => "object not found",
            429 => "rate limited",
            _ => "request rejected",
        }
        .to_owned();
        if let Some(code) = result["code"].as_u64() {
            message.push_str(&format!(" (code {code})"))
        }
        if status == 429
            && let Some(s) = result["retry_after"]
                .as_f64()
                .filter(|s| s.is_finite() && *s >= 0.)
        {
            message.push_str(&format!("; retry after {s} seconds"))
        }
        return Err(format!("HTTP {status}: {message}"));
    }
    let member = r.resource == "member";
    let message = r.resource == "message";
    if !matches!(r.resource.as_str(), "message" | "channel" | "member") {
        return resources::response(r, status, result);
    }
    if matches!(
        r.op.as_str(),
        "react"
            | "removeReaction"
            | "pin"
            | "unpin"
            | "setPermission"
            | "deletePermission"
            | "kick"
            | "ban"
            | "unban"
            | "addRole"
            | "removeRole"
    ) || (message && r.op == "delete")
    {
        if status != 204 {
            return Err(INVALID.into());
        }
        let mut receipt = r.ids.clone();
        receipt["ok"] = json!(true);
        receipt["operation"] = json!(r.op);
        return Ok(receipt);
    }
    if r.op == "reactions" {
        let rows = result
            .as_array()
            .filter(|a| a.len() <= r.limit)
            .ok_or(INVALID)?;
        for row in rows {
            snowflake(&row["id"])?;
        }
        let next = if rows.len() == r.limit {
            rows.last().map(|u| &u["id"])
        } else {
            None
        };
        return Ok(json!({"users":rows,"nextAfter":next}));
    }
    if r.op == "list" || r.op == "search" {
        let rows = result.as_array().ok_or(INVALID)?;
        if r.limit > 0 && rows.len() > r.limit {
            return Err(INVALID.into());
        }
        let mut next = None;
        for row in rows {
            let id = r.response_id(row)?;
            if member || next.is_none_or(|v: &str| (v.len(), v) > (id.len(), id)) {
                next = Some(id)
            }
        }
        if rows.len() != r.limit || r.op == "search" {
            next = None
        }
        return Ok(if member {
            json!({"members":rows,"nextAfter":next})
        } else if message {
            json!({"messages":rows,"nextBefore":next})
        } else {
            json!({"channels":rows})
        });
    }
    let actual = r.response_id(&result)?;
    let expected = if member {
        "userId"
    } else if message {
        "messageId"
    } else {
        "channelId"
    };
    if r.ids[expected].as_str().is_some_and(|s| s != actual) {
        return Err(INVALID.into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    mod v1;

    #[test]
    fn unauthorized_points_to_raw_token_without_echoing_discord_details() {
        let r = build(&json!({"operation":"list","channelId":"2"}), None).unwrap();
        let reply = host::HttpResponse {
            status: 401,
            body: br#"{"code":0,"message":"sensitive details"}"#.to_vec(),
            headers: vec![],
        };
        let error = response(&r, reply).unwrap_err();
        assert!(error.starts_with("HTTP 401:"));
        assert!(error.contains("without the Bot prefix"));
        assert!(!error.contains("sensitive details"));
    }

    #[test]
    fn reactions_encode_one_segment() {
        let config = |emoji: &str| json!({"channelId":"2","messageId":"3","operation":"react","emoji":emoji});
        for (emoji, encoded) in [
            ("👍", "%F0%9F%91%8D"),
            ("dev_ok:42", "dev_ok%3A42"),
            ("👩‍💻", "%F0%9F%91%A9%E2%80%8D%F0%9F%92%BB"),
        ] {
            let r = build(&config(emoji), None).unwrap();
            assert_eq!(
                r.url.path(),
                format!("/api/v10/channels/2/messages/3/reactions/{encoded}/@me")
            );
        }
        for emoji in ["a/b:42", "👍👍", "name:0", "a:1", "ok"] {
            assert!(build(&config(emoji), None).is_err());
        }
    }

    #[test]
    fn wait_has_only_unbound_actions() {
        for (mode, actions) in [("choice", vec!["yes", "no"]), ("text", vec!["open"])] {
            let cfg = json!({"operation":"wait","channelId":"2","responderId":"4","mode":mode,"content":"Answer?"});
            assert!(validate(&cfg, 2).is_err());
            let req = prompt(build(&cfg, None).unwrap()).unwrap();
            let body: Value = serde_json::from_slice(&req.body.unwrap()).unwrap();
            assert_eq!(
                body["allowed_mentions"],
                json!({"parse":[],"replied_user":false})
            );
            assert!(body.get("nonce").is_none());
            let buttons = body["components"][0]["components"].as_array().unwrap();
            assert_eq!(buttons.len(), actions.len());
            for (button, action) in buttons.iter().zip(actions) {
                assert_eq!(button["custom_id"], json!({"$response":action}));
            }
        }
    }

    #[test]
    fn checks_response_identity_and_cursor() {
        let reply = |v: Value| host::HttpResponse {
            status: 200,
            body: v.to_string().into_bytes(),
            headers: vec![],
        };
        let r = build(&json!({"operation":"list","channelId":"2","limit":2}), None).unwrap();
        let row = |id: &str| json!({"id":id,"channel_id":"2","content":""});
        assert_eq!(
            response(&r, reply(json!([row("9"), row("10")]))).unwrap()["nextBefore"],
            "9"
        );
        assert!(response(&r, reply(json!([row("9")]))).unwrap()["nextBefore"].is_null());
        assert!(response(&r, reply(json!([{"id":"4","channel_id":"3","content":""}]))).is_err());
        assert!(response(&r, reply(json!([row("01")]))).is_err());
    }
}
