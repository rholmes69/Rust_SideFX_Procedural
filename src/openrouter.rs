//! OpenRouter (https://openrouter.ai): cloud models through one OpenAI-compatible API.
//! Model names written as `openrouter:<vendor>/<model>` go here instead of Ollama.
//!
//! Privacy: only the API key, the model id and the conversation are sent. No referer,
//! app title or any other identifying header.

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

pub const PREFIX: &str = "openrouter:";
pub const KEYS_URL: &str = "https://openrouter.ai/keys";

static KEY: RwLock<String> = RwLock::new(String::new());

/// API base; `PF_OPENROUTER_URL` overrides it (tests, proxies).
fn base() -> String {
    std::env::var("PF_OPENROUTER_URL").unwrap_or_else(|_| "https://openrouter.ai/api/v1".into()).trim_end_matches('/').to_string()
}

/// Sets the API key (empty falls back to the `OPENROUTER_API_KEY` environment variable).
pub fn set_key(k: &str) {
    if let Ok(mut g) = KEY.write() {
        *g = k.trim().to_string();
    }
}

pub fn key() -> String {
    let k = KEY.read().map(|g| g.clone()).unwrap_or_default();
    if k.is_empty() {
        std::env::var("OPENROUTER_API_KEY").unwrap_or_default().trim().to_string()
    } else {
        k
    }
}

pub fn is_remote(model: &str) -> bool {
    model.starts_with(PREFIX)
}

/// `openrouter:vendor/model` -> `vendor/model`.
pub fn model_id(model: &str) -> &str {
    model.strip_prefix(PREFIX).unwrap_or(model)
}

/// Tokens and price of one answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// USD, when the provider reports it.
    pub cost: Option<f64>,
}

impl Usage {
    pub fn from_json(u: &Value) -> Option<Usage> {
        if u.is_null() {
            return None;
        }
        Some(Usage {
            prompt_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
            completion_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
            cost: u["cost"].as_f64(),
        })
    }
}

fn post(agent: &ureq::Agent, path: &str, body: &Value) -> Result<ureq::http::Response<ureq::Body>, String> {
    let k = key();
    if k.is_empty() {
        return Err(format!("no OpenRouter API key: add one in the Copilot settings (get one at {KEYS_URL})"));
    }
    agent
        .post(&format!("{}{path}", base()))
        .header("Authorization", &format!("Bearer {k}"))
        .send_json(body)
        .map_err(|e| format!("can't reach OpenRouter: {e}"))
}

fn error_text(status: u16, v: &Value) -> String {
    let msg = v["error"]["message"].as_str().or_else(|| v["error"].as_str()).unwrap_or("unknown error");
    let hint = match status {
        401 => " (check the API key)",
        402 => " (the account is out of credits)",
        429 => " (rate limited, try again in a moment)",
        _ => "",
    };
    format!("OpenRouter error {status}: {msg}{hint}")
}

/// Options for one request.
#[derive(Clone, Default)]
pub struct Opts {
    pub temperature: f32,
    /// Ask for a JSON object reply; dropped automatically if the model refuses it.
    pub json: bool,
    pub max_tokens: Option<u32>,
}

fn body(model: &str, messages: &[Value], o: &Opts, stream: bool) -> Value {
    let mut b = json!({
        "model": model_id(model),
        "messages": messages,
        "temperature": o.temperature,
        "stream": stream,
        "usage": {"include": true},
    });
    if o.json {
        b["response_format"] = json!({"type": "json_object"});
    }
    if let Some(m) = o.max_tokens {
        b["max_tokens"] = json!(m);
    }
    b
}

/// One complete (non-streamed) answer: (assistant message, usage).
pub fn complete(agent: &ureq::Agent, model: &str, messages: &[Value], o: &Opts) -> Result<(Value, Option<Usage>), String> {
    let mut o = o.clone();
    for _ in 0..2 {
        let mut resp = post(agent, "/chat/completions", &body(model, messages, &o, false))?;
        let status = resp.status().as_u16();
        let v: Value = resp.body_mut().read_json().map_err(|e| format!("bad response from OpenRouter: {e}"))?;
        if status >= 400 || v.get("error").is_some() {
            if o.json && status == 400 {
                o.json = false; // some models don't do JSON mode
                continue;
            }
            return Err(error_text(status, &v));
        }
        let msg = v["choices"][0]["message"].clone();
        if msg.is_null() {
            return Err(format!("OpenRouter returned no answer: {v}"));
        }
        return Ok((msg, Usage::from_json(&v["usage"])));
    }
    Err("OpenRouter request failed".into())
}

/// Streams an answer; `on_text` gets each piece of content. Returns (whole text, usage).
pub fn stream(
    agent: &ureq::Agent,
    model: &str,
    messages: &[Value],
    o: &Opts,
    cancel: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
) -> Result<(String, Option<Usage>), String> {
    use std::io::BufRead;
    let mut o = o.clone();
    for _ in 0..2 {
        let resp = post(agent, "/chat/completions", &body(model, messages, &o, true))?;
        let status = resp.status().as_u16();
        if status >= 400 {
            let mut resp = resp;
            let v: Value = resp.body_mut().read_json().unwrap_or_default();
            if o.json && status == 400 {
                o.json = false;
                continue;
            }
            return Err(error_text(status, &v));
        }
        let reader = std::io::BufReader::new(resp.into_body().into_with_config().limit(64 * 1024 * 1024).reader());
        let mut all = String::new();
        let mut usage = None;
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let line = line.map_err(|e| e.to_string())?;
            // ": OPENROUTER PROCESSING" keep-alive comments have no data
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            if v.get("error").is_some() {
                return Err(error_text(v["error"]["code"].as_u64().unwrap_or(500) as u16, &v));
            }
            if let Some(u) = Usage::from_json(&v["usage"]) {
                usage = Some(u);
            }
            if let Some(t) = v["choices"][0]["delta"]["content"].as_str() {
                if !t.is_empty() {
                    all.push_str(t);
                    on_text(t);
                }
            }
        }
        return Ok((all, usage));
    }
    Err("OpenRouter request failed".into())
}

/// A model in OpenRouter's catalogue.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub context: u64,
    /// USD per million tokens (prompt, completion); 0 = free.
    pub price_in: f64,
    pub price_out: f64,
    pub vision: bool,
}

pub fn parse_models(v: &Value) -> Vec<ModelInfo> {
    let per_m = |x: &Value| -> f64 { x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()).unwrap_or(0.0) * 1e6 };
    let mut out: Vec<ModelInfo> = v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let id = m["id"].as_str()?.to_string();
                    let inputs: Vec<&str> = m["architecture"]["input_modalities"].as_array().map(|x| x.iter().filter_map(|s| s.as_str()).collect()).unwrap_or_default();
                    Some(ModelInfo {
                        name: m["name"].as_str().unwrap_or(&id).to_string(),
                        context: m["context_length"].as_u64().unwrap_or(0),
                        price_in: per_m(&m["pricing"]["prompt"]),
                        price_out: per_m(&m["pricing"]["completion"]),
                        vision: inputs.contains(&"image"),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The public catalogue (no key needed).
pub fn list_models(agent: &ureq::Agent) -> Result<Vec<ModelInfo>, String> {
    let mut resp = agent.get(&format!("{}/models", base())).call().map_err(|e| format!("can't reach OpenRouter: {e}"))?;
    let status = resp.status().as_u16();
    let v: Value = resp.body_mut().read_json().map_err(|e| format!("bad model list from OpenRouter: {e}"))?;
    if status >= 400 {
        return Err(error_text(status, &v));
    }
    Ok(parse_models(&v))
}

/// Checks the key and describes the account's usage.
pub fn check_key(agent: &ureq::Agent) -> Result<String, String> {
    let k = key();
    if k.is_empty() {
        return Err("no API key".into());
    }
    let mut resp = agent
        .get(&format!("{}/key", base()))
        .header("Authorization", &format!("Bearer {k}"))
        .call()
        .map_err(|e| format!("can't reach OpenRouter: {e}"))?;
    let status = resp.status().as_u16();
    let v: Value = resp.body_mut().read_json().unwrap_or_default();
    if status >= 400 {
        return Err(error_text(status, &v));
    }
    let d = &v["data"];
    let used = d["usage"].as_f64().unwrap_or(0.0);
    Ok(match d["limit"].as_f64() {
        Some(l) => format!("Key OK: ${used:.2} used of ${l:.2}"),
        None => format!("Key OK: ${used:.2} used"),
    })
}

/// A chat message with a picture (base64 PNG) for vision models.
pub fn image_message(text: &str, png_b64: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "text", "text": text},
        {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{png_b64}")}}
    ]})
}

/// Good starting points when they're in the catalogue.
pub const SUGGESTED: &[&str] = &[
    "anthropic/claude-haiku-4.5",
    "anthropic/claude-sonnet-4.5",
    "openai/gpt-4.1-mini",
    "google/gemini-2.5-flash",
    "qwen/qwen3-coder",
    "deepseek/deepseek-chat-v3.1",
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serializes tests that point PF_OPENROUTER_URL at a mock server.
    pub static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// A local stand-in for the OpenRouter API. Returns (base url, handle with what it saw).
    pub fn mock(stream_body: &'static str, requests: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = vec![];
            for _ in 0..requests {
                let Ok(mut rq) = server.recv() else { break };
                let headers: Vec<String> = rq.headers().iter().map(|h| format!("{}: {}", h.field, h.value)).collect();
                let mut raw = vec![];
                let _ = rq.as_reader().read_to_end(&mut raw);
                let b = serde_json::from_slice::<Value>(&raw).map(|v| v.to_string()).unwrap_or_default();
                seen.push(format!("{} {} [{}] {b}", rq.method(), rq.url(), headers.join(" | ")));
                let url = rq.url().to_string();
                let resp = if url.ends_with("/models") {
                    tiny_http::Response::from_string(
                        r#"{"data":[{"id":"z/vision-1","name":"Z Vision","context_length":32000,"pricing":{"prompt":"0.000001","completion":"0.000002"},"architecture":{"input_modalities":["text","image"]}},{"id":"a/text","name":"A","context_length":8000,"pricing":{"prompt":"0","completion":"0"},"architecture":{"input_modalities":["text"]}}]}"#,
                    )
                } else if url.ends_with("/key") {
                    tiny_http::Response::from_string(r#"{"data":{"usage":0.25,"limit":5.0}}"#)
                } else if b.contains("\"stream\":true") {
                    tiny_http::Response::from_string(stream_body)
                } else {
                    tiny_http::Response::from_string(r#"{"choices":[{"message":{"role":"assistant","content":"a red box"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"cost":0.0001}}"#)
                };
                let _ = rq.respond(resp);
            }
            seen
        });
        (addr, h)
    }

    pub const STREAM: &str = ": OPENROUTER PROCESSING\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"{\\\"reply\\\":\\\"Hi\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"\\\",\\\"commands\\\":[]}\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":9,\"cost\":0.00042}}\n\ndata: [DONE]\n\n";

    #[test]
    fn talks_openai_style_without_identifying_headers() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (addr, h) = mock(STREAM, 4);
        // SAFETY: tests touching this variable hold ENV_LOCK
        unsafe { std::env::set_var("PF_OPENROUTER_URL", &addr) };
        set_key("sk-or-test");
        assert!(is_remote("openrouter:a/b") && model_id("openrouter:a/b") == "a/b" && !is_remote("qwen3:8b"));
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let models = list_models(&agent).unwrap();
        assert_eq!(models.len(), 2);
        let z = models.iter().find(|m| m.id == "z/vision-1").unwrap();
        assert!(z.vision && (z.price_in - 1.0).abs() < 1e-9 && z.context == 32000);
        let msgs = vec![json!({"role": "user", "content": "hi"})];
        let mut pieces = vec![];
        let (text, usage) = stream(&agent, "openrouter:a/text", &msgs, &Opts { json: true, ..Default::default() }, &AtomicBool::new(false), &mut |t| pieces.push(t.to_string())).unwrap();
        assert_eq!(text, r#"{"reply":"Hi","commands":[]}"#);
        assert_eq!(pieces.len(), 2);
        let usage = usage.unwrap();
        assert_eq!((usage.prompt_tokens, usage.completion_tokens), (120, 9));
        assert_eq!(usage.cost, Some(0.00042));
        let (m, u) = complete(&agent, "openrouter:a/text", &msgs, &Opts::default()).unwrap();
        assert_eq!(m["content"], "a red box");
        assert_eq!(u.unwrap().completion_tokens, 3);
        assert!(check_key(&agent).unwrap().contains("$0.25"));
        unsafe { std::env::remove_var("PF_OPENROUTER_URL") };
        let seen = h.join().unwrap();
        let chats: Vec<&String> = seen.iter().filter(|s| s.contains("/chat/completions")).collect();
        assert_eq!(chats.len(), 2);
        for s in chats {
            assert!(s.contains("Bearer sk-or-test") && s.contains("\"model\":\"a/text\""), "{s}");
            assert!(s.contains("\"usage\":{\"include\":true}"), "{s}");
            let lower = s.to_ascii_lowercase();
            assert!(!lower.contains("referer") && !lower.contains("x-title"), "identifying header sent: {s}");
        }
        set_key("");
    }

    #[test]
    fn missing_key_is_a_clear_error() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_key("");
        if std::env::var("OPENROUTER_API_KEY").is_ok() {
            return; // can't test the empty case on a machine with the variable set
        }
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let e = complete(&agent, "openrouter:a/b", &[], &Opts::default()).unwrap_err();
        assert!(e.contains("no OpenRouter API key"));
    }
}
