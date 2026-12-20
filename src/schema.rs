use super::bot::resources::RESOURCES;
use serde_json::{Value, json};

fn input(name: &str, label: &str, kind: &str, show: Value) -> Value {
    let mut field = json!({"name":name,"label":label,"type":kind,"showIf":show});
    if matches!(kind, "string" | "text" | "code") {
        field["expression"] = json!(true);
    } else {
        field["runtimeExpression"] = json!(false);
    }
    field
}

fn rich(fields: &mut Vec<Value>, webhook: bool) {
    let show = if webhook {
        json!({})
    } else {
        json!({"resource":["message"],"operation":["send","edit","dm","wait","poll"]})
    };
    for (name, label, kind) in [
        ("embedTitle", "Embed title", "string"),
        ("embedDescription", "Embed description", "text"),
        ("embedUrl", "Embed link", "string"),
        ("embedImage", "Embed image URL", "string"),
        ("embedFooter", "Embed footer", "string"),
        (
            "embeds",
            "Additional embeds (JSON array, up to 10 total)",
            "code",
        ),
        (
            "mentionUsers",
            "Allow mentions of these user IDs (comma-separated)",
            "string",
        ),
        (
            "mentionRoles",
            "Allow mentions of these role IDs (comma-separated)",
            "string",
        ),
    ] {
        fields.push(input(name, label, kind, show.clone()));
    }
    fields.push(select(
        "embedColor",
        "Embed color",
        &[
            ("", "Default"),
            ("57F287", "Success"),
            ("FEE75C", "Warning"),
            ("ED4245", "Error"),
            ("5865F2", "Information"),
        ],
        show,
    ));
    for (name, label, kind, ops) in [
        (
            "silent",
            "Suppress push notifications",
            "boolean",
            json!(["send", "dm", "poll", "wait"]),
        ),
        (
            "files",
            "Files (JSON array of name and base64)",
            "code",
            json!(["send", "dm"]),
        ),
    ] {
        fields.push(input(
            name,
            label,
            kind,
            if webhook {
                json!({})
            } else {
                json!({"resource":["message"],"operation":ops})
            },
        ));
    }
}

pub(super) fn webhook() -> Value {
    let mut fields = vec![
        input("message", "Message", "text", json!({})),
        input("username", "Webhook username", "string", json!({})),
        input("avatarUrl", "Avatar URL", "string", json!({})),
    ];
    rich(&mut fields, true);
    fields.push(input(
        "includeMetadata",
        "Include operation metadata",
        "boolean",
        json!({}),
    ));
    fields.push(input(
        "linkServerId",
        "Server ID for message link",
        "string",
        json!({"includeMetadata":["true"]}),
    ));
    json!({"fields":fields})
}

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
                ("edit", "Edit own message"),
                ("pin", "Pin"),
                ("unpin", "Unpin"),
                ("removeReaction", "Remove own reaction"),
                ("reactions", "List users reacting"),
                ("publish", "Publish announcement"),
                ("dm", "Direct message"),
                ("poll", "Create poll"),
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
                ("setPermission", "Set permission overwrite"),
                ("deletePermission", "Delete permission overwrite"),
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
                ("get", "Get"),
                ("search", "Search"),
                ("nickname", "Set or clear nickname"),
            ],
            member,
        ),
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
    for resource in RESOURCES {
        fields[0]["options"]
            .as_array_mut()
            .unwrap()
            .push(json!({"value":resource.key,"label":resource.label}));
        fields.push(select(
            resource.field,
            "Operation",
            resource.actions,
            json!({"resource":[resource.key]}),
        ));
    }
    for (name, label, show) in [
        (
            "channelId",
            "Channel ID",
            json!({"discordAction":["message.send","message.wait","message.get","message.list","message.react","message.delete","message.edit","message.pin","message.unpin","message.removeReaction","message.reactions","message.publish","message.poll","channel.get","channel.update","channel.delete","channel.setPermission","channel.deletePermission"]}),
        ),
        (
            "serverId",
            "Server ID",
            json!({"discordAction":["channel.list","channel.create","member.list","member.kick","member.ban","member.unban","member.timeout","member.addRole","member.removeRole","member.get","member.search","member.nickname"]}),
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
            json!({"resource":["message"],"operation":["get","delete","react","edit","pin","unpin","removeReaction","reactions","publish"]}),
        ),
        (
            "replyId",
            "Reply to message ID",
            json!({"resource":["message"],"operation":["send"]}),
        ),
        (
            "emoji",
            "Emoji",
            json!({"resource":["message"],"operation":["react","removeReaction","reactions"]}),
        ),
        (
            "content",
            "Content or prompt",
            json!({"resource":["message"],"operation":["send","wait","edit","dm","poll"]}),
        ),
        ("responderId", "Responder ID", wait.clone()),
        (
            "userId",
            "User ID",
            json!({"discordAction":["member.kick","member.ban","member.unban","member.timeout","member.addRole","member.removeRole","member.get","member.nickname","message.dm"]}),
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
            json!({"discordAction":["member.list","message.reactions"]}),
        ),
        ("reason", "Audit reason", json!({})),
    ] {
        fields.push(json!({"name":name,"label":label,"type":if name=="content"{"text"}else{"string"},"expression":true,"showIf":show}));
    }
    for (name, label, default, show) in [
        (
            "limit",
            "Page size (1–100)",
            25,
            json!({"discordAction":["message.list","member.list","message.reactions","member.search"]}),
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
    let poll = json!({"resource":["message"],"operation":["poll"]});
    for (name, label, kind, show) in [
        (
            "queryText",
            "Username or nickname prefix",
            "string",
            json!({"resource":["member"],"memberOperation":["search"]}),
        ),
        (
            "nickname",
            "Nickname",
            "string",
            json!({"resource":["member"],"memberOperation":["nickname"]}),
        ),
        (
            "clearNickname",
            "Clear nickname",
            "boolean",
            json!({"resource":["member"],"memberOperation":["nickname"]}),
        ),
        (
            "overwriteId",
            "Role or member ID",
            "string",
            json!({"resource":["channel"],"channelOperation":["setPermission","deletePermission"]}),
        ),
        ("question", "Poll question", "string", poll.clone()),
        ("answers", "Answers (one per line)", "text", poll.clone()),
        (
            "multiple",
            "Allow multiple answers",
            "boolean",
            poll.clone(),
        ),
        (
            "yesLabel",
            "Yes button label",
            "string",
            json!({"resource":["message"],"operation":["wait"],"mode":["choice"]}),
        ),
        (
            "noLabel",
            "No button label",
            "string",
            json!({"resource":["message"],"operation":["wait"],"mode":["choice"]}),
        ),
        (
            "openLabel",
            "Response button label",
            "string",
            json!({"resource":["message"],"operation":["wait"],"mode":["text"]}),
        ),
        (
            "guildId",
            "Server ID (for threads: list only; servers: get only)",
            "string",
            json!({"resource":["server","role","emoji","event","ban","thread"]}),
        ),
        (
            "objectId",
            "Target ID (role, thread, emoji, event or banned user)",
            "string",
            json!({"resource":["role","thread","emoji","event","ban"]}),
        ),
        (
            "parentChannelId",
            "Parent channel ID for creation or invite list",
            "string",
            json!({"resource":["forum","thread","invite"]}),
        ),
        (
            "forumContent",
            "Post content",
            "text",
            json!({"resource":["forum"]}),
        ),
        (
            "fromMessageId",
            "Start from message ID (optional)",
            "string",
            json!({"resource":["thread"],"threadOperation":["create"]}),
        ),
        (
            "inviteCode",
            "Invite code",
            "string",
            json!({"resource":["invite"],"inviteOperation":["get","delete"]}),
        ),
        (
            "pageAfter",
            "After ID (list only)",
            "string",
            json!({"resource":["ban","server"]}),
        ),
        (
            "options",
            "Operation options (JSON object, see README)",
            "code",
            json!({"resource":["role","thread","forum","invite","emoji","event","channel"]}),
        ),
        (
            "includeMetadata",
            "Include operation metadata and available message link",
            "boolean",
            json!({}),
        ),
        (
            "linkServerId",
            "Server ID for message link",
            "string",
            json!({"resource":["message"],"includeMetadata":["true"]}),
        ),
        (
            "splitResults",
            "Output one item per list entry",
            "boolean",
            json!({}),
        ),
    ] {
        fields.push(input(name, label, kind, show));
    }
    fields.push(json!({"name":"hours","label":"Poll duration (hours)","type":"number","default":24,"showIf":poll}));
    rich(&mut fields, false);
    for field in &mut fields {
        if field["name"] == "splitResults" {
            field["default"] = json!(true);
            field["widget"] = json!("checkbox");
            field["description"] = json!(
                "Lists, member searches and reacting users emit one item per entry. Turn off to keep the page and any nextBefore or nextAfter cursor."
            );
        }
        if matches!(
            field["name"].as_str(),
            Some(
                "serverId"
                    | "channelId"
                    | "userId"
                    | "guildId"
                    | "roleId"
                    | "objectId"
                    | "messageId"
                    | "parentChannelId"
                    | "linkServerId"
            )
        ) {
            field["placeholder"] = json!("123456789012345678");
            field["description"] = json!(
                "Enable Developer Mode in Discord and use Copy ID. Keep IDs as decimal strings."
            );
        }
        if field["name"] == "options" {
            field["description"] = json!(
                "Use Discord API field names, e.g. {\"name\":\"Support\"}. Manage Roles is required for role and permission changes. Manage Channels is required for channel changes."
            );
        }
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
