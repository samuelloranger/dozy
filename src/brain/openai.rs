//! Any OpenAI-compatible API. The request never offers a tool.

use crate::config::Brain;
use crate::i18n::{fill, s};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;

/// Loopback, private network or a bare host name: where a key may travel unencrypted.
fn is_private(host: &str) -> bool {
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => !host.contains('.') || [".local", ".lan", ".internal"].iter().any(|s| host.ends_with(s)),
    }
}

fn api_key(brain: &Brain) -> Result<Option<String>> {
    let key = if let Some(name) = &brain.api_key_env {
        std::env::var(name).ok()
    } else if let Some(path) = &brain.api_key_file {
        Some(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?)
    } else {
        None
    };
    Ok(key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()))
}

pub(super) async fn openai(
    brain: &Brain,
    http: &reqwest::Client,
    system: &str,
    material: &str,
    timeout: Duration,
) -> Result<String> {
    let base = brain.base_url.as_deref().context("base_url missing")?.trim_end_matches('/');
    let url = reqwest::Url::parse(&format!("{base}/chat/completions"))?;
    let key = api_key(brain)?;
    if key.is_some() && url.scheme() != "https" && !url.host_str().is_some_and(is_private) {
        bail!("{}", s().err_plain_http_key);
    }
    let schema = json!({
        "type": "object", "additionalProperties": false, "required": ["summary", "risk", "breaking"],
        "properties": {
            "summary": {"type": "string"},
            "risk": {"type": "string", "enum": ["none", "low", "high"]},
            "breaking": {"type": "array", "items": {"type": "object", "additionalProperties": false,
                "required": ["quote"], "properties": {"quote": {"type": "string"}}}}
        }
    });
    // Providers differ: ask for the strictest mode, step down when it is refused.
    let modes = [
        Some(json!({"type": "json_schema", "json_schema": {"name": "assessment", "strict": true, "schema": schema}})),
        Some(json!({"type": "json_object"})),
        None,
    ];
    for mode in modes {
        // No `tools` field, ever: there is nothing for the model to call.
        let mut body = json!({
            "model": brain.model, "temperature": 0, "max_tokens": 4000,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": material}]
        });
        if let Some(mode) = mode {
            body["response_format"] = mode;
        }
        let mut request = http.post(url.clone()).timeout(timeout).json(&body);
        if let Some(key) = &key {
            request = request.bearer_auth(key);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        if status == 400 || status == 422 {
            continue;
        }
        if status >= 300 {
            bail!("{}", fill(s().err_model_answered, &[("status", status.to_string())]));
        }
        let reply: Value = response.json().await?;
        return Ok(reply["choices"][0]["message"]["content"].as_str().context("empty reply")?.to_string());
    }
    bail!("{}", s().err_model_refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_off_public_plain_http() {
        for host in ["localhost", "127.0.0.1", "192.168.1.5", "llama-swap", "box.local", "[::1]"] {
            assert!(is_private(host), "{host}");
        }
        for host in ["api.groq.com", "8.8.8.8"] {
            assert!(!is_private(host), "{host}");
        }
    }
}
