use serde_json::{Value, json};
use wormation_plugin_sdk::guest_v3::{self as api, *};

mod bot;
mod legacy;
mod message;
mod schema;
mod webhook;

const BASE: &str = "https://discord.com";
const BOT: &str = "discord.bot";
const WEBHOOK: &str = "discord.webhook";
const APPROVAL: &str = "discord.approval";
const MESSAGE: &str = "Please review this workflow request.";
struct Discord;

impl api::exports::wormation::node::node::Guest for Discord {
    fn descriptors() -> Vec<Descriptor> {
        use Capability::*;
        let descriptor =
            |kind: &str, name: &str, description: &str, requires, schema: Value| Descriptor {
                kind: kind.into(),
                display_name: name.into(),
                category: "Integrations".into(),
                description: description.into(),
                icon: "brand:discord".into(),
                inputs: vec!["main".into()],
                outputs: vec!["main".into()],
                dynamic_outputs: false,
                automatic_retry: false,
                requires,
                config_schema: schema.to_string(),
            };
        vec![
            descriptor(
                BOT,
                "Discord",
                "Send notifications, manage Discord servers and conversations, or wait for a response.",
                vec![Expressions, Clock, Http],
                schema::fields(),
            ),
            descriptor(
                WEBHOOK,
                "Discord Webhook",
                "Send messages, embeds and attachments without a bot.",
                vec![Expressions, Batch, Http],
                schema::webhook(),
            ),
            descriptor(
                APPROVAL,
                "Discord Approval Request",
                "Send Approve and Reject buttons for an Approval in this run.",
                vec![Expressions, Approval],
                json!({"fields":[
                    {"name":"channelId","label":"Channel ID","type":"string","required":true,"runtimeExpression":false},
                    {"name":"approvalNodeId","label":"Approval node ID","type":"string","required":true,"runtimeExpression":false},
                    {"name":"message","label":"Message","type":"text","default":MESSAGE,"expression":true}
                ]}),
            ),
        ]
    }
    fn output_ports(_: String, _: String) -> Vec<String> {
        vec!["main".into()]
    }
    fn execute(kind: String, ctx: Context) -> Result<NodeResult, NodeError> {
        let cfg: Value = serde_json::from_str(&ctx.config)
            .map_err(|_| NodeError::Config("Invalid configuration".into()))?;
        if kind != WEBHOOK
            && cfg.get("baseUrl").is_some_and(|v| {
                v.as_str()
                    .is_none_or(|s| s.trim().trim_end_matches('/') != BASE)
            })
        {
            return Err(NodeError::Config(
                "Use https://discord.com for Discord".into(),
            ));
        }
        let items: Vec<Value> = serde_json::from_str(
            ctx.inputs
                .iter()
                .find(|p| p.port == "main")
                .map_or("[]", |p| &p.items),
        )
        .map_err(|_| NodeError::Config("Invalid input".into()))?;
        let (offset, total) = ctx
            .batch
            .map_or((0, items.len() as u32), |b| (b.offset, b.total));
        let legacy = cfg["legacySend"] == true;
        let split = kind == BOT && !legacy && split_results(&cfg)?;
        if kind == BOT && !legacy && bot::validate(&cfg, total).map_err(NodeError::Config)? {
            return bot::wait(&cfg, source(0)).map_err(NodeError::Execution);
        }
        if kind == BOT && total > 16 {
            return Err(NodeError::Config(
                "Discord bot accepts at most 16 inputs".into(),
            ));
        }
        if ctx.resumed {
            return Err(NodeError::Execution("Unexpected Discord resumption".into()));
        }
        if kind == APPROVAL && !items.is_empty() {
            let target = cfg["approvalNodeId"].as_str().unwrap_or_default();
            if target.trim().is_empty()
                || target.len() > 512
                || target.contains("{{")
                || !valid_id(cfg["channelId"].as_str().unwrap_or_default())
            {
                return Err(NodeError::Config(
                    "Select a fixed channel and Approval node".into(),
                ));
            }
            let message = if cfg["message"].is_string() {
                legacy::text(&render("message", &source(0)).map_err(NodeError::Execution)?)
            } else {
                MESSAGE.into()
            };
            host::notify_approval(
                &approval(&message)
                    .map_err(NodeError::Execution)?
                    .to_string(),
            )
            .map_err(NodeError::Execution)?;
        }
        let mut rows = Vec::new();
        // The bot receives all inputs in one invocation. Only the webhook is
        // windowed; it emits one bounded ID receipt per input (at most 1,024).
        let mut budget = bot::SplitBudget::default();
        for (i, item) in items.into_iter().enumerate() {
            let origin = source(offset + i as u32);
            let result = match kind.as_str() {
                BOT if legacy => legacy::execute(&cfg, &origin),
                BOT => match bot::execute(&cfg, &origin) {
                    Ok(page) if split => {
                        bot::split(&cfg, page, origin, &mut budget, &mut rows)
                            .map_err(NodeError::Execution)?;
                        continue;
                    }
                    result => result.map(|value| value.to_string()),
                },
                WEBHOOK => webhook::send(&cfg, &origin),
                APPROVAL => Ok(item.to_string()),
                _ => return Err(NodeError::Config("Unknown Discord kind".into())),
            };
            match result {
                Ok(item) => rows.push(output(item, origin)),
                Err(e) if kind == WEBHOOK => {
                    return Err(NodeError::Execution(format!(
                        "Discord Webhook item {}: {e}; check the channel before retrying to avoid duplicate messages",
                        origin.index
                    )));
                }
                Err(message) => {
                    rows.push(Outcome::Failure(ItemError { origin, message }));
                    if !ctx.collect_item_errors {
                        break;
                    }
                }
            }
        }
        Ok(NodeResult::Output(rows))
    }
}
api::export_v3!(Discord with_types_in api);

fn split_results(cfg: &Value) -> Result<bool, NodeError> {
    match cfg.get("splitResults") {
        None => Ok(true),
        Some(Value::Bool(value)) => Ok(*value),
        _ => Err(NodeError::Config("splitResults must be a boolean".into())),
    }
}

fn source(index: u32) -> Source {
    Source {
        port: "main".into(),
        index,
    }
}
fn output(item: String, origin: Source) -> Outcome {
    Outcome::Item(OutputItem {
        port: "main".into(),
        item,
        origin: Some(origin),
    })
}
fn valid_id(id: &str) -> bool {
    !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok()
}
fn render(field: &str, source: &Source) -> Result<Value, String> {
    serde_json::from_str(&host::render(field, source)?).map_err(|_| format!("Invalid {field}"))
}
fn request(url: &str, body: Value) -> host::HttpRequest {
    let mut headers = vec![("Accept".into(), "application/json".into())];
    let body = (body != json!({})).then(|| {
        headers.push(("Content-Type".into(), "application/json".into()));
        body.to_string().into_bytes()
    });
    host::HttpRequest {
        method: "POST".into(),
        url: url.into(),
        headers,
        body,
        timeout_ms: 30000,
        max_response_bytes: 2 * 1024 * 1024,
    }
}
fn approval(message: &str) -> Result<Value, String> {
    if message.trim().is_empty() || message.encode_utf16().count() > 2000 {
        return Err("enter a Discord message of 1–2000 characters".into());
    }
    Ok(json!({"content":message,"allowed_mentions":{"parse":[]},
    "components":[{"type":1,"components":[
        {"type":2,"style":3,"label":"Approve","custom_id":{"$approval":"approve"}},
        {"type":2,"style":4,"label":"Reject","custom_id":{"$approval":"reject"}}
    ]}]}))
}

#[test]
fn approval_uses_host_actions_and_utf16_limit() {
    let value = approval(&"📝".repeat(1000)).unwrap();
    assert_eq!(value["allowed_mentions"], json!({"parse":[]}));
    let buttons = &value["components"][0]["components"];
    assert_eq!(buttons[0]["custom_id"], json!({"$approval":"approve"}));
    assert_eq!(buttons[1]["custom_id"], json!({"$approval":"reject"}));
    assert!(approval(&"📝".repeat(1001)).is_err());
    assert!(approval("  ").is_err());
}

#[test]
fn split_is_a_static_opt_out() {
    let schema = schema::fields();
    let field = schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "splitResults")
        .unwrap();
    assert_eq!(field["default"], true);
    assert_eq!(field["runtimeExpression"], false);
    assert_eq!(field["widget"], "checkbox");
    assert!(split_results(&json!({})).unwrap());
    assert!(split_results(&json!({"splitResults":true})).unwrap());
    assert!(!split_results(&json!({"splitResults":false})).unwrap());
    for invalid in [json!(null), json!("false"), json!(0), json!([]), json!({})] {
        assert!(matches!(
            split_results(&json!({"splitResults":invalid})),
            Err(NodeError::Config(_))
        ));
    }
}
