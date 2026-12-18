use super::*;
use std::collections::HashSet;

#[test]
fn schema_matches_every_operation() {
    let schema = crate::schema::fields();
    assert!(schema.to_string().len() <= 32768);
    let fields = schema["fields"].as_array().unwrap();
    let unique: HashSet<_> = fields.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(unique.len(), fields.len());
    let mut count = 0;
    for r in fields[0]["options"].as_array().unwrap() {
        let resource = r["value"].as_str().unwrap();
        let (field, default) = operation(resource).unwrap();
        let select = fields.iter().find(|f| f["name"] == field).unwrap();
        assert_eq!(select["default"], default);
        for choice in select["options"].as_array().unwrap() {
            let op = choice["value"].as_str().unwrap();
            let mut cfg = json!({"resource":resource,field:op,"serverId":"1","guildId":"1","channelId":"2","messageId":"3","parentChannelId":"2","objectId":"5","userId":"4","roleId":"5","responderId":"4","content":"ok","emoji":"👍","name":"Dev","nickname":"Dev","forumContent":"post","question":"Go?","answers":"yes\nno","queryText":"A","inviteCode":"abc","overwriteId":"5"});
            cfg["options"] = match (resource, op) {
                ("role", "create" | "update")
                | ("forum" | "thread", "create")
                | ("event", "update") => json!({"name":"Example"}),
                ("thread", "tags") => json!({"applied_tags":["1"]}),
                ("channel", "setPermission") => json!({"type":0,"allow":"0","deny":"1024"}),
                ("event", "create") => {
                    json!({"name":"Meeting","scheduled_start_time":"2030-01-01T10:00:00Z","entity_type":2,"privacy_level":2,"channel_id":"2"})
                }
                ("emoji", "create") => json!({"name":"dev","image":"data:image/png;base64,AA=="}),
                _ => json!({}),
            };
            let req = build(&cfg, None).unwrap_or_else(|e| panic!("{resource}.{op}: {e}"));
            assert_eq!(req.op, op);
            assert!(req.url.as_str().starts_with("https://discord.com/api/v10/"));
            count += 1;
        }
    }
    assert_eq!(count, 62);
}

#[test]
fn routes_and_audit() {
    for (cfg, method, path) in [
        (
            json!({"operation":"pin"}),
            "PUT",
            "channels/2/messages/pins/3",
        ),
        (
            json!({"operation":"unpin"}),
            "DELETE",
            "channels/2/messages/pins/3",
        ),
        (
            json!({"operation":"removeReaction","emoji":"ok:42"}),
            "DELETE",
            "channels/2/messages/3/reactions/ok%3A42/@me",
        ),
        (
            json!({"operation":"reactions","emoji":"👍","after":"5"}),
            "GET",
            "channels/2/messages/3/reactions/%F0%9F%91%8D?limit=25&after=5",
        ),
        (
            json!({"operation":"publish"}),
            "POST",
            "channels/2/messages/3/crosspost",
        ),
        (
            json!({"resource":"thread","threadOperation":"create","fromMessageId":"3","options":{"name":"Topic"}}),
            "POST",
            "channels/2/messages/3/threads",
        ),
        (
            json!({"resource":"member","memberOperation":"search","queryText":"x&y"}),
            "GET",
            "guilds/1/members/search?query=x%26y&limit=25",
        ),
        (
            json!({"resource":"role","roleOperation":"delete"}),
            "DELETE",
            "guilds/1/roles/4",
        ),
        (
            json!({"resource":"server","pageAfter":"8"}),
            "GET",
            "users/@me/guilds?after=8&limit=100",
        ),
        (
            json!({"resource":"event","eventOperation":"update","options":{"name":"Meeting"}}),
            "PATCH",
            "guilds/1/scheduled-events/4",
        ),
    ] {
        let mut data = json!({"guildId":"1","serverId":"1","channelId":"2","parentChannelId":"2","messageId":"3","objectId":"4","reason":"audit"});
        data.as_object_mut()
            .unwrap()
            .extend(cfg.as_object().unwrap().clone());
        let req = build(&data, None).unwrap();
        assert_eq!(req.method, method);
        assert_eq!(req.url.as_str(), format!("{BASE}/api/v10/{path}"));
        if method == "GET" {
            assert!(req.reason.is_empty())
        }
    }
}

#[test]
fn safe_embeds_polls_and_files() {
    let r=build(&json!({"operation":"edit","channelId":"2","messageId":"3","embedTitle":"Release","embedColor":"57F287","mentionUsers":"4, 5","silent":true}),None).unwrap();
    assert_eq!(
        r.body,
        json!({"embeds":[{"title":"Release","color":0x57F287}],"allowed_mentions":{"parse":[],"replied_user":false,"users":["4","5"]}})
    );
    let poll=build(&json!({"operation":"poll","channelId":"2","question":"When?","answers":"Now\nLater","multiple":true}),None).unwrap();
    assert_eq!(
        poll.body["poll"]["answers"][1]["poll_media"]["text"],
        "Later"
    );
    let r = build(
        &json!({"channelId":"2","files":[{"name":"log.txt","base64":"YWJj"}]}),
        None,
    )
    .unwrap();
    let req = message::request(r.url.as_str(), r.body, r.files).unwrap();
    let bytes = String::from_utf8(req.body.unwrap()).unwrap();
    assert!(bytes.contains("name=\"files[0]\"; filename=\"log.txt\""));
    assert!(bytes.contains("\r\n\r\nabc\r\n--"));
}

#[test]
fn invalid_settings_fail_before_writes() {
    for cfg in [
        json!({"channelId":"2","content":"@everyone","mentionRoles":"everyone"}),
        json!({"channelId":"2","files":[{"name":"x\r\n","base64":"AA=="}]}),
        json!({"channelId":"2","embeds":[{"description":"a".repeat(4000)},{"description":"b".repeat(2001)}]}),
        json!({"channelId":"2","operation":"poll","question":"?","answers":"one"}),
        json!({"resource":"invite","inviteCode":"../users"}),
        json!({"resource":"thread","threadOperation":"tags","objectId":"4","options":{"applied_tags":["0"]}}),
        json!({"resource":"role","roleOperation":"update","guildId":"1","objectId":"4","options":{"bogus":true}}),
        json!({"resource":"channel","channelOperation":"update","channelId":"2","options":{"rate_limit_per_user":21601}}),
    ] {
        assert!(validate(&cfg, 1).is_err(), "{cfg}")
    }
}

#[test]
fn validate_lists_and_preserve_order() {
    let cfg = json!({"resource":"role","guildId":"1"});
    let req = build(&cfg, None).unwrap();
    let reply = |v: Value| host::HttpResponse {
        status: 200,
        body: v.to_string().into_bytes(),
        headers: vec![],
    };
    let result = response(&req, reply(json!([{"id":"7"},{"id":"6"}]))).unwrap();
    assert_eq!(
        split(&cfg, result.to_string()).unwrap(),
        vec![r#"{"id":"7"}"#, r#"{"id":"6"}"#]
    );
    assert!(response(&req, reply(json!([{"id":"0"}]))).is_err());
}
