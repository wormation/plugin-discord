use serde_json::{Value, json};

fn select(name: &str, label: &str, options: &[(&str, &str)], show: Value) -> Value {
    let choices: Vec<_> = options
        .iter()
        .map(|(value, label)| json!({"value":value,"label":label}))
        .collect();
    json!({"name":name,"label":label,"type":"select","options":choices,"default":options[0].0,"showIf":show})
}

pub(super) fn fields() -> Value {
    let channel = json!({"resource":["channel"]});
    let member = json!({"resource":["member"]});
    let message = json!({"resource":["message"]});
    let edit = json!({"resource":["channel"],"channelOperation":["create","update"]});
    let update = json!({"resource":["channel"],"channelOperation":["update"]});
    let wait = json!({"resource":["message"],"operation":["wait"]});
    let mut fields = vec![
        select(
            "resource",
            "Resource",
            &[
                ("message", "Message"),
                ("channel", "Channel"),
                ("member", "Member"),
            ],
            json!({}),
        ),
        select(
            "operation",
            "Operation",
            &[
                ("send", "Send"),
                ("wait", "Send and Wait for Response"),
                ("get", "Get"),
                ("list", "Get Many"),
                ("react", "React with Emoji"),
                ("delete", "Delete"),
            ],
            message,
        ),
        select(
            "channelOperation",
            "Operation",
            &[
                ("get", "Get"),
                ("list", "Get Many"),
                ("create", "Create"),
                ("update", "Update"),
                ("delete", "Delete"),
            ],
            channel,
        ),
        select(
            "memberOperation",
            "Operation",
            &[
                ("list", "Get Many"),
                ("addRole", "Role Add"),
                ("removeRole", "Role Remove"),
                ("timeout", "Timeout"),
                ("ban", "Ban"),
                ("unban", "Unban"),
                ("kick", "Kick"),
            ],
            member,
        ),
        json!({"name":"baseUrl","label":"Discord API origin","type":"string","default":super::BASE}),
        json!({"name":"legacySend","label":"Legacy send (v1)","type":"boolean","default":false}),
        json!({"name":"channel","label":"Channel","type":"string","expression":true,"showIf":{"legacySend":["true"]}}),
        json!({"name":"body","label":"JSON payload","type":"code","expression":true,"default":"{}","showIf":{"legacySend":["true"]}}),
        json!({"name":"query","label":"Query parameters","type":"keyValue","templateKeyValues":true,"expression":true,"showIf":{"legacySend":["true"]}}),
        select(
            "channelType",
            "Channel type",
            &[
                ("text", "Text"),
                ("voice", "Voice"),
                ("category", "Category"),
            ],
            json!({"resource":["channel"],"channelOperation":["create"]}),
        ),
        select(
            "mode",
            "Response",
            &[("choice", "Choice"), ("text", "Text")],
            wait.clone(),
        ),
        select(
            "timeoutMode",
            "Timeout action",
            &[("set", "Set"), ("clear", "Clear")],
            json!({"resource":["member"],"memberOperation":["timeout"]}),
        ),
    ];
    for (name, label, show) in [
        (
            "channelId",
            "Channel ID",
            json!({"resource":["message","channel"],"discordAction":["message.send","message.wait","message.get","message.list","message.react","message.delete","channel.get","channel.update","channel.delete"]}),
        ),
        (
            "serverId",
            "Server ID",
            json!({"discordAction":["channel.list","channel.create","member.list","member.kick","member.ban","member.unban","member.timeout","member.addRole","member.removeRole"]}),
        ),
        ("name", "Name", edit.clone()),
        (
            "parentId",
            "Parent category ID",
            json!({"discordAction":["channel.create","channel.update"],"channelType":["voice","text"]}),
        ),
        (
            "topic",
            "Topic",
            json!({"discordAction":["channel.create","channel.update"],"channelType":["text"]}),
        ),
        (
            "messageId",
            "Message ID",
            json!({"resource":["message"],"operation":["get","delete","react"]}),
        ),
        (
            "replyId",
            "Reply to message ID",
            json!({"resource":["message"],"operation":["send"]}),
        ),
        (
            "emoji",
            "Emoji",
            json!({"resource":["message"],"operation":["react"]}),
        ),
        (
            "content",
            "Content or prompt",
            json!({"resource":["message"],"operation":["send","wait"]}),
        ),
        ("responderId", "Responder ID", wait.clone()),
        (
            "userId",
            "User ID",
            json!({"resource":["member"],"memberOperation":["kick","ban","unban","timeout","addRole","removeRole"]}),
        ),
        (
            "roleId",
            "Role ID",
            json!({"resource":["member"],"memberOperation":["addRole","removeRole"]}),
        ),
        (
            "before",
            "Before message ID",
            json!({"resource":["message"],"operation":["list"]}),
        ),
        (
            "after",
            "After user ID",
            json!({"resource":["member"],"memberOperation":["list"]}),
        ),
        (
            "reason",
            "Audit reason",
            json!({"discordAction":["message.delete","channel.create","channel.update","channel.delete","member.kick","member.ban","member.unban","member.timeout","member.addRole","member.removeRole"]}),
        ),
    ] {
        fields.push(json!({"name":name,"label":label,"type":if name=="content"{"text"}else{"string"},"expression":true,"showIf":show}));
    }
    for (name, label, default, show) in [
        (
            "limit",
            "Page size (1–100)",
            25,
            json!({"discordAction":["message.list","member.list"]}),
        ),
        ("minutes", "Response timeout (minutes)", 1440, wait),
        (
            "seconds",
            "Duration (seconds)",
            60,
            json!({"resource":["member"],"memberOperation":["timeout"],"timeoutMode":["set"]}),
        ),
        (
            "deleteSeconds",
            "Delete recent messages (seconds)",
            0,
            json!({"resource":["member"],"memberOperation":["ban"]}),
        ),
    ] {
        fields.push(
            json!({"name":name,"label":label,"type":"number","default":default,"showIf":show}),
        );
    }
    for (name, label) in [
        ("detach", "Detach from category"),
        ("clearTopic", "Clear topic"),
    ] {
        fields.push(json!({"name":name,"label":label,"type":"boolean","showIf":update}));
    }
    for field in &mut fields {
        if !matches!(
            field["name"].as_str(),
            Some("baseUrl" | "legacySend" | "body" | "query" | "channel")
        ) {
            field["showIf"]["legacySend"] = json!(["false"]);
        }
        if field["expression"] != true {
            field["runtimeExpression"] = json!(false);
        }
    }
    json!({"signedResponse":true,"fields":fields})
}
