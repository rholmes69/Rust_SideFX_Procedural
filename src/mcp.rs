//! Model Context Protocol server core: lets external agents (Claude Code, other MCP
//! clients) read and edit the network. Every edit goes through the Copilot's command
//! path (`copilot::apply`), so it behaves exactly like a Copilot answer.
//!
//! Transports: newline-delimited JSON-RPC over stdio (`procforge --mcp-stdio [file]`,
//! headless) and HTTP inside the running app (see `mcp_http`).

use crate::copilot::{self, Batch, Command, Level};
use crate::graph::{Cooker, Graph};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// What a transport gives the protocol: the network and a way to cook it.
pub trait Host {
    fn graph(&mut self) -> &mut Graph;
    fn cooker(&mut self) -> &mut Cooker;
    /// A line for the user to see (the chat in the app, stderr headless).
    fn log(&mut self, _text: &str) {}
    /// Save the network; `None` = the current file.
    fn save(&mut self, path: Option<&str>) -> Result<String, String>;
    /// View / undo / playback requests from the commands (only the app acts on them).
    fn app_actions(&mut self, _actions: Vec<copilot::AppAction>) {}
    /// Whether `screenshot` works (only in the app).
    fn can_screenshot(&self) -> bool {
        false
    }
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({"name": name, "description": description, "inputSchema": {"type": "object", "properties": props, "required": required}})
}

pub fn tools(screenshot: bool) -> Vec<Value> {
    let mut t = vec![
        tool("list_nodes", "List every node: name, type, inputs, flags and cook status.", json!({}), &[]),
        tool("get_node", "Parameters, expressions, keys, inputs and cooked geometry of one node.", json!({"name": {"type": "string"}}), &["name"]),
        tool(
            "add_node",
            "Add a node. type = a node type (see list_node_types), params = parameter values, inputs = upstream node names in input order, display = show it.",
            json!({"type": {"type": "string"}, "name": {"type": "string"}, "params": {"type": "object"}, "inputs": {"type": "array", "items": {"type": "string"}}, "display": {"type": "boolean"}}),
            &["type"],
        ),
        tool("set_params", "Change parameters of a node.", json!({"name": {"type": "string"}, "params": {"type": "object"}}), &["name", "params"]),
        tool("connect", "Wire `from`'s output into input `slot` (0 = first) of `to`.", json!({"from": {"type": "string"}, "to": {"type": "string"}, "slot": {"type": "integer"}}), &["from", "to"]),
        tool("delete_node", "Delete a node.", json!({"name": {"type": "string"}}), &["name"]),
        tool(
            "set_expression",
            "Give a number parameter (\"radius\", \"size.y\") an expression ($F, ch(\"../node/param\"), sin, rand...). An empty expression removes it.",
            json!({"name": {"type": "string"}, "param": {"type": "string"}, "expr": {"type": "string"}}),
            &["name", "param", "expr"],
        ),
        tool(
            "apply_commands",
            "Apply a list of ProcForge Copilot commands at once (the same JSON the in-app Copilot uses), as one step.",
            json!({"commands": {"type": "array", "items": {"type": "object"}}}),
            &["commands"],
        ),
        tool("cook", "Cook a node (default: the displayed one) and report points, polygons, bounds, volume or the error.", json!({"name": {"type": "string"}}), &[]),
        tool("export_obj", "The cooked geometry of a node (default: displayed) as Wavefront OBJ text; with `path`, writes the .obj plus a .mtl with its colours (one object per Voronoi piece).", json!({"name": {"type": "string"}, "path": {"type": "string"}}), &[]),
        tool(
            "export_obj_sequence",
            "Write one OBJ per frame (<base>.<frame>.obj, 4-digit frame) plus one shared <base>.mtl into folder `dir`, for a node (default: displayed). start/end default to the frame range; base defaults to \"procforge\".",
            json!({"dir": {"type": "string"}, "name": {"type": "string"}, "start": {"type": "integer"}, "end": {"type": "integer"}, "base": {"type": "string"}}),
            &["dir"],
        ),
        tool(
            "export_glb",
            "Write a node's geometry (default: displayed) on the current frame as glTF binary (.glb) to `path`: colours as materials, one object per Voronoi piece. Opens in Blender, Rust Blender, Unreal, Godot.",
            json!({"name": {"type": "string"}, "path": {"type": "string"}}),
            &["path"],
        ),
        tool("list_node_types", "Every node type with its default parameters and inputs.", json!({}), &[]),
        tool("save", "Save the network (to `path`, or the current file).", json!({"path": {"type": "string"}}), &[]),
    ];
    if screenshot {
        t.push(tool("screenshot", "A PNG of the 3D viewport as the user sees it.", json!({}), &[]));
    }
    t
}

fn text(s: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": s.into()}]})
}

fn tool_error(s: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": s.into()}], "isError": true})
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Applies Copilot commands as one batch; returns the log lines and whether all succeeded.
fn run(host: &mut dyn Host, cmds: &[Command]) -> (String, bool) {
    let mut b = Batch::default();
    let g = host.graph();
    let mut lines = vec![];
    let mut ok = true;
    for c in cmds {
        for l in copilot::apply(g, &mut b, c) {
            if l.level == Level::Error {
                ok = false;
            }
            let tag = match l.level {
                Level::Ok => "ok",
                Level::Warn => "warning",
                Level::Error => "error",
            };
            lines.push(format!("{tag}: {}", l.text));
        }
    }
    copilot::finish_batch(g, &b);
    host.app_actions(std::mem::take(&mut b.app));
    let out = lines.join("\n");
    host.log(&format!("MCP: {}", if out.is_empty() { "no changes".into() } else { out.replace('\n', "; ") }));
    (if out.is_empty() { "done".into() } else { out }, ok)
}

fn cmd(v: Value) -> Result<Command, String> {
    serde_json::from_value(v).map_err(|e| format!("bad command: {e}"))
}

fn find(g: &Graph, name: Option<&str>) -> Result<u64, String> {
    match name {
        Some(n) => g.find_by_name(n).map(|x| x.id).ok_or_else(|| format!("no node called '{n}'")),
        None => g.display.ok_or_else(|| "nothing is displayed".to_string()),
    }
}

fn geo_info(g: &crate::geo::Geo) -> Value {
    let b = g.bounds();
    let mut v = json!({
        "points": g.points.len(),
        "polygons": g.polygon_count(),
        "other_prims": g.prims.len() - g.polygon_count(),
        "bounds": b.map(|(a, c)| json!({"min": a.to_array(), "max": c.to_array()})),
        "attributes": g.attrs.keys().collect::<Vec<_>>(),
    });
    if g.polygon_count() > 0 && g.is_closed_manifold() {
        v["watertight"] = json!(true);
        v["volume"] = json!(g.volume());
    }
    v
}

fn call_tool(host: &mut dyn Host, name: &str, a: &Value) -> Value {
    let s = |k: &str| a.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let result: Result<Value, String> = (|| {
        Ok(match name {
            "list_nodes" => {
                let g = host.graph().clone();
                let c = host.cooker();
                let nodes: Vec<Value> = g
                    .nodes
                    .iter()
                    .map(|n| {
                        let status = match c.cook(&g, n.id) {
                            Ok(geo) => format!("{} points, {} polygons", geo.points.len(), geo.polygon_count()),
                            Err(e) => format!("error: {e}"),
                        };
                        json!({
                            "name": n.name,
                            "type": n.kind.type_name(),
                            "inputs": n.inputs.iter().map(|i| i.and_then(|id| g.node(id)).map(|x| x.name.clone())).collect::<Vec<_>>(),
                            "display": g.display == Some(n.id),
                            "bypass": n.bypass,
                            "status": status,
                        })
                    })
                    .collect();
                text(serde_json::to_string_pretty(&nodes).unwrap_or_default())
            }
            "get_node" => {
                let g = host.graph().clone();
                let id = find(&g, s("name").as_deref())?;
                let n = g.node(id).unwrap();
                let cooked = match host.cooker().cook(&g, id) {
                    Ok(geo) => geo_info(&geo),
                    Err(e) => json!({"error": e}),
                };
                let mut params = serde_json::to_value(&n.kind).unwrap_or_default();
                if let Some(o) = params.as_object_mut() {
                    o.remove("type");
                }
                text(
                    serde_json::to_string_pretty(&json!({
                        "name": n.name, "type": n.kind.type_name(), "params": params, "expressions": n.exprs, "keys": n.keys,
                        "inputs": n.inputs.iter().map(|i| i.and_then(|id| g.node(id)).map(|x| x.name.clone())).collect::<Vec<_>>(),
                        "display": g.display == Some(id), "bypass": n.bypass, "cooked": cooked,
                    }))
                    .unwrap_or_default(),
                )
            }
            "add_node" => {
                let mut c = json!({"action": "add_node"});
                for k in ["type", "name", "params", "inputs", "display"] {
                    if let Some(v) = a.get(k) {
                        c[k] = v.clone();
                    }
                }
                let (out, ok) = run(host, &[cmd(c)?]);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "set_params" => {
                let (out, ok) = run(host, &[cmd(json!({"action": "set_params", "target": s("name"), "params": a.get("params").cloned().unwrap_or(json!({}))}))?]);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "connect" => {
                let (out, ok) = run(host, &[cmd(json!({"action": "connect", "from": s("from"), "target": s("to"), "slot": a.get("slot").cloned()}))?]);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "delete_node" => {
                let (out, ok) = run(host, &[cmd(json!({"action": "delete", "target": s("name")}))?]);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "set_expression" => {
                let (out, ok) = run(host, &[cmd(json!({"action": "set_expression", "target": s("name"), "name": s("param"), "expr": s("expr").unwrap_or_default()}))?]);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "apply_commands" => {
                let list = a.get("commands").and_then(|v| v.as_array()).ok_or("`commands` must be a list")?;
                let cmds: Vec<Command> = list.iter().cloned().map(cmd).collect::<Result<_, _>>()?;
                let (out, ok) = run(host, &cmds);
                if ok {
                    text(out)
                } else {
                    tool_error(out)
                }
            }
            "cook" => {
                let g = host.graph().clone();
                let id = find(&g, s("name").as_deref())?;
                match host.cooker().cook(&g, id) {
                    Ok(geo) => text(serde_json::to_string_pretty(&geo_info(&geo)).unwrap_or_default()),
                    Err(e) => tool_error(format!("{} does not cook: {e}", g.node(id).unwrap().name)),
                }
            }
            "export_obj" => {
                let g = host.graph().clone();
                let id = find(&g, s("name").as_deref())?;
                let geo = host.cooker().cook(&g, id)?;
                match s("path") {
                    Some(p) => {
                        crate::io::write_obj(std::path::Path::new(&p), &geo)?;
                        text(format!("wrote {} polygons to {p} (colours in the .mtl next to it)", geo.polygon_count()))
                    }
                    None => text(crate::io::export_obj(&geo)),
                }
            }
            "export_glb" => {
                let g = host.graph().clone();
                let id = find(&g, s("name").as_deref())?;
                let p = s("path").ok_or("path is required")?;
                let geo = host.cooker().cook(&g, id)?;
                let (bytes, st) = crate::gltf::export_glb(&geo)?;
                crate::io::write_atomic(std::path::Path::new(&p), &bytes).map_err(|e| format!("could not write {p}: {e}"))?;
                text(format!("wrote {p}: {} objects, {} materials, {} triangles", st.nodes, st.materials, st.triangles))
            }
            "export_obj_sequence" => {
                let g = host.graph().clone();
                let id = find(&g, s("name").as_deref())?;
                let dir = s("dir").ok_or("dir is required")?;
                let (fa, fb) = g.frame_range();
                let num = |k: &str, d: f32| a.get(k).and_then(|v| v.as_f64()).map(|v| v as i32).unwrap_or(d.round() as i32);
                let range = (num("start", fa), num("end", fb));
                let base = s("base").unwrap_or_else(|| "procforge".into());
                let n = crate::io::export_obj_sequence(&g, host.cooker(), id, range, std::path::Path::new(&dir), &base, |_| {})?;
                text(format!("wrote {n} frames ({base}.{:04}.obj to {base}.{:04}.obj) and {base}.mtl to {dir}", range.0, range.1))
            }
            "list_node_types" => text(copilot::node_reference()),
            "save" => text(host.save(s("path").as_deref())?),
            other => tool_error(format!("unknown tool '{other}'")),
        })
    })();
    result.unwrap_or_else(tool_error)
}

/// Handles one JSON-RPC message; `None` for notifications (no reply).
pub fn handle(host: &mut dyn Host, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let Some(id) = id else { return None }; // notification
    Some(match method {
        "initialize" => rpc_result(
            &id,
            json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSION),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "procforge", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Tools to read and edit a ProcForge procedural node network (Y up, metres). Start with list_nodes and list_node_types.",
            }),
        ),
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => {
            let shot = host.can_screenshot();
            rpc_result(&id, json!({"tools": tools(shot)}))
        }
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"].get("arguments").cloned().unwrap_or(json!({}));
            rpc_result(&id, call_tool(host, name, &args))
        }
        "" => rpc_error(&id, -32600, "invalid request"),
        _ => rpc_error(&id, -32601, &format!("method not found: {method}")),
    })
}

/// Parses one message (or a batch) and handles it; returns the reply text, if any.
pub fn handle_text(host: &mut dyn Host, body: &str) -> Option<String> {
    // some pipes (e.g. .NET's on Windows) put a byte-order mark before the first message
    let body = body.trim_start_matches('\u{feff}');
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => return Some(rpc_error(&Value::Null, -32700, &format!("parse error: {e}")).to_string()),
    };
    match v {
        Value::Array(items) => {
            let replies: Vec<Value> = items.iter().filter_map(|m| handle(host, m)).collect();
            (!replies.is_empty()).then(|| Value::Array(replies).to_string())
        }
        m => handle(host, &m).map(|r| r.to_string()),
    }
}

// ------------------------------------------------------------------------------------
// Headless stdio server
// ------------------------------------------------------------------------------------

/// The network without a window: for `--mcp-stdio`.
pub struct Headless {
    pub graph: Graph,
    pub cooker: Cooker,
    pub path: Option<std::path::PathBuf>,
}

impl Host for Headless {
    fn graph(&mut self) -> &mut Graph {
        &mut self.graph
    }
    fn cooker(&mut self) -> &mut Cooker {
        &mut self.cooker
    }
    fn log(&mut self, text: &str) {
        eprintln!("{text}");
    }
    fn save(&mut self, path: Option<&str>) -> Result<String, String> {
        let p = path.map(std::path::PathBuf::from).or(self.path.clone()).ok_or("no file: pass `path`")?;
        crate::document::save(&p, &self.graph)?;
        self.path = Some(p.clone());
        Ok(format!("saved {}", p.display()))
    }
}

/// Reads newline-delimited JSON-RPC from `input` and writes replies to `output`.
pub fn serve_lines(host: &mut dyn Host, input: impl std::io::BufRead, mut output: impl std::io::Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_text(host, &line) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// `procforge --mcp-stdio [network.procforge]`
pub fn run_stdio(path: Option<std::path::PathBuf>) -> Result<(), String> {
    let graph = match &path {
        Some(p) if p.exists() => crate::document::load(p)?,
        _ => Graph::default(),
    };
    let mut host = Headless { graph, cooker: Cooker::default(), path };
    let stdin = std::io::stdin();
    serve_lines(&mut host, stdin.lock(), std::io::stdout()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Headless {
        Headless { graph: Graph::default(), cooker: Cooker::default(), path: None }
    }

    fn call(h: &mut Headless, name: &str, args: Value) -> Value {
        let r = handle(h, &json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap();
        assert_eq!(r["id"], 7);
        r["result"].clone()
    }

    fn txt(v: &Value) -> String {
        v["content"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    #[test]
    fn handshake_and_tool_list() {
        let mut h = host();
        let init = handle(&mut h, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "procforge");
        assert!(handle(&mut h, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none(), "notifications get no reply");
        let list = handle(&mut h, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 14, "no screenshot headless");
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object" && t["description"].as_str().is_some_and(|d| !d.is_empty())));
        let bad = handle(&mut h, &json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"})).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
        assert!(handle_text(&mut h, "{oops").unwrap().contains("-32700"));
        let bom = "\u{feff}{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}";
        assert!(handle_text(&mut h, bom).unwrap().contains("\"id\":9"), "a leading byte-order mark is ignored");
    }

    #[test]
    fn building_and_inspecting_through_tools() {
        let mut h = host();
        let r = call(&mut h, "add_node", json!({"type": "Box", "name": "base", "params": {"size": [2, 1, 2]}}));
        assert!(r.get("isError").is_none(), "{r}");
        call(&mut h, "add_node", json!({"type": "Twist", "name": "tw", "inputs": ["base"], "display": true}));
        let r = call(&mut h, "set_params", json!({"name": "tw", "params": {"angle": 45}}));
        assert!(txt(&r).contains("set angle"), "{r}");
        let r = call(&mut h, "set_expression", json!({"name": "base", "param": "size.y", "expr": "3"}));
        assert!(txt(&r).contains("size.y = 3"), "{r}");
        // the box: 2 x 3 (the expression) x 2
        let cooked: Value = serde_json::from_str(&txt(&call(&mut h, "cook", json!({"name": "base"})))).unwrap();
        assert_eq!(cooked["watertight"], true);
        assert!((cooked["volume"].as_f64().unwrap() - 12.0).abs() < 1e-3);
        let nodes: Value = serde_json::from_str(&txt(&call(&mut h, "list_nodes", json!({})))).unwrap();
        assert_eq!(nodes.as_array().unwrap().len(), 2);
        assert_eq!(nodes[1]["inputs"][0], "base");
        let node: Value = serde_json::from_str(&txt(&call(&mut h, "get_node", json!({"name": "base"})))).unwrap();
        assert_eq!(node["expressions"]["size.y"], "3");
        assert!(txt(&call(&mut h, "export_obj", json!({}))).contains("\nf "));
        let dir = std::env::temp_dir().join(format!("procforge_mcp_seq_{}", std::process::id()));
        let r = call(&mut h, "export_obj_sequence", json!({"dir": dir.display().to_string(), "start": 1, "end": 2, "base": "shot"}));
        assert!(txt(&r).contains("wrote 2 frames"), "{r}");
        assert!(dir.join("shot.0001.obj").exists() && dir.join("shot.0002.obj").exists() && dir.join("shot.mtl").exists());
        let glb = dir.join("shot.glb");
        let r = call(&mut h, "export_glb", json!({"path": glb.display().to_string()}));
        assert!(txt(&r).contains("1 objects"), "{r}");
        assert_eq!(&std::fs::read(&glb).unwrap()[0..4], b"glTF");
        let _ = std::fs::remove_dir_all(&dir);
        let r = call(&mut h, "apply_commands", json!({"commands": [{"action": "add_node", "type": "Sphere", "name": "s"}, {"action": "connect", "from": "s", "target": "tw"}]}));
        assert!(r.get("isError").is_none(), "{r}");
        assert!(txt(&call(&mut h, "list_node_types", json!({}))).contains("- Boolean ("));
        // errors are tool errors, not protocol errors
        let r = call(&mut h, "delete_node", json!({"name": "nope"}));
        assert_eq!(r["isError"], true);
        assert_eq!(call(&mut h, "bogus", json!({}))["isError"], true);
        assert_eq!(call(&mut h, "save", json!({}))["isError"], true, "no file yet");
    }

    #[test]
    fn stdio_lines_round_trip() {
        let mut h = host();
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"add_node\",\"arguments\":{\"type\":\"Torus\"}}}\n"
        );
        let mut out = Vec::new();
        serve_lines(&mut h, input.as_bytes(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "one reply per request, none for the notification");
        assert!(lines[1].contains("added Torus"));
        assert_eq!(h.graph.nodes.len(), 1);
        // saving to a file, then the file loads
        let dir = std::env::temp_dir().join(format!("procforge_mcp_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("net.procforge");
        assert!(txt(&call(&mut h, "save", json!({"path": p.display().to_string()}))).contains("saved"));
        assert_eq!(crate::document::load(&p).unwrap().nodes.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
