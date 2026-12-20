use super::{INVALID, Input, Method, Request, Url, Value, json, snowflake, valid_id};

pub(crate) struct Resource {
    pub key: &'static str,
    pub label: &'static str,
    pub field: &'static str,
    pub actions: &'static [(&'static str, &'static str)],
}

pub(crate) const RESOURCES: &[Resource] = &[
    Resource {
        key: "server",
        label: "Server",
        field: "serverOperation",
        actions: &[("list", "List accessible servers"), ("get", "Get")],
    },
    Resource {
        key: "role",
        label: "Role",
        field: "roleOperation",
        actions: &[
            ("list", "List"),
            ("get", "Get"),
            ("create", "Create"),
            ("update", "Update"),
            ("delete", "Delete"),
        ],
    },
    Resource {
        key: "thread",
        label: "Thread",
        field: "threadOperation",
        actions: &[
            ("list", "List active threads"),
            ("get", "Get"),
            ("create", "Create"),
            ("archive", "Archive"),
            ("unarchive", "Unarchive"),
            ("lock", "Lock"),
            ("unlock", "Unlock"),
            ("tags", "Set forum tags"),
        ],
    },
    Resource {
        key: "forum",
        label: "Forum",
        field: "forumOperation",
        actions: &[("create", "Create post")],
    },
    Resource {
        key: "invite",
        label: "Invite",
        field: "inviteOperation",
        actions: &[
            ("get", "Get"),
            ("list", "List channel invites"),
            ("create", "Create"),
            ("delete", "Delete"),
        ],
    },
    Resource {
        key: "emoji",
        label: "Emoji",
        field: "emojiOperation",
        actions: &[
            ("list", "List"),
            ("get", "Get"),
            ("create", "Create"),
            ("delete", "Delete"),
        ],
    },
    Resource {
        key: "ban",
        label: "Ban",
        field: "banOperation",
        actions: &[("list", "List"), ("get", "Get")],
    },
    Resource {
        key: "event",
        label: "Scheduled event",
        field: "eventOperation",
        actions: &[
            ("list", "List"),
            ("get", "Get"),
            ("create", "Create"),
            ("update", "Update"),
            ("delete", "Delete"),
        ],
    },
];

pub(super) fn operation(resource: &str) -> Result<(&'static str, &'static str), String> {
    RESOURCES
        .iter()
        .find(|r| r.key == resource)
        .map(|r| (r.field, r.actions[0].0))
        .ok_or_else(|| "Select a Discord resource".into())
}

pub(super) fn options(input: &Input, allowed: &[&str], required: &[&str]) -> Result<Value, String> {
    let data = input.data("options", json!({}))?;
    let fields = data.as_object().ok_or("Options must be a JSON object")?;
    for key in fields.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("Unsupported option: {key}"));
        }
    }
    if !input.deferred("options") {
        for &key in required {
            if data[key].is_null() || data[key].as_str().is_some_and(|s| s.trim().is_empty()) {
                return Err(format!("Missing option: {key}"));
            }
        }
    }
    if let Some(v) = data.get("rate_limit_per_user")
        && v.as_u64().is_none_or(|n| n > 21600)
    {
        return Err("Slowmode must be 0–21600 seconds".into());
    }
    if let Some(v) = data.get("applied_tags")
        && !v
            .as_array()
            .is_some_and(|a| a.len() <= 5 && a.iter().all(|t| t.as_str().is_some_and(valid_id)))
    {
        return Err("Supply up to five forum tag IDs".into());
    }
    Ok(data)
}

pub(super) fn build(
    resource: &str,
    op: &str,
    input: &Input,
    ids: &mut Value,
    body: &mut Value,
    audit: &mut bool,
    url: &mut Url,
) -> Result<(Method, String), String> {
    if !RESOURCES
        .iter()
        .any(|r| r.key == resource && r.actions.iter().any(|a| a.0 == op))
    {
        return Err("Invalid resource operation".into());
    }
    let mut id = |key: &str| -> Result<String, String> {
        let s = input.text(key, 20)?;
        if !valid_id(&s) {
            return Err(format!("Invalid {key}"));
        }
        ids[key] = json!(s);
        Ok(s)
    };
    let method = match op {
        "list" | "get" => Method::GET,
        "create" => Method::POST,
        "delete" => Method::DELETE,
        _ => Method::PATCH,
    };
    *audit = method != Method::GET;
    let opts = |allowed: &[&str], required: &[&str]| options(input, allowed, required);
    let path = match (resource, op) {
        ("server", "list") => "users/@me/guilds".into(),
        ("server", "get") => format!("guilds/{}", id("guildId")?),
        ("invite", "get" | "delete") => {
            let code = input.text("inviteCode", 100)?;
            if code.is_empty()
                || !code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return Err("Invalid invite code".into());
            }
            ids["code"] = json!(code);
            format!("invites/{code}")
        }
        ("invite", _) => {
            if op == "create" {
                *body = opts(&["max_age", "max_uses", "temporary", "unique"], &[])?;
                if *body == json!({}) {
                    body["unique"] = json!(false);
                }
            }
            format!("channels/{}/invites", id("parentChannelId")?)
        }
        ("thread", "list") => format!("guilds/{}/threads/active", id("guildId")?),
        ("thread" | "forum", "create") => {
            let mut path = format!("channels/{}", id("parentChannelId")?);
            if resource == "forum" {
                *body = opts(
                    &[
                        "name",
                        "applied_tags",
                        "auto_archive_duration",
                        "rate_limit_per_user",
                    ],
                    &["name"],
                )?;
                let content = input.text("forumContent", 2000)?;
                if content.trim().is_empty() {
                    return Err("Supply forum post content".into());
                }
                body["message"] = json!({"content":content,"allowed_mentions":{"parse":[]}});
            } else {
                let message = input.text("fromMessageId", 20)?;
                if message.is_empty() {
                    *body = opts(
                        &[
                            "name",
                            "auto_archive_duration",
                            "rate_limit_per_user",
                            "type",
                            "invitable",
                        ],
                        &["name"],
                    )?;
                    if body.get("type").is_none() {
                        body["type"] = json!(11)
                    }
                } else {
                    if !valid_id(&message) {
                        return Err("Invalid source message ID".into());
                    }
                    path.push_str(&format!("/messages/{message}"));
                    *body = opts(
                        &["name", "auto_archive_duration", "rate_limit_per_user"],
                        &["name"],
                    )?;
                }
            }
            format!("{path}/threads")
        }
        ("thread", _) => {
            *body = match op {
                "archive" | "unarchive" => json!({"archived":op=="archive"}),
                "lock" | "unlock" => json!({"locked":op=="lock"}),
                "tags" => opts(&["applied_tags"], &["applied_tags"])?,
                _ => json!({}),
            };
            format!("channels/{}", id("objectId")?)
        }
        _ => {
            let segment = match resource {
                "role" => "roles",
                "ban" => "bans",
                "event" => "scheduled-events",
                "emoji" => "emojis",
                _ => return Err("Unknown resource".into()),
            };
            let mut path = format!("guilds/{}/{segment}", id("guildId")?);
            if !matches!(op, "list" | "create") {
                path.push_str(&format!("/{}", id("objectId")?));
            }
            if matches!(op, "create" | "update") {
                *body = match resource {
                    "role" => opts(
                        &[
                            "name",
                            "permissions",
                            "colors",
                            "color",
                            "hoist",
                            "icon",
                            "unicode_emoji",
                            "mentionable",
                        ],
                        if op == "create" { &["name"] } else { &[] },
                    )?,
                    "emoji" => opts(&["name", "image", "roles"], &["name", "image"])?,
                    "event" => opts(
                        &[
                            "name",
                            "channel_id",
                            "description",
                            "scheduled_start_time",
                            "scheduled_end_time",
                            "entity_type",
                            "entity_metadata",
                            "status",
                            "privacy_level",
                            "image",
                            "recurrence_rule",
                        ],
                        if op == "create" {
                            &[
                                "name",
                                "scheduled_start_time",
                                "entity_type",
                                "privacy_level",
                            ]
                        } else {
                            &[]
                        },
                    )?,
                    _ => return Err("Unsupported update".into()),
                };
                if *body == json!({}) && !input.deferred("options") {
                    return Err("Supply at least one change".into());
                }
            }
            path
        }
    };
    if op == "list" && matches!(resource, "ban" | "server") {
        let after = input.text("pageAfter", 20)?;
        if !after.is_empty() {
            if !valid_id(&after) {
                return Err("Invalid pagination ID".into());
            }
            url.query_pairs_mut().append_pair("after", &after);
        }
        url.query_pairs_mut().append_pair("limit", "100");
    }
    Ok((method, path))
}

pub(super) fn response(r: &Request, status: u16, result: Value) -> Result<Value, String> {
    let key = r.resource.as_str();
    if r.op == "delete" && key != "invite" {
        if status != 204 {
            return Err(INVALID.into());
        }
        let mut receipt = r.ids.clone();
        receipt["ok"] = json!(true);
        receipt["operation"] = json!("delete");
        return Ok(receipt);
    }
    let identity = |row: &Value| -> Result<String, String> {
        if key == "invite" {
            return row["code"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .ok_or_else(|| INVALID.into());
        }
        snowflake(if key == "ban" {
            &row["user"]["id"]
        } else {
            &row["id"]
        })
        .map(String::from)
    };
    if r.op == "list" {
        let rows = if key == "thread" {
            &result["threads"]
        } else {
            &result
        }
        .as_array()
        .ok_or(INVALID)?;
        if matches!(key, "server" | "ban") && rows.len() > 100 {
            return Err(INVALID.into());
        }
        let mut last = None;
        for row in rows {
            last = Some(identity(row)?);
        }
        if key == "thread" {
            return Ok(result);
        }
        let mut out = json!({format!("{key}s"):rows});
        if matches!(key, "server" | "ban") {
            out["nextAfter"] = json!(last.filter(|_| rows.len() == 100));
        }
        return Ok(out);
    }
    let actual = identity(&result)?;
    let expected = match key {
        "server" => "guildId",
        "invite" => "code",
        _ => "objectId",
    };
    if r.ids[expected].as_str().is_some_and(|id| id != actual) {
        return Err(INVALID.into());
    }
    Ok(result)
}
