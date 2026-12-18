use super::{Source, host, render, valid_id};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

pub struct Input<'a> {
    pub cfg: &'a Value,
    pub source: Option<&'a Source>,
}

pub fn url(s: &str) -> Result<(), String> {
    url::Url::parse(s)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .map(|_| ())
        .ok_or_else(|| "Expected an HTTP(S) URL".into())
}

fn check_text(v: &Value, max: usize) -> Result<usize, String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.encode_utf16().count())
        .filter(|&n| n <= max)
        .ok_or_else(|| format!("Expected nonblank text up to {max} UTF-16 units"))
}

fn validate_embeds(embeds: &[Value]) -> Result<(), String> {
    let mut total = 0;
    for e in embeds {
        if e.as_object().is_none_or(|o| o.is_empty()) {
            return Err("Expected embed objects".into());
        }
        for (ptr, max) in [
            ("/title", 256),
            ("/description", 4096),
            ("/footer/text", 2048),
            ("/author/name", 256),
        ] {
            if let Some(v) = e.pointer(ptr) {
                total += check_text(v, max)?;
            }
        }
        if let Some(fields) = e.get("fields") {
            for f in fields
                .as_array()
                .filter(|a| a.len() <= 25)
                .ok_or("Expected up to 25 embed fields")?
            {
                total += check_text(&f["name"], 256)? + check_text(&f["value"], 1024)?;
            }
        }
        if let Some(c) = e.get("color")
            && c.as_u64().is_none_or(|n| n > 0xffffff)
        {
            return Err("Invalid embed color".into());
        }
    }
    if embeds.len() > 10 || total > 6000 {
        return Err("Maximum 10 embeds and 6,000 total text units".into());
    }
    Ok(())
}

pub type Files = Vec<(String, Vec<u8>)>;

impl Input<'_> {
    pub fn deferred(&self, field: &str) -> bool {
        self.source.is_none() && self.cfg[field].as_str().is_some_and(|s| s.contains("{{"))
    }
    fn value(&self, field: &str) -> Result<Value, String> {
        if let Some(source) = self.source
            && self.cfg[field].as_str().is_some_and(|s| s.contains("{{"))
        {
            return render(field, source);
        }
        Ok(self.cfg[field].clone())
    }
    pub fn text(&self, key: &str, max: usize) -> Result<String, String> {
        if self.deferred(key) {
            return Ok("1".into());
        }
        if self.cfg.get(key).is_none() {
            return Ok(String::new());
        }
        self.value(key)?
            .as_str()
            .filter(|s| s.encode_utf16().count() <= max)
            .map(String::from)
            .ok_or_else(|| format!("Invalid {key} (maximum {max} UTF-16 units)"))
    }
    pub fn data(&self, key: &str, default: Value) -> Result<Value, String> {
        if self.deferred(key) || self.cfg.get(key).is_none() {
            return Ok(default);
        }
        match self.value(key)? {
            Value::String(s) if s.trim().is_empty() => Ok(default),
            Value::String(s) => {
                serde_json::from_str(&s).map_err(|_| format!("Invalid JSON in {key}"))
            }
            v => Ok(v),
        }
    }
    pub fn files(&self) -> Result<Files, String> {
        let files = self.data("files", json!([]))?;
        let mut total = 0;
        files
            .as_array()
            .filter(|a| a.len() <= 10)
            .ok_or("Expected up to 10 files")?
            .iter()
            .map(|f| {
                let name = f["name"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 200
                            && !s.starts_with('.')
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
                    })
                    .ok_or("Invalid attachment filename")?;
                let bytes = STANDARD
                    .decode(f["base64"].as_str().ok_or("Missing base64 file data")?)
                    .map_err(|_| "Invalid base64 file data")?;
                total += bytes.len();
                if total > 2 * 1024 * 1024 {
                    return Err("Files exceed 2 MiB".into());
                }
                Ok((name.into(), bytes))
            })
            .collect()
    }
    pub fn payload(&self, op: &str) -> Result<Value, String> {
        let webhook = op == "webhook";
        let mut body = json!({"allowed_mentions":{"parse":[]}});
        if !webhook {
            body["allowed_mentions"]["replied_user"] = json!(false);
        }
        let content = self.text(if webhook { "message" } else { "content" }, 2000)?;
        if !content.trim().is_empty() {
            body["content"] = json!(content);
        }
        let mut embeds = self.data("embeds", json!([]))?;
        let list = embeds.as_array_mut().ok_or("Expected an array of embeds")?;
        let mut embed = json!({});
        for (key, name, max) in [
            ("embedTitle", "title", 256),
            ("embedDescription", "description", 4096),
            ("embedUrl", "url", 2048),
            ("embedImage", "image", 2048),
            ("embedFooter", "footer", 2048),
        ] {
            let s = self.text(key, max)?;
            if s.is_empty() {
                continue;
            }
            if matches!(name, "url" | "image") && !self.deferred(key) {
                url(&s)?;
            }
            embed[name] = match name {
                "image" => json!({"url":s}),
                "footer" => json!({"text":s}),
                _ => json!(s),
            };
        }
        if embed != json!({}) {
            if let Some(c) = self.cfg["embedColor"].as_str().filter(|v| !v.is_empty()) {
                embed["color"] = json!(
                    u32::from_str_radix(c.trim_start_matches('#'), 16)
                        .map_err(|_| "Invalid color")?
                );
            }
            list.insert(0, embed);
        }
        validate_embeds(list)?;
        if !list.is_empty() {
            body["embeds"] = embeds;
        }
        for (key, name) in [("mentionUsers", "users"), ("mentionRoles", "roles")] {
            let raw = self.text(key, 2200)?;
            if raw.is_empty() {
                continue;
            }
            let ids: Vec<_> = raw.split(',').map(str::trim).collect();
            if ids.len() > 100 || ids.iter().any(|id| !valid_id(id)) {
                return Err(format!("Invalid {key}"));
            }
            body["allowed_mentions"][name] = json!(ids);
        }
        if op != "edit" && self.cfg["silent"] == true {
            body["flags"] = json!(4096);
        }
        if op == "poll" {
            let question = self.text("question", 300)?;
            check_text(&json!(question), 300)?;
            let answers = self.text("answers", 560)?;
            let answers: Vec<_> = answers
                .lines()
                .map(str::trim)
                .map(|s| json!({"poll_media":{"text":s}}))
                .collect();
            if !self.deferred("answers")
                && (!(2..=10).contains(&answers.len())
                    || answers
                        .iter()
                        .any(|a| check_text(&a["poll_media"]["text"], 55).is_err()))
            {
                return Err("Supply 2–10 answers of up to 55 characters".into());
            }
            let hours = self
                .cfg
                .get("hours")
                .map_or(Some(24), Value::as_u64)
                .filter(|n| (1..=768).contains(n))
                .ok_or("Invalid poll duration")?;
            body["poll"] = json!({"question":{"text":question},"answers":answers,"duration":hours,"allow_multiselect":self.cfg["multiple"]==true,"layout_type":1});
        }
        if body.get("content").is_none()
            && body.get("embeds").is_none()
            && !self.deferred("embeds")
            && op != "poll"
            && !(matches!(op, "send" | "dm" | "webhook")
                && (self.deferred("files") || !self.files()?.is_empty()))
        {
            return Err("Supply message content, an embed or an attachment".into());
        }
        Ok(body)
    }
}

pub fn request(url: &str, body: Value, files: Files) -> Result<host::HttpRequest, String> {
    let mut req = super::request(url, body);
    if files.is_empty() {
        return Ok(req);
    }
    let payload = req.body.take().ok_or("Missing attachment payload")?;
    let boundary = "wormation-discord-v1-boundary";
    let contains = |data: &[u8]| {
        data.windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
    };
    if contains(&payload) {
        return Err("Multipart boundary in message".into());
    }
    let mut bytes=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n").into_bytes();
    bytes.extend(payload);
    for (i, (name, data)) in files.into_iter().enumerate() {
        if contains(&data) {
            return Err("Multipart boundary in file".into());
        }
        bytes.extend(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"files[{i}]\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
        bytes.extend(data);
    }
    bytes.extend(format!("\r\n--{boundary}--\r\n").bytes());
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Multipart request exceeds 2 MiB".into());
    }
    req.headers.retain(|(k, _)| k != "Content-Type");
    req.headers.push((
        "Content-Type".into(),
        format!("multipart/form-data; boundary={boundary}"),
    ));
    req.body = Some(bytes);
    Ok(req)
}
