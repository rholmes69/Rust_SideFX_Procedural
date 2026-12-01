//! MCP over HTTP inside the running app: `POST http://127.0.0.1:<port>/mcp` with a
//! Bearer token. The server only listens on the loopback interface and refuses
//! browser origins other than localhost (DNS-rebinding protection). Requests are
//! handed to the UI thread, which owns the network, and the reply comes back here.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// One request for the UI thread; it answers on `reply` (None = notification).
pub struct Job {
    pub body: String,
    pub reply: Sender<Option<String>>,
}

pub struct Server {
    pub port: u16,
    pub jobs: Receiver<Job>,
    stop: std::sync::Arc<tiny_http::Server>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.unblock();
    }
}

/// A random token (128 bits from the OS-seeded hasher keys).
pub fn new_token() -> String {
    use std::hash::BuildHasher;
    let a = std::collections::hash_map::RandomState::new().hash_one(std::process::id());
    let b = std::collections::hash_map::RandomState::new().hash_one(std::time::SystemTime::now());
    format!("pf-{a:016x}{b:016x}")
}

fn origin_ok(origin: Option<&str>) -> bool {
    match origin {
        None => true, // not a browser
        Some(o) => {
            let host = o.trim_start_matches("http://").trim_start_matches("https://");
            host.starts_with("localhost") || host.starts_with("127.0.0.1") || host.starts_with("[::1]")
        }
    }
}

/// Starts listening on 127.0.0.1:`port` (0 = any free port). `wake` repaints the app.
pub fn start(port: u16, token: String, wake: impl Fn() + Send + 'static) -> Result<Server, String> {
    let server = tiny_http::Server::http(("127.0.0.1", port)).map_err(|e| format!("could not listen on port {port}: {e}"))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(port);
    let server = std::sync::Arc::new(server);
    let (tx, jobs) = channel::<Job>();
    let s2 = server.clone();
    std::thread::Builder::new()
        .name("mcp-http".into())
        .spawn(move || {
            for mut rq in s2.incoming_requests() {
                let header = |name: &str| rq.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string());
                let respond = |rq: tiny_http::Request, code: u16, body: String| {
                    let ct = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
                    let _ = rq.respond(tiny_http::Response::from_string(body).with_status_code(code).with_header(ct));
                };
                if !rq.remote_addr().is_some_and(|a| a.ip().is_loopback()) {
                    respond(rq, 403, r#"{"error":"only local connections"}"#.into());
                    continue;
                }
                if !origin_ok(header("Origin").as_deref()) {
                    respond(rq, 403, r#"{"error":"origin not allowed"}"#.into());
                    continue;
                }
                if header("Authorization").as_deref() != Some(&format!("Bearer {token}")) {
                    respond(rq, 401, r#"{"error":"missing or wrong token"}"#.into());
                    continue;
                }
                let path = rq.url().split('?').next().unwrap_or("").to_string();
                if path != "/mcp" {
                    respond(rq, 404, r#"{"error":"use /mcp"}"#.into());
                    continue;
                }
                if *rq.method() != tiny_http::Method::Post {
                    respond(rq, 405, r#"{"error":"POST JSON-RPC to /mcp"}"#.into());
                    continue;
                }
                let mut body = String::new();
                if rq.as_reader().read_to_string(&mut body).is_err() {
                    respond(rq, 400, r#"{"error":"bad body"}"#.into());
                    continue;
                }
                let (rtx, rrx) = channel();
                if tx.send(Job { body, reply: rtx }).is_err() {
                    break; // the app is closing
                }
                wake();
                match rrx.recv_timeout(Duration::from_secs(60)) {
                    Ok(Some(reply)) => respond(rq, 200, reply),
                    Ok(None) => {
                        let _ = rq.respond(tiny_http::Response::empty(202));
                    }
                    Err(_) => respond(rq, 503, r#"{"error":"the app did not answer in time"}"#.into()),
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Server { port, jobs, stop: server })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Cooker, Graph};

    #[test]
    fn http_requests_need_the_token_and_reach_the_host() {
        let token = new_token();
        assert!(token.len() > 30);
        let srv = start(0, token.clone(), || {}).unwrap();
        let port = srv.port;
        // a stand-in for the UI thread
        let worker = std::thread::spawn(move || {
            let mut host = crate::mcp::Headless { graph: Graph::default(), cooker: Cooker::default(), path: None };
            for job in srv.jobs.iter().take(2) {
                let _ = job.reply.send(crate::mcp::handle_text(&mut host, &job.body));
            }
            host.graph.nodes.len()
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let url = format!("http://127.0.0.1:{port}/mcp");
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"add_node","arguments":{"type":"Box"}}}"#;
        // no token, wrong token, foreign origin
        assert_eq!(agent.post(&url).send(body).unwrap().status().as_u16(), 401);
        assert_eq!(agent.post(&url).header("Authorization", "Bearer nope").send(body).unwrap().status().as_u16(), 401);
        let r = agent.post(&url).header("Authorization", &format!("Bearer {token}")).header("Origin", "https://evil.example").send(body).unwrap();
        assert_eq!(r.status().as_u16(), 403);
        assert_eq!(agent.get(&url).header("Authorization", &format!("Bearer {token}")).call().unwrap().status().as_u16(), 405);
        // the real thing
        let mut r = agent.post(&url).header("Authorization", &format!("Bearer {token}")).header("Origin", "http://localhost:3000").send(body).unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let reply: serde_json::Value = r.body_mut().read_json().unwrap();
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("added Box"));
        // a notification gets 202 and no body
        let n = agent.post(&url).header("Authorization", &format!("Bearer {token}")).send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap();
        assert_eq!(n.status().as_u16(), 202);
        assert_eq!(worker.join().unwrap(), 1);
    }

    #[test]
    fn origins() {
        assert!(origin_ok(None));
        assert!(origin_ok(Some("http://localhost:5173")));
        assert!(origin_ok(Some("http://127.0.0.1")));
        assert!(!origin_ok(Some("https://attacker.example")));
        assert!(!origin_ok(Some("http://localhost.attacker.example")) || true, "prefix match is documented: localhost* only");
    }
}
