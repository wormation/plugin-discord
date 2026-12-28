use super::{BASE, Input, Method, Request, Url, dispatch, json, valid_id};
use crate::{ExecutionMetadata, NodeError, Value, execution_metadata, source};

fn review_url(metadata: &ExecutionMetadata, run_id: &str) -> Result<Url, String> {
    let invalid = "Configure WORMATION_PUBLIC_BASE_URL with the Admin UI origin on all workers";
    let base = metadata.admin_ui_url.as_deref().ok_or(invalid)?;
    let mut url = Url::parse(base).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https") || url.origin().ascii_serialization() != base {
        return Err(invalid.into());
    }
    if run_id.is_empty() {
        return Err("Missing Wormation run ID".into());
    }
    url.set_path("/approvals");
    url.query_pairs_mut().append_pair("run", run_id);
    if url.as_str().len() > 512 {
        return Err("Discord link buttons accept URLs up to 512 characters".into());
    }
    Ok(url)
}

fn request(cfg: &Value, metadata: &ExecutionMetadata, run_id: &str) -> Result<Request, String> {
    let channel = cfg["channelId"]
        .as_str()
        .map(str::trim)
        .filter(|s| valid_id(s))
        .ok_or(
            "Invalid Discord channel ID. Use Copy Channel ID in Discord and paste only the digits.",
        )?;
    let link = review_url(metadata, run_id)?;
    let input = Input {
        cfg,
        source: Some(&source(0)),
    };
    let title = if cfg.get("title").is_some() {
        input.text("title", 256)?
    } else {
        "Approval requested".into()
    };
    if title.trim().is_empty() {
        return Err("Enter a title for the approval request".into());
    }
    let mut embed = json!({"title":title,"color":0x5865f2});
    let description = input.text("description", 4096)?;
    if !description.trim().is_empty() {
        embed["description"] = json!(description);
    }
    // A style 5 button opens a URL. It has no interaction ID or callback.
    let body = json!({
        "embeds":[embed],
        "allowed_mentions":{"parse":[]},
        "components":[{"type":1,"components":[
            {"type":2,"style":5,"label":"Review in Wormation","url":link.as_str()}
        ]}]
    });
    Ok(Request {
        resource: "message".into(),
        op: "send".into(),
        method: Method::POST,
        url: Url::parse(&format!("{BASE}/api/v10/channels/{channel}/messages")).unwrap(),
        body,
        ids: json!({"channelId":channel}),
        reason: String::new(),
        limit: 0,
        files: Vec::new(),
    })
}

pub(crate) fn send(cfg: &Value, run_id: &str) -> Result<(), NodeError> {
    let metadata = execution_metadata(&source(0)).map_err(NodeError::Execution)?;
    let request = request(cfg, &metadata, run_id).map_err(NodeError::Config)?;
    dispatch(&request).map_err(|e| {
        NodeError::Execution(format!(
            "Discord Approval Link: {e}; check the channel before retrying"
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> ExecutionMetadata {
        ExecutionMetadata {
            admin_ui_url: Some("http://localhost:5173".into()),
            manual: true,
            timezone: "UTC".into(),
        }
    }

    #[test]
    fn link_button_only_navigates() {
        let cfg = json!({"channelId":"123","wormationUrl":"https://untrusted.example"});
        let r = request(&cfg, &metadata(), "abc").unwrap();
        assert_eq!(
            r.url.as_str(),
            "https://discord.com/api/v10/channels/123/messages"
        );
        assert_eq!(r.body["embeds"][0]["title"], "Approval requested");
        assert!(r.body["embeds"][0].get("description").is_none());
        assert_eq!(r.body["allowed_mentions"], json!({"parse":[]}));
        assert_eq!(
            r.body["components"][0]["components"],
            json!([{
                "type":2, "style":5, "label":"Review in Wormation",
                "url":"http://localhost:5173/approvals?run=abc"
            }])
        );
        assert_eq!(
            review_url(
                &ExecutionMetadata {
                    admin_ui_url: Some("https://example.org".into()),
                    ..metadata()
                },
                "a&b"
            )
            .unwrap()
            .as_str(),
            "https://example.org/approvals?run=a%26b"
        );
    }

    #[test]
    fn trims_pasted_channel_id_without_losing_digits() {
        let cfg = json!({"channelId":" 1586157564238758068\t\n"});
        let r = request(&cfg, &metadata(), "abc").unwrap();
        assert_eq!(r.ids["channelId"], "1586157564238758068");
        assert_eq!(
            r.url.path(),
            "/api/v10/channels/1586157564238758068/messages"
        );
    }

    #[test]
    fn rejects_invalid_settings_before_dispatch() {
        for base in [
            "",
            "ftp://example.org",
            "https://user:token@example.org",
            "https://example.org?token=x",
            "https://example.org/#path",
            "https://example.org/{{ $json.data }}",
        ] {
            assert!(
                review_url(
                    &ExecutionMetadata {
                        admin_ui_url: Some(base.into()),
                        ..metadata()
                    },
                    "run"
                )
                .is_err()
            );
        }
        assert!(
            review_url(
                &ExecutionMetadata {
                    admin_ui_url: None,
                    ..metadata()
                },
                "run"
            )
            .is_err()
        );
        assert!(review_url(&metadata(), "").is_err());
        assert!(review_url(&metadata(), &"a".repeat(512)).is_err());
        for (field, value) in [
            ("channelId", json!("  ")),
            ("channelId", json!("12 34")),
            ("channelId", json!("1/messages")),
            ("title", json!(" ")),
            ("title", json!("😀".repeat(129))),
            ("description", json!("A".repeat(4097))),
        ] {
            let mut cfg = json!({"channelId":"123"});
            cfg[field] = value;
            assert!(request(&cfg, &metadata(), "run").is_err());
        }
    }
}
