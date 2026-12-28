//! opencode as a text-only model: every tool denied, and checked once per version.

use crate::config::Brain;
use crate::i18n::{fill, s};
use crate::store::Store;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::process::Command;

pub(super) struct Opencode {
    binary: PathBuf,
    root: PathBuf,
    pub(super) data_home: PathBuf,
}

impl Opencode {
    pub(super) fn new(brain: &Brain, data_dir: &Path) -> Self {
        let root = data_dir.join("opencode");
        Opencode {
            binary: brain.opencode_bin.clone().unwrap_or_else(|| "opencode".into()),
            data_home: brain.opencode_data_dir.clone().unwrap_or_else(|| root.join("data")),
            root,
        }
    }


    /// Runs one prompt with a configuration whose only rule is "deny everything".
    pub(super) async fn run(
        &self,
        model: &str,
        prompt: &str,
        data_home: &Path,
        provider: Option<Value>,
        timeout: Duration,
    ) -> Result<String> {
        let box_dir = self.prepare(data_home, provider).await?;
        let child = Command::new(&self.binary)
            .args(["run", "--standalone", "--archived", "--format", "json", "--model", model, prompt])
            .current_dir(box_dir.join("work"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", box_dir.join("home"))
            .env("XDG_CONFIG_HOME", box_dir.join("config"))
            .env("XDG_DATA_HOME", data_home)
            .env("XDG_STATE_HOME", box_dir.join("state"))
            .env("XDG_CACHE_HOME", box_dir.join("cache"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}", self.binary.display()))?;
        let group = child.id();
        // opencode retries a dead provider forever: the deadline is ours.
        let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(output) => output?,
            Err(_) => {
                if let Some(group) = group {
                    let _ = Command::new("kill").args(["-KILL", "--", &format!("-{group}")]).status().await;
                }
                let _ = tokio::fs::remove_dir_all(&box_dir).await;
                bail!("{}", s().err_opencode_timeout);
            }
        };
        let _ = tokio::fs::remove_dir_all(&box_dir).await;
        let text: String = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|e| e["type"] == "text")
            .filter_map(|e| e["part"]["text"].as_str().map(String::from))
            .collect();
        if text.is_empty() {
            bail!("{}", fill(s().err_opencode_no_text, &[("code", format!("{:?}", output.status.code()))]));
        }
        Ok(text)
    }

    /// A throwaway home and working directory whose only rule is "deny everything".
    async fn prepare(&self, data_home: &Path, provider: Option<Value>) -> Result<PathBuf> {
        // One box per run: the service and the command line may summarize at the same time.
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let box_dir = self.root.join(format!("box-{}-{}", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed)));
        for dir in ["home", "config/opencode", "state", "cache", "work"] {
            tokio::fs::create_dir_all(box_dir.join(dir)).await?;
        }
        tokio::fs::create_dir_all(data_home).await?;
        let mut settings = json!({"permissions": [{"action": "*", "resource": "*", "effect": "deny"}]});
        if let Some(provider) = provider {
            settings["provider"] = provider;
        }
        tokio::fs::write(box_dir.join("config/opencode/opencode.json"), settings.to_string()).await?;
        Ok(box_dir)
    }

    /// Once per opencode version: a fake provider checks that no tool is offered.
    pub(super) async fn verify(&self, store: &Store) -> Result<()> {
        let output = Command::new(&self.binary).arg("--version").output().await
            .with_context(|| format!("starting {}", self.binary.display()))?;
        let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if store.meta("opencode_verified")?.as_deref() == Some(version.as_str()) {
            return Ok(());
        }
        let offered = self.offered_tools().await?;
        if !offered.is_empty() {
            return Err(anyhow!("{}", fill(s().err_opencode_tools, &[("tools", offered.join(", "))])));
        }
        store.set_meta("opencode_verified", &version)
    }

    async fn offered_tools(&self) -> Result<Vec<String>> {
        use axum::{Router, extract::State, routing::post};
        type Seen = std::sync::Arc<std::sync::Mutex<(usize, Vec<String>)>>;
        async fn fake(State(seen): State<Seen>, body: String) -> impl axum::response::IntoResponse {
            let request: Value = serde_json::from_str(&body).unwrap_or_default();
            if let Ok(mut seen) = seen.lock() {
                seen.0 += 1;
                for tool in request["tools"].as_array().into_iter().flatten() {
                    seen.1.push(tool["function"]["name"].as_str().unwrap_or("?").to_string());
                }
            }
            let chunk = |delta: Value, finish: Value| {
                format!("data: {}\n\n", json!({"id": "x", "object": "chat.completion.chunk", "created": 0,
                    "model": "m", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}))
            };
            let stream = chunk(json!({"role": "assistant", "content": "ok"}), Value::Null)
                + &chunk(json!({}), json!("stop"))
                + "data: [DONE]\n\n";
            ([("content-type", "text/event-stream")], stream)
        }
        let seen: Seen = Default::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let router = Router::new().route("/v1/chat/completions", post(fake)).with_state(seen.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let provider = json!({"dozycheck": {"npm": "@ai-sdk/openai-compatible", "name": "check",
            "options": {"baseURL": format!("http://127.0.0.1:{port}/v1"), "apiKey": "none"},
            "models": {"m": {"name": "m", "limit": {"context": 32000, "output": 2000}}}}});
        let result = self
            .run("dozycheck/m", "Say ok.", &self.root.join("check-data"), Some(provider), Duration::from_secs(90))
            .await;
        server.abort();
        result.context("tool self-test")?;
        let seen = seen.lock().map_err(|_| anyhow!("self-test state"))?;
        if seen.0 == 0 {
            bail!("{}", s().err_opencode_self_test);
        }
        Ok(seen.1.clone())
    }
}
