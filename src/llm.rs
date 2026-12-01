//! The Copilot's model worker: a background thread talking to Ollama (local) and
//! OpenRouter (cloud), streaming answers back to the UI over channels.

use crate::copilot::{self, Command, StreamParser};
use crate::openrouter::{self, Usage};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Local builder models, best first (good JSON-schema following at workstation sizes).
pub const PREFERRED_MODELS: &[&str] = &["qwen3:8b", "qwen3:14b", "qwen3", "qwen2.5:7b", "qwen2.5-coder", "llama3.1:8b", "mistral-nemo", "gemma3", "qwen3:4b", "llama3.2", "phi4", "mistral"];
pub const RECOMMENDED_MODEL: &str = "qwen3:8b";
pub const VISION_MODELS: &[&str] = &["qwen2.5vl", "qwen3-vl", "gemma3", "llama3.2-vision", "minicpm-v", "llava", "moondream"];

/// Give up only if Ollama sends nothing at all for this long.
pub const STALL_SECS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

/// An installed Ollama model and what it can do.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalModel {
    pub name: String,
    pub size: u64,
    pub completion: bool,
    pub vision: bool,
}

pub struct ChatJob {
    pub host: String,
    pub model: String,
    pub history: Vec<ChatMsg>,
    pub scene: String,
    pub prompt: String,
    /// Base64 PNGs (1-9) for the vision model to describe first.
    pub images: Vec<String>,
    pub vision_model: Option<String>,
    /// Smaller installed builders to fall back to if `model` can't load.
    pub fallbacks: Vec<String>,
    /// Short prompt and context for small local models on slow machines.
    pub compact: bool,
}

/// Multi-view step 1: describe each tagged picture.
pub struct DescribeJob {
    pub host: String,
    pub model: String,
    /// (base64 PNG, view tag)
    pub pictures: Vec<(String, String)>,
    pub scale: String,
    pub request: String,
}

/// Multi-view step 2: turn descriptions into a parts list (JSON).
pub struct PlanJob {
    pub host: String,
    pub model: String,
    pub system: String,
    pub user: String,
}

pub enum Request {
    ListModels(String),
    RemoteModels,
    CheckKey,
    Chat(Box<ChatJob>),
    Describe(Box<DescribeJob>),
    Plan(Box<PlanJob>),
}

#[derive(Debug)]
pub enum Event {
    Models(Result<Vec<LocalModel>, String>),
    RemoteModels(Result<Vec<openrouter::ModelInfo>, String>),
    Key(Result<String, String>),
    /// Progress notes shown in the chat ("describing picture 2 ...", "retrying with ...").
    Note(String),
    Described { index: usize, text: Result<String, String> },
    /// Streaming progress: reply text so far and commands completed since the last delta.
    Delta { reply: String, commands: Vec<Command> },
    /// End of an answer; `commands` are any not already sent in a Delta.
    Done { reply: String, commands: Vec<Command>, secs: f32, usage: Option<Usage>, model: String },
    Error(String),
    /// Multi-view: every picture's description (view, text or error), and the cost so far.
    DescribedAll { results: Vec<(String, Result<String, String>)>, usage: Option<Usage> },
    /// Multi-view: the planner's raw answer.
    Planned { text: Result<String, String>, usage: Option<Usage>, model: String },
}

pub struct Client {
    tx: Sender<Request>,
    pub rx: Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
}

impl Client {
    pub fn new(repaint: impl Fn() + Send + 'static) -> Self {
        let (tx, req_rx) = channel::<Request>();
        let (ev_tx, rx) = channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel2 = cancel.clone();
        std::thread::Builder::new()
            .name("copilot".into())
            .spawn(move || {
                let agent = make_agent();
                for req in req_rx {
                    let ev = match req {
                        Request::ListModels(host) => Event::Models(list_models(&agent, &host)),
                        Request::RemoteModels => Event::RemoteModels(openrouter::list_models(&agent)),
                        Request::CheckKey => Event::Key(openrouter::check_key(&agent)),
                        Request::Chat(job) => {
                            cancel2.store(false, Ordering::Relaxed);
                            run_chat(&agent, *job, &ev_tx, &repaint, &cancel2)
                        }
                        Request::Describe(job) => {
                            cancel2.store(false, Ordering::Relaxed);
                            describe_all(&agent, *job, &ev_tx, &repaint, &cancel2)
                        }
                        Request::Plan(job) => {
                            let (text, usage) = match plan(&agent, &job) {
                                Ok((t, u)) => (Ok(t), u),
                                Err(e) => (Err(e), None),
                            };
                            Event::Planned { text, usage, model: job.model.clone() }
                        }
                    };
                    let _ = ev_tx.send(ev);
                    repaint();
                }
            })
            .expect("spawn copilot thread");
        Self { tx, rx, cancel }
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

pub fn make_agent() -> ureq::Agent {
    // No overall deadline (cold model loads can take minutes); fail only on silence.
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(4)))
        .timeout_per_read(Some(Duration::from_secs(STALL_SECS)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn friendly_error(e: &str, model: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("timeout") || l.contains("timed out") {
        format!("Ollama stopped responding while running {model}; it may not fit in memory. Try a smaller model. ({e})")
    } else if l.contains("connection refused") || (l.contains("connect") && l.contains("fail")) || l.contains("not reachable") {
        format!("Can't reach Ollama. Start the Ollama app or run `ollama serve`. ({e})")
    } else {
        e.to_string()
    }
}

/// True for errors that mean "this model doesn't fit", worth retrying with a smaller one.
pub fn is_memory_error(e: &str) -> bool {
    let l = e.to_lowercase();
    // a stall this long means the model is crawling on the CPU or swapping: same remedy
    l.contains("timeout") || l.contains("timed out") || l.contains("memory") || l.contains("unable to load") || l.contains("out of vram") || l.contains("failed to load model") || l.contains("llama runner process has terminated")
}

pub fn list_models(agent: &ureq::Agent, host: &str) -> Result<Vec<LocalModel>, String> {
    let mut resp = agent.get(&format!("{host}/api/tags")).call().map_err(|e| format!("Ollama not reachable at {host} ({e}). Is it running?"))?;
    let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let mut out = vec![];
    for m in v["models"].as_array().cloned().unwrap_or_default() {
        let Some(name) = m["name"].as_str() else { continue };
        let caps: Vec<String> = agent
            .post(&format!("{host}/api/show"))
            .send_json(json!({"model": name}))
            .ok()
            .and_then(|mut r| r.body_mut().read_json::<Value>().ok())
            .and_then(|s| s["capabilities"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()))
            .unwrap_or_default();
        let lname = name.to_ascii_lowercase();
        // older Ollama versions don't report capabilities: guess from the name
        let (completion, vision) = if caps.is_empty() {
            (!lname.contains("embed"), VISION_MODELS.iter().any(|vm| lname.starts_with(vm)) && !lname.starts_with("gemma3:1b"))
        } else {
            (caps.iter().any(|c| c == "completion"), caps.iter().any(|c| c == "vision"))
        };
        out.push(LocalModel { name: name.to_string(), size: m["size"].as_u64().unwrap_or(0), completion, vision });
    }
    Ok(out)
}

/// Models that can build (they chat), best first by `PREFERRED_MODELS`, then by size.
pub fn rank_builders(models: &[LocalModel]) -> Vec<String> {
    let mut b: Vec<&LocalModel> = models.iter().filter(|m| m.completion).collect();
    let rank = |m: &LocalModel| {
        PREFERRED_MODELS
            .iter()
            .position(|p| m.name == *p || m.name.starts_with(&format!("{p}:")) || (p.contains(':') && m.name.starts_with(p)))
            .unwrap_or(PREFERRED_MODELS.len())
    };
    b.sort_by(|x, y| rank(x).cmp(&rank(y)).then(y.size.cmp(&x.size)));
    b.into_iter().map(|m| m.name.clone()).collect()
}

/// Installed builders smaller than `model`, largest first (for low-memory retries).
pub fn smaller_builders(models: &[LocalModel], model: &str) -> Vec<String> {
    let Some(cur) = models.iter().find(|m| m.name == model) else { return vec![] };
    let mut s: Vec<&LocalModel> = models.iter().filter(|m| m.completion && m.size < cur.size && m.size > 0).collect();
    s.sort_by(|a, b| b.size.cmp(&a.size));
    s.into_iter().map(|m| m.name.clone()).collect()
}

pub fn pick_vision(models: &[LocalModel]) -> Option<String> {
    for pref in VISION_MODELS {
        if let Some(m) = models.iter().find(|m| m.vision && m.name.starts_with(pref)) {
            return Some(m.name.clone());
        }
    }
    models.iter().find(|m| m.vision).map(|m| m.name.clone())
}

const DESCRIBE_PROMPT: &str = "You are helping rebuild this picture as a procedural 3D model made of simple shapes \
(boxes, spheres, tubes/cylinders/cones, tori, grids) in a Y-up world measured in metres, standing on the ground (y = 0). \
List the main parts (at most 12). For each give: name, the shape(s) that approximate it, approximate size in metres, \
position relative to the centre (x = right, y = up, z = towards the viewer), main colour, and any repetition \
(e.g. '8 identical legs in a ring', 'a row of 5 windows'). Be concrete and brief; no introduction.";

/// Downscales (max 1024 px) and re-encodes a picture; returns base64 PNG.
pub fn prepare_image(bytes: &[u8]) -> Result<String, String> {
    use base64::Engine;
    let img = image::load_from_memory(bytes).map_err(|e| format!("can't read the picture: {e}"))?;
    let img = if img.width().max(img.height()) > 1024 { img.thumbnail(1024, 1024) } else { img };
    let mut png = std::io::Cursor::new(Vec::new());
    img.to_rgba8().write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png.into_inner()))
}

fn describe_image(agent: &ureq::Agent, host: &str, model: &str, image_b64: &str, request: &str) -> Result<String, String> {
    let mut prompt = DESCRIBE_PROMPT.to_string();
    if !request.trim().is_empty() {
        prompt += &format!("\nThe user wants: {request}");
    }
    describe_with(agent, host, model, image_b64, &prompt).map(|(t, _)| t)
}

/// Asks a vision model about one picture; returns (text, usage).
fn describe_with(agent: &ureq::Agent, host: &str, model: &str, image_b64: &str, prompt: &str) -> Result<(String, Option<Usage>), String> {
    let usage;
    let text = if openrouter::is_remote(model) {
        let (msg, u) = openrouter::complete(agent, model, &[openrouter::image_message(prompt, image_b64)], &openrouter::Opts { temperature: 0.2, ..Default::default() })?;
        usage = u;
        msg["content"].as_str().unwrap_or("").to_string()
    } else {
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt, "images": [image_b64]}],
            "stream": false,
            "keep_alive": "30m",
            "options": {"temperature": 0.2, "num_ctx": 8192}
        });
        let mut resp = agent.post(&format!("{host}/api/chat")).send_json(&body).map_err(|e| friendly_error(&e.to_string(), model))?;
        let v: Value = resp.body_mut().read_json().map_err(|e| format!("bad response from {model}: {e}"))?;
        if let Some(e) = v["error"].as_str() {
            return Err(format!("{model}: {e}"));
        }
        usage = Some(Usage { prompt_tokens: v["prompt_eval_count"].as_u64().unwrap_or(0), completion_tokens: v["eval_count"].as_u64().unwrap_or(0), cost: None });
        v["message"]["content"].as_str().unwrap_or("").to_string()
    };
    let text = match text.find("</think>") {
        Some(i) => text[i + 8..].trim().to_string(),
        None => text.trim().to_string(),
    };
    if text.is_empty() {
        Err(format!("{model} returned an empty description"))
    } else {
        Ok((text, usage))
    }
}

fn add_usage(total: &mut Option<Usage>, u: Option<Usage>) {
    if let Some(u) = u {
        let t = total.get_or_insert_with(Usage::default);
        t.prompt_tokens += u.prompt_tokens;
        t.completion_tokens += u.completion_tokens;
        t.cost = match (t.cost, u.cost) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
    }
}

fn describe_all(agent: &ureq::Agent, job: DescribeJob, tx: &Sender<Event>, repaint: &dyn Fn(), cancel: &AtomicBool) -> Event {
    let mut results = vec![];
    let mut usage = None;
    for (i, (img, view)) in job.pictures.iter().take(crate::multiview::MAX_PICTURES).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Event::Error("cancelled".into());
        }
        let _ = tx.send(Event::Note(format!("{} is reading picture {} ({view})...", openrouter::model_id(&job.model), i + 1)));
        repaint();
        let prompt = crate::multiview::describe_prompt(view, &job.scale, &job.request);
        let r = describe_with(agent, &job.host, &job.model, img, &prompt).map(|(t, u)| {
            add_usage(&mut usage, u);
            t
        });
        results.push((view.clone(), r));
    }
    Event::DescribedAll { results, usage }
}

/// One non-streamed JSON answer from the planner.
fn plan(agent: &ureq::Agent, job: &PlanJob) -> Result<(String, Option<Usage>), String> {
    let messages = vec![json!({"role": "system", "content": job.system}), json!({"role": "user", "content": job.user})];
    if openrouter::is_remote(&job.model) {
        let (msg, u) = openrouter::complete(agent, &job.model, &messages, &openrouter::Opts { temperature: 0.2, json: true, ..Default::default() })?;
        return Ok((msg["content"].as_str().unwrap_or("").to_string(), u));
    }
    let body = json!({
        "model": job.model,
        "messages": messages,
        "stream": false,
        "format": crate::multiview::plan_schema(),
        "think": false,
        "keep_alive": "30m",
        "options": {"temperature": 0.2, "num_ctx": 8192}
    });
    let mut resp = agent.post(&format!("{}/api/chat", job.host)).send_json(&body).map_err(|e| friendly_error(&e.to_string(), &job.model))?;
    let v: Value = resp.body_mut().read_json().map_err(|e| format!("bad response from {}: {e}", job.model))?;
    if let Some(e) = v["error"].as_str() {
        return Err(format!("{}: {e}", job.model));
    }
    let usage = Some(Usage { prompt_tokens: v["prompt_eval_count"].as_u64().unwrap_or(0), completion_tokens: v["eval_count"].as_u64().unwrap_or(0), cost: None });
    Ok((v["message"]["content"].as_str().unwrap_or("").to_string(), usage))
}

fn build_messages(job: &ChatJob, prompt: &str) -> Vec<Value> {
    let (system, ex_q, ex_a) = if job.compact {
        (copilot::system_prompt_compact(&job.scene), copilot::EXAMPLE_REQUEST_COMPACT, copilot::EXAMPLE_ANSWER_COMPACT)
    } else {
        (copilot::system_prompt(&job.scene), copilot::EXAMPLE_REQUEST, copilot::EXAMPLE_ANSWER)
    };
    let mut messages = vec![json!({"role": "system", "content": system})];
    // a few-shot example keeps small models on-format
    messages.push(json!({"role": "user", "content": ex_q}));
    messages.push(json!({"role": "assistant", "content": ex_a}));
    // newest turns first, within a character budget (smaller context = faster, fits more GPUs)
    let mut budget = if job.compact { 1500usize } else { 6000usize };
    let mut recent = vec![];
    for m in job.history.iter().rev().take(8) {
        let c: String = m.content.chars().take(1500).collect();
        if c.len() > budget {
            break;
        }
        budget -= c.len();
        recent.push(json!({"role": m.role, "content": c}));
    }
    messages.extend(recent.into_iter().rev());
    messages.push(json!({"role": "user", "content": prompt}));
    messages
}

fn run_chat(agent: &ureq::Agent, job: ChatJob, tx: &Sender<Event>, repaint: &dyn Fn(), cancel: &AtomicBool) -> Event {
    let t0 = Instant::now();
    let mut prompt = job.prompt.clone();
    // pictures: a vision model describes them, the builder builds from the words
    if !job.images.is_empty() {
        let Some(vm) = job.vision_model.clone() else {
            return Event::Error("pictures need a vision model: install one (e.g. `ollama pull qwen2.5vl:7b`) or pick an OpenRouter vision model in the settings".into());
        };
        let mut descs = vec![];
        for (i, img) in job.images.iter().take(9).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Event::Error("cancelled".into());
            }
            let _ = tx.send(Event::Note(format!("{vm} is looking at picture {}...", i + 1)));
            repaint();
            let r = describe_image(agent, &job.host, &vm, img, &job.prompt);
            if let Ok(d) = &r {
                descs.push(format!("Picture {}: {d}", i + 1));
            }
            let _ = tx.send(Event::Described { index: i, text: r });
            repaint();
        }
        if descs.is_empty() {
            return Event::Error("none of the pictures could be described".into());
        }
        prompt = format!("{prompt}\n\nBuild it from these descriptions of the attached pictures (they show the same thing from different views if there are several):\n{}", descs.join("\n\n"));
    }
    let mut models = vec![job.model.clone()];
    if !openrouter::is_remote(&job.model) {
        models.extend(job.fallbacks.iter().take(1).cloned());
    }
    let mut last_err = String::new();
    for (i, model) in models.iter().enumerate() {
        if i > 0 {
            let _ = tx.send(Event::Note(format!("{} didn't fit in memory; retrying with {model}", models[i - 1])));
            repaint();
        }
        let r = if openrouter::is_remote(model) { chat_remote(agent, &job, model, &prompt, tx, repaint, cancel) } else { chat_ollama(agent, &job, model, &prompt, tx, repaint, cancel) };
        match r {
            Ok((reply, commands, usage)) => return Event::Done { reply, commands, secs: t0.elapsed().as_secs_f32(), usage, model: model.clone() },
            Err(e) if !openrouter::is_remote(model) && is_memory_error(&e) => last_err = e,
            Err(e) if openrouter::is_remote(model) => return Event::Error(e),
            Err(e) => return Event::Error(friendly_error(&e, model)),
        }
    }
    Event::Error(friendly_error(&last_err, &job.model))
}

type ChatOut = Result<(String, Vec<Command>, Option<Usage>), String>;

/// Feeds streamed text to the parser and forwards progress; returns all commands seen.
struct Forward<'a> {
    parser: StreamParser,
    sent: Vec<Command>,
    last_reply_len: usize,
    tx: &'a Sender<Event>,
    repaint: &'a dyn Fn(),
}

impl Forward<'_> {
    fn push(&mut self, chunk: &str) {
        let new = self.parser.push(chunk);
        let reply = self.parser.reply_so_far();
        if !new.is_empty() || reply.len() != self.last_reply_len {
            self.last_reply_len = reply.len();
            self.sent.extend(new.iter().cloned());
            let _ = self.tx.send(Event::Delta { reply, commands: new });
            (self.repaint)();
        }
    }

    /// Final, authoritative parse: returns the reply and any commands not yet sent.
    fn finish(self, raw: &str) -> Result<(String, Vec<Command>), String> {
        match copilot::parse_ai_content(raw) {
            Ok((reply, cmds)) => Ok((reply, cmds.into_iter().skip(self.sent.len()).collect())),
            Err(_) if !self.sent.is_empty() => Ok((self.parser.reply_so_far(), vec![])),
            // a model that answered in plain words: show them
            Err(_) if !raw.trim().is_empty() && !raw.contains('{') => Ok((raw.trim().to_string(), vec![])),
            Err(e) => Err(e),
        }
    }
}

fn chat_remote(agent: &ureq::Agent, job: &ChatJob, model: &str, prompt: &str, tx: &Sender<Event>, repaint: &dyn Fn(), cancel: &AtomicBool) -> ChatOut {
    let mut messages = build_messages(job, prompt);
    // no schema-constrained decoding here: JSON mode plus the format spelled out
    messages[0]["content"] = json!(format!(
        "{}\n\nAnswer with ONE JSON object only, no prose around it. Each command follows this JSON schema: {}",
        copilot::system_prompt(&job.scene),
        copilot::command_schema()["properties"]["commands"]["items"]
    ));
    let mut fwd = Forward { parser: StreamParser::default(), sent: vec![], last_reply_len: 0, tx, repaint };
    let o = openrouter::Opts { temperature: 0.15, json: true, ..Default::default() };
    let (raw, usage) = openrouter::stream(agent, model, &messages, &o, cancel, &mut |chunk| fwd.push(chunk))?;
    let (reply, rest) = fwd.finish(&raw)?;
    Ok((reply, rest, usage))
}

fn chat_ollama(agent: &ureq::Agent, job: &ChatJob, model: &str, prompt: &str, tx: &Sender<Event>, repaint: &dyn Fn(), cancel: &AtomicBool) -> ChatOut {
    use std::io::BufRead;
    let mut body = json!({
        "model": model,
        "messages": build_messages(job, prompt),
        "stream": true,
        "format": copilot::command_schema(),
        "think": false,
        "keep_alive": "30m",
        "options": {"temperature": 0.15, "num_ctx": if job.compact { 4096 } else { 8192 }}
    });
    for attempt in 0..2 {
        let resp = agent.post(&format!("{}/api/chat", job.host)).send_json(&body).map_err(|e| format!("Ollama request failed: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            let mut resp = resp;
            let v: Value = resp.body_mut().read_json().unwrap_or_default();
            let err = v["error"].as_str().unwrap_or("unknown error").to_string();
            // older Ollama versions reject the "think" flag
            if attempt == 0 && err.contains("think") {
                body.as_object_mut().unwrap().remove("think");
                continue;
            }
            return Err(format!("Ollama error ({status}): {err}"));
        }
        let reader = std::io::BufReader::new(resp.into_body().into_with_config().limit(64 * 1024 * 1024).reader());
        let mut fwd = Forward { parser: StreamParser::default(), sent: vec![], last_reply_len: 0, tx, repaint };
        let mut usage = None;
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let line = line.map_err(|e| e.to_string())?;
            if line.trim().is_empty() {
                continue;
            }
            let v: Value = serde_json::from_str(&line).map_err(|e| format!("bad stream line: {e}"))?;
            if let Some(e) = v["error"].as_str() {
                return Err(format!("Ollama error: {e}"));
            }
            fwd.push(v["message"]["content"].as_str().unwrap_or(""));
            if v["done"].as_bool() == Some(true) {
                usage = Some(Usage {
                    prompt_tokens: v["prompt_eval_count"].as_u64().unwrap_or(0),
                    completion_tokens: v["eval_count"].as_u64().unwrap_or(0),
                    cost: None,
                });
                break;
            }
        }
        let raw = fwd.parser.buf.clone();
        let (reply, rest) = fwd.finish(&raw)?;
        return Ok((reply, rest, usage));
    }
    Err("Ollama request failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lm(name: &str, size: u64, completion: bool, vision: bool) -> LocalModel {
        LocalModel { name: name.into(), size, completion, vision }
    }

    #[test]
    fn model_ranking_and_fallbacks() {
        let ms = vec![lm("nomic-embed-text:latest", 1, false, false), lm("llama3.2:3b", 2_000, true, false), lm("qwen3:8b", 5_000, true, false), lm("qwen2.5vl:7b", 6_000, true, true), lm("qwen3:4b", 2_500, true, false)];
        let b = rank_builders(&ms);
        assert_eq!(b[0], "qwen3:8b");
        assert!(!b.iter().any(|m| m.contains("embed")));
        assert_eq!(smaller_builders(&ms, "qwen3:8b"), vec!["qwen3:4b", "llama3.2:3b"]);
        assert_eq!(pick_vision(&ms).as_deref(), Some("qwen2.5vl:7b"));
        assert!(is_memory_error("model requires more system memory (9.1 GiB) than is available"));
        assert!(!is_memory_error("unknown action"));
        assert!(is_memory_error("Ollama request failed: timeout: per read"));
    }

    #[test]
    fn prepare_image_downscales_to_png() {
        use base64::Engine;
        let img = image::RgbaImage::from_pixel(2048, 1024, image::Rgba([200, 10, 10, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let b64 = prepare_image(&png.into_inner()).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (1024, 512));
        assert!(prepare_image(b"not a picture").is_err());
    }

    /// A fake Ollama: /api/chat streams NDJSON; a model named "huge" fails with a memory error.
    fn fake_ollama(requests: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = vec![];
            for _ in 0..requests {
                let Ok(mut rq) = server.recv() else { break };
                let mut raw = String::new();
                let _ = rq.as_reader().read_to_string(&mut raw);
                let v: Value = serde_json::from_str(&raw).unwrap_or_default();
                seen.push(format!("{} {}", rq.url(), v["model"]));
                let resp = if v["model"] == "huge" {
                    tiny_http::Response::from_string(r#"{"error":"model requires more system memory (40 GiB) than is available (8 GiB)"}"#).with_status_code(500)
                } else {
                    let answer = copilot::EXAMPLE_ANSWER;
                    let mut lines = String::new();
                    for piece in answer.as_bytes().chunks(40) {
                        let piece = String::from_utf8_lossy(piece);
                        lines += &format!("{}\n", json!({"message": {"content": piece}, "done": false}));
                    }
                    lines += &format!("{}\n", json!({"message": {"content": ""}, "done": true, "prompt_eval_count": 900, "eval_count": 300}));
                    tiny_http::Response::from_string(lines)
                };
                let _ = rq.respond(resp);
            }
            seen
        });
        (addr, h)
    }

    fn job(host: &str, model: &str, fallbacks: Vec<String>) -> ChatJob {
        ChatJob { host: host.into(), model: model.into(), history: vec![], scene: "(empty)".into(), prompt: copilot::EXAMPLE_REQUEST.into(), images: vec![], vision_model: None, fallbacks, compact: false }
    }

    #[test]
    fn ollama_stream_delivers_commands_incrementally() {
        let (host, h) = fake_ollama(1);
        let (tx, rx) = channel();
        let agent = make_agent();
        let ev = run_chat(&agent, job(&host, "qwen3:8b", vec![]), &tx, &|| {}, &AtomicBool::new(false));
        let mut streamed = 0;
        while let Ok(e) = rx.try_recv() {
            if let Event::Delta { commands, .. } = e {
                streamed += commands.len();
            }
        }
        match ev {
            Event::Done { commands, usage, model, .. } => {
                assert_eq!(streamed + commands.len(), 8);
                assert_eq!(usage.unwrap().completion_tokens, 300);
                assert_eq!(model, "qwen3:8b");
            }
            other => panic!("{other:?}"),
        }
        assert!(h.join().unwrap()[0].starts_with("/api/chat"));
    }

    #[test]
    fn compact_jobs_send_the_short_prompt_and_context() {
        let mut j = job("http://x", "qwen3:4b", vec![]);
        let full: usize = build_messages(&j, "hi").iter().map(|m| m["content"].as_str().unwrap_or("").len()).sum();
        j.compact = true;
        let msgs = build_messages(&j, "hi");
        let compact: usize = msgs.iter().map(|m| m["content"].as_str().unwrap_or("").len()).sum();
        assert!(compact * 2 < full, "compact {compact} chars vs full {full}");
        assert_eq!(msgs[2]["content"], copilot::EXAMPLE_ANSWER_COMPACT);
    }

    #[test]
    fn low_memory_retries_with_a_smaller_model() {
        let (host, h) = fake_ollama(2);
        let (tx, rx) = channel();
        let ev = run_chat(&make_agent(), job(&host, "huge", vec!["qwen3:4b".into()]), &tx, &|| {}, &AtomicBool::new(false));
        assert!(matches!(&ev, Event::Done { model, .. } if model == "qwen3:4b"), "{ev:?}");
        let notes: Vec<String> = rx.try_iter().filter_map(|e| if let Event::Note(n) = e { Some(n) } else { None }).collect();
        assert!(notes.iter().any(|n| n.contains("retrying with qwen3:4b")));
        let seen = h.join().unwrap();
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn openrouter_chat_through_the_worker() {
        let _g = crate::openrouter::tests::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        const BODY: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"reply\\\":\\\"Framed.\\\",\\\"commands\\\":[{\\\"action\\\":\\\"frame\\\"}]}\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":2000,\"completion_tokens\":20,\"cost\":0.0021}}\n\ndata: [DONE]\n\n";
        let (addr, h) = crate::openrouter::tests::mock(BODY, 1);
        unsafe { std::env::set_var("PF_OPENROUTER_URL", &addr) };
        openrouter::set_key("sk-or-test");
        let (tx, rx) = channel();
        let ev = run_chat(&make_agent(), job("http://127.0.0.1:9", "openrouter:anthropic/claude-haiku-4.5", vec!["x".into()]), &tx, &|| {}, &AtomicBool::new(false));
        unsafe { std::env::remove_var("PF_OPENROUTER_URL") };
        openrouter::set_key("");
        let streamed: usize = rx.try_iter().map(|e| if let Event::Delta { commands, .. } = e { commands.len() } else { 0 }).sum();
        match ev {
            Event::Done { reply, commands, usage, .. } => {
                assert_eq!(reply, "Framed.");
                assert_eq!(streamed + commands.len(), 1);
                assert_eq!(usage.unwrap().cost, Some(0.0021));
            }
            other => panic!("{other:?}"),
        }
        let seen = h.join().unwrap();
        assert!(seen[0].contains("anthropic/claude-haiku-4.5") && seen[0].contains("json_object"));
    }

    /// A fake Ollama for the multi-view steps: pictures get a description, planning gets parts.
    fn fake_multiview(requests: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = vec![];
            for _ in 0..requests {
                let Ok(mut rq) = server.recv() else { break };
                let mut raw = String::new();
                let _ = std::io::Read::read_to_string(rq.as_reader(), &mut raw);
                let v: Value = serde_json::from_str(&raw).unwrap_or_default();
                let content = v["messages"].as_array().and_then(|m| m.last()).map(|m| m["content"].as_str().unwrap_or("").to_string()).unwrap_or_default();
                seen.push(content.chars().take(60).collect());
                let reply = if v["messages"][0]["images"].is_array() {
                    json!({"message": {"content": "a round table top on one central post"}, "prompt_eval_count": 50, "eval_count": 9})
                } else {
                    json!({"message": {"content": "{\"parts\":[{\"name\":\"top\",\"approach\":\"flat tube\",\"size\":[1,0.05,1],\"position\":[0,0.75,0]},{\"name\":\"post\",\"approach\":\"tube\",\"size\":[0.1,0.7,0.1],\"position\":[0,0.37,0]}]}"}, "prompt_eval_count": 300, "eval_count": 80})
                };
                let _ = rq.respond(tiny_http::Response::from_string(reply.to_string()));
            }
            seen
        });
        (addr, h)
    }

    #[test]
    fn multiview_describe_then_plan() {
        let (host, h) = fake_multiview(3);
        let (tx, rx) = channel();
        let job = DescribeJob { host: host.clone(), model: "qwen2.5vl:7b".into(), pictures: vec![("AAAA".into(), "Front".into()), ("BBBB".into(), "Top".into())], scale: "1 m wide".into(), request: "a table".into() };
        let ev = describe_all(&make_agent(), job, &tx, &|| {}, &AtomicBool::new(false));
        let Event::DescribedAll { results, usage } = ev else { panic!("{ev:?}") };
        assert_eq!(results.len(), 2);
        assert_eq!(results[1].0, "Top");
        assert!(results[0].1.as_ref().unwrap().contains("table top"));
        assert_eq!(usage.unwrap().completion_tokens, 18, "usage adds up over pictures");
        assert_eq!(rx.try_iter().filter(|e| matches!(e, Event::Note(_))).count(), 2);
        let descs: Vec<(String, String)> = results.into_iter().map(|(v, r)| (v, r.unwrap())).collect();
        let plan_job = PlanJob { host, model: "qwen3:8b".into(), system: crate::multiview::plan_system_prompt(), user: crate::multiview::plan_user_prompt(&descs, "1 m wide", "a table") };
        let (text, _) = plan(&make_agent(), &plan_job).unwrap();
        let parts = crate::multiview::parse_parts(&text).unwrap();
        assert_eq!(parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["top", "post"]);
        let seen = h.join().unwrap();
        assert!(seen[0].contains("front view") && seen[1].contains("top view"), "{seen:?}");
        assert!(seen[2].contains("The user wants: a table"), "{seen:?}");
    }

    #[test]
    fn pictures_without_a_vision_model_explain_what_to_do() {
        let (tx, _rx) = channel();
        let mut j = job("http://127.0.0.1:9", "qwen3:8b", vec![]);
        j.images = vec!["AAAA".into()];
        match run_chat(&make_agent(), j, &tx, &|| {}, &AtomicBool::new(false)) {
            Event::Error(e) => assert!(e.contains("vision model")),
            other => panic!("{other:?}"),
        }
    }

    /// Live test against a real model. Run with e.g.
    /// `PF_TEST_MODEL=qwen3:8b cargo test live_model -- --ignored --nocapture`
    /// (or `PF_TEST_MODEL=openrouter:anthropic/claude-haiku-4.5` with OPENROUTER_API_KEY set).
    #[test]
    #[ignore]
    fn live_model() {
        let model = std::env::var("PF_TEST_MODEL").expect("set PF_TEST_MODEL");
        let prompt = std::env::var("PF_TEST_PROMPT").unwrap_or_else(|_| "build a table with four legs and a red top".into());
        let host = std::env::var("PF_OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        let mut j = job(&host, &model, vec![]);
        j.prompt = prompt.clone();
        j.compact = std::env::var("PF_TEST_COMPACT").is_ok();
        let (tx, rx) = channel();
        let ev = run_chat(&make_agent(), j, &tx, &|| {}, &AtomicBool::new(false));
        let mut cmds: Vec<Command> = rx.try_iter().flat_map(|e| if let Event::Delta { commands, .. } = e { commands } else { vec![] }).collect();
        let Event::Done { reply, commands, secs, usage, .. } = ev else { panic!("{ev:?}") };
        cmds.extend(commands);
        let mut g = crate::graph::Graph::default();
        let mut b = copilot::Batch::default();
        for c in &cmds {
            for l in copilot::apply(&mut g, &mut b, c) {
                println!("{:?}: {}", l.level, l.text);
            }
        }
        copilot::finish_batch(&mut g, &b);
        let geo = crate::graph::Cooker::default().cook(&g, g.display.expect("something displayed"));
        println!("prompt: {prompt}\nreply: {reply}\n{} commands in {secs:.1}s, usage {usage:?}", cmds.len());
        let geo = geo.expect("the network cooks");
        println!("result: {} points, {} polygons, bounds {:?}", geo.points.len(), geo.prims.len(), geo.bounds());
        assert!(!geo.prims.is_empty());
    }
}
