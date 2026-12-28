use serde_json::{Value, json};
use wormation_plugin_sdk::guest_v3::{self as api, *};

mod bot;
mod message;
mod schema;
mod webhook;

const BASE: &str = "https://discord.com";
const BOT: &str = "discord.bot";
const WEBHOOK: &str = "discord.webhook";
const APPROVAL_LINK: &str = "discord.approval_link";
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
                "Send notifications and manage Discord servers and conversations.",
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
                APPROVAL_LINK,
                "Discord Approval Link",
                "Post one review link for the batch and forward the original items. Connect Approval next to collect the decision.",
                vec![Expressions, Batch, Http],
                schema::approval_link(),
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
        let split = kind == BOT && split_results(&cfg)?;
        if kind == BOT {
            bot::validate(&cfg, total).map_err(NodeError::Config)?;
        }
        if kind == BOT && total > 16 {
            return Err(NodeError::Config(
                "Discord bot accepts at most 16 inputs".into(),
            ));
        }
        if ctx.resumed {
            return Err(NodeError::Execution("Unexpected Discord resumption".into()));
        }
        if kind == APPROVAL_LINK {
            // Approval covers the whole batch. Only the first window sends.
            if offset == 0 && !items.is_empty() {
                bot::approval_link::send(&cfg, &ctx.run_id)?;
            }
            return Ok(NodeResult::Output(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| output(item.to_string(), source(offset + i as u32)))
                    .collect(),
            ));
        }
        let mut rows = Vec::new();
        // The bot receives all inputs in one invocation. The webhook emits
        // one bounded ID receipt per input across windows (at most 1,024).
        let mut budget = bot::SplitBudget::default();
        for i in 0..items.len() {
            let origin = source(offset + i as u32);
            let result = match kind.as_str() {
                BOT => match bot::execute(&cfg, &origin) {
                    Ok(page) if split => {
                        bot::split(&cfg, page, origin, &mut budget, &mut rows)
                            .map_err(NodeError::Execution)?;
                        continue;
                    }
                    result => result.map(|value| value.to_string()),
                },
                WEBHOOK => webhook::send(&cfg, &origin),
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
