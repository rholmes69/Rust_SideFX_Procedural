//! The AI Copilot's command language: what the model may answer, how it is parsed
//! (leniently, for small local models), and how each command edits the node network.
//!
//! The model answers ONE JSON object: `{"reply": "...", "commands": [{"action": ...}, ...]}`.

use crate::graph::{Graph, NodeId};
use crate::nodes::{Inputs, NodeKind};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub const ACTIONS: &[&str] = &[
    "add_node",
    "set_params",
    "set_expression",
    "connect",
    "disconnect",
    "delete",
    "rename",
    "display",
    "bypass",
    "set_color",
    "set_key",
    "clear_keys",
    "set_frame",
    "set_frame_range",
    "play",
    "stop",
    "collapse_subnet",
    "add_asset",
    "clear",
    "load_example",
    "frame",
    "undo",
    "redo",
    "chat",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Command {
    #[serde(default)]
    pub action: String,
    /// Existing node the command acts on (a name, "selected", "display" or "last").
    #[serde(default, alias = "node", skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Node type for add_node.
    #[serde(default, rename = "type", alias = "node_type", alias = "kind", skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Upstream node names wired into input 1, 2, ... (null leaves a slot empty).
    #[serde(default, alias = "input", deserialize_with = "lenient_names", skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Option<String>>,
    /// Source node for connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Input slot (0-based) for connect / disconnect.
    #[serde(default, alias = "input_index", deserialize_with = "lenient_f64", skip_serializing_if = "Option::is_none")]
    pub slot: Option<f64>,
    #[serde(default, alias = "parameters", skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, deserialize_with = "lenient_bool", skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    /// bypass: true/false; set_key: the number.
    #[serde(default, alias = "enabled", skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Frame for set_key / set_frame.
    #[serde(default, deserialize_with = "lenient_f64", skip_serializing_if = "Option::is_none")]
    pub frame: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Value>,
    /// Expression for set_expression ("" removes it).
    #[serde(default, alias = "expression", skip_serializing_if = "Option::is_none")]
    pub expr: Option<String>,
    /// Anything else: small models often put parameters at the top level.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn lenient_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?.and_then(|v| as_bool(&v)))
}

fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn lenient_names<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Option<String>>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => s.split(',').map(|x| Some(x.trim().to_string())).filter(|x| x.as_ref().is_some_and(|s| !s.is_empty())).collect(),
        Some(Value::Array(a)) => a
            .into_iter()
            .map(|v| match v {
                Value::String(s) if !s.trim().is_empty() && s != "null" => Some(s.trim().to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
}

// ---------------------------------------------------------------------------------------
// Schema and prompt
// ---------------------------------------------------------------------------------------

pub fn node_type_names() -> Vec<&'static str> {
    NodeKind::catalog().iter().map(|k| k.type_name()).collect()
}

/// JSON schema for the whole answer (Ollama uses it to constrain decoding).
pub fn command_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "reply": {"type": "string"},
            "commands": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ACTIONS},
                        "target": {"type": "string"},
                        "type": {"type": "string", "enum": node_type_names()},
                        "name": {"type": "string"},
                        "inputs": {"type": "array", "items": {"type": "string"}},
                        "from": {"type": "string"},
                        "slot": {"type": "number"},
                        "params": {"type": "object"},
                        "display": {"type": "boolean"},
                        "value": {},
                        "frame": {"type": "number"},
                        "start": {"type": "number"},
                        "end": {"type": "number"},
                        "color": {"type": "string"},
                        "expr": {"type": "string"}
                    },
                    "required": ["action"]
                }
            }
        },
        "required": ["reply", "commands"]
    })
}

/// One line per node type with its default parameters, generated from the catalog.
pub fn node_reference() -> String {
    let mut s = String::new();
    for k in NodeKind::catalog() {
        if matches!(k, NodeKind::Subnet { .. } | NodeKind::SubnetInput { .. }) {
            continue; // made in the editor (collapse) or from the asset library
        }
        let mut params = serde_json::to_value(&k).unwrap_or_default();
        if let Some(o) = params.as_object_mut() {
            o.remove("type");
        }
        let ins = match k.inputs() {
            Inputs::Fixed(l) if l.is_empty() => "no inputs".to_string(),
            Inputs::Fixed(l) => format!("inputs: {}", l.join(", ")),
            Inputs::Variadic => "any number of inputs".to_string(),
        };
        let p = if params.as_object().is_some_and(|o| o.is_empty()) { "no params".to_string() } else { format!("params {params}") };
        s += &format!("- {} ({}): {}. {p}; {ins}\n", k.type_name(), k.category(), k.description());
    }
    s
}

pub const EXAMPLE_REQUEST: &str = "make a rounded box on the ground and scatter 20 small red spheres on it";

pub const EXAMPLE_ANSWER: &str = r#"{"reply":"Built a smoothed box with 20 red spheres scattered over it.","commands":[{"action":"add_node","type":"Box","name":"base","params":{"size":[2,1,2],"center":[0,0.5,0],"divisions":2}},{"action":"add_node","type":"Subdivide","name":"smooth","inputs":["base"],"params":{"iterations":2}},{"action":"add_node","type":"Scatter","name":"pts","inputs":["smooth"],"params":{"count":20,"seed":1}},{"action":"add_node","type":"Sphere","name":"ball","params":{"radius":0.12,"center":[0,0,0],"rows":10,"cols":16}},{"action":"add_node","type":"Color","name":"red","inputs":["ball"],"params":{"color":[0.9,0.15,0.1]}},{"action":"add_node","type":"CopyToPoints","name":"balls","inputs":["red","pts"]},{"action":"add_node","type":"Merge","name":"all","inputs":["smooth","balls"]},{"action":"add_node","type":"Null","name":"OUT","inputs":["all"],"display":true}]}"#;

pub fn system_prompt(scene: &str) -> String {
    format!(
        r##"You are the AI Copilot inside "ProcForge", a node-based procedural 3D modeling app.
You build and edit a network of nodes. Geometry flows along wires from a node's output into the
inputs of the nodes below it; the node with the display flag is what the viewport shows.

COORDINATES: Y is up, X right, Z towards the viewer. 1 unit = 1 metre; the ground is y = 0.
"center" parameters are the centre of the shape, so a Box of height h sits on the ground with
center y = h/2, and a Sphere of radius r with center y = r. Grid and Circle lie flat on y = center.y.
Rotations are in degrees. Colours are [r,g,b] from 0 to 1 (or a name like "red" or "#ff8800").

Respond ONLY with JSON: {{"reply": "<one short friendly sentence>", "commands": [ ... ]}}
Each command is an object with "action" plus only the fields it needs:
- add_node: type (a node type below), name (short, unique, used to refer to it later), params
  (only the ones that differ from the defaults), inputs (names of existing or earlier-added nodes,
  in input order), display (true on the final node of the network).
- set_params: target (node name), params (only the ones to change).
- set_expression: target, name = a number parameter or one component ("radius", "size.y"),
  expr = math with + - * / ^ % ( ), comparisons and c ? a : b, sin cos sqrt abs min max clamp
  lerp fit rand noise, $F (frame) and $T (seconds) for animation, ch("../node/param") to read
  another node's parameter. expr "" removes the expression.
- connect: from (upstream node), target (downstream node), slot (input number, 0 = first).
- disconnect: target, slot.   delete: target.   rename: target, name.
- display: target (show it in the viewport).   bypass: target, value (true/false).
- set_color: target, color (adds a Color node after the target, or edits it if it is a Color node).
- clear: delete every node (only when the user wants to start over).
- load_example: name = Scattered spheres on terrain | Spiral staircase | Twisted tower | Smooth creature blob.
- ANIMATION: set_key: target, name = parameter ("radius", "size.y"), frame, value (a number),
  optional interp = smooth | linear | constant. Key a parameter at two or more frames to animate
  it. clear_keys: target (optional name). set_frame_range: start, end. set_frame: frame. play / stop.
  ($F in an expression also animates, e.g. rotate.y = $F * 3 for a turntable.)
- SUBNETS: collapse_subnet: inputs = names of the nodes to group (one of them may feed the rest of
  the network), name. add_asset: name = an asset from the user's library, inputs, display.
- frame: fit the view to the geometry.   undo / redo.
- chat: when the user only asks a question (put the answer in reply, no other commands).
"target" can also be "display" (the displayed node), "selected" or "last" (the last node you added).

NODE TYPES (defaults shown; Generate nodes have no inputs):
{nodes}
HOW TO BUILD WELL:
- Build top to bottom: generators first, then modifiers, then Merge the parts, and end with a Null
  named OUT that has display true. To change an existing model, edit parameters with set_params
  instead of rebuilding, and add new nodes after the displayed node.
- CopyToPoints needs input 1 = the shape to copy and input 2 = points (from Scatter, or any
  geometry's points). Scatter needs polygons and writes the point attributes N (surface normal)
  and pscale (1). CopyToPoints scales each copy by pscale and, with align, stands it along N.
  Vary sizes with AttribRandomize (name pscale) between Scatter and CopyToPoints.
  Subdivide smooths (2 iterations is plenty).
- Boolean: input 1 = A, input 2 = B; operation 0 union, 1 subtract (holes: A minus B), 2 intersect.
  Both inputs must be closed solids. PolyBevel rounds the edges of a closed solid (segments 1 = chamfer).
- VoronoiFracture breaks a closed solid into count pieces (or one piece per point of input 2, e.g. a
  Scatter, for denser cracks where the points are). Each point gets piece and center (the piece's
  centre), so PointExpression can move whole pieces together, e.g. target P.y with
  $TY + 2 * exp(-(@center.x * @center.x + @center.z * @center.z)) lifts the pieces near the origin.
- PointExpression is NOT VEX: it computes ONE number per point and writes it to target, which is
  one component (P.x, P.y, P.z, N.x...) or a float attribute (pscale, or a new name like r).
  Its expr is a plain parameter: set it with add_node/set_params params {{"expr": "..."}}, never
  set_expression. There are no vectors: no vector(), normalize(), dot(), length(), {{x,y,z}}, no
  @P + ... and no semicolons. Read the position as $TX $TY $TZ (or @P.x @P.y @P.z); $PT is the
  point number, $NPT the count, $F the frame, $T seconds (24 fps); @name / @name.x read attributes.
  Functions: sin cos tan asin acos atan atan2 sqrt abs exp log pow min max clamp lerp fit
  smoothstep(e0, e1, x) floor ceil rand(x) noise(x[, y, z]).
  To move points in 3D, chain three nodes (targets P.x, then P.z, then P.y). To reuse a value,
  write it to an attribute first (target r, expr sqrt($TX*$TX + $TZ*$TZ)) and read @r later.
  Motion over time: t = max($T - start, 0); ballistic height = $TY + v * t - 4.9 * t * t, with
  max(..., ground) so it stops on the ground.
- Curve makes a smooth path through points; Sweep moves a profile (input 2, or a circle of radius)
  along a path (input 1) for pipes, rails, handles; Revolve spins a profile curve in the XY plane
  (x = distance from the axis) around Y for vases, bottles, wheels.
- Keep counts sensible (under 500 copies, rows/cols under 200).
- Give every Color node a colour; use Color after a shape, before it is merged.

CURRENT NETWORK:
{scene}"##,
        nodes = node_reference()
    )
}

/// One line per node type with only parameter names (arrays marked `[n]`): the compact
/// reference for small local models on slow machines.
pub fn node_reference_compact() -> String {
    let mut s = String::new();
    for k in NodeKind::catalog() {
        if matches!(k, NodeKind::Subnet { .. } | NodeKind::SubnetInput { .. }) {
            continue;
        }
        let v = serde_json::to_value(&k).unwrap_or_default();
        let params: Vec<String> = v
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(k, _)| *k != "type")
                    .map(|(k, v)| match v.as_array() {
                        Some(a) => format!("{k}[{}]", a.len()),
                        None => k.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ins = match k.inputs() {
            Inputs::Fixed(l) => l.len().to_string(),
            Inputs::Variadic => "n".into(),
        };
        s += &format!("{} in:{ins} {}\n", k.type_name(), params.join(" "));
    }
    s
}

pub const EXAMPLE_REQUEST_COMPACT: &str = "a red ball on a box";

pub const EXAMPLE_ANSWER_COMPACT: &str = r#"{"reply":"Added a red ball on a box.","commands":[{"action":"add_node","type":"Box","name":"base","params":{"size":[1,1,1],"center":[0,0.5,0]}},{"action":"add_node","type":"Sphere","name":"ball","params":{"radius":0.3,"center":[0,1.3,0]}},{"action":"add_node","type":"Color","name":"red","inputs":["ball"],"params":{"color":"red"}},{"action":"add_node","type":"Merge","name":"OUT","inputs":["base","red"],"display":true}]}"#;

/// A much shorter system prompt (about a third of the full one) for small local models.
pub fn system_prompt_compact(scene: &str) -> String {
    format!(
        r##"You edit a ProcForge node network (procedural 3D). Y is up, metres, ground y=0; "center" is a shape's centre.
Answer ONLY JSON: {{"reply":"short sentence","commands":[...]}}
Actions: add_node(type,name,params,inputs[names],display) set_params(target,params) connect(from,target,slot)
set_expression(target,name,expr: math, $F, ch("../node/param"))
disconnect(target,slot) delete(target) rename(target,name) display(target) bypass(target,value)
set_color(target,color) set_key(target,name,frame,value) set_frame_range(start,end) play stop
collapse_subnet(inputs,name) add_asset(name,inputs) clear frame undo redo chat. target may be "display" or "last".
Node types (in:inputs, then params):
{nodes}Merge parts, give the last node display true. Edit existing nodes with set_params; don't rebuild.
PointExpression: one number per point into target (P.x, P.y, P.z or an attribute); no vectors or VEX;
use $TX $TY $TZ $PT $F $T and @attr / @attr.x; set its expr with params, not set_expression.
NETWORK:
{scene}"##,
        nodes = node_reference_compact()
    )
}

/// Small edits to an existing network ("make it taller", "more spheres") that a fast
/// model can handle; new builds go to the builder.
pub fn is_quick_edit(text: &str, network_empty: bool) -> bool {
    if network_empty {
        return false;
    }
    let t = text.to_ascii_lowercase();
    let words = t.split_whitespace().count();
    let build_words = ["build", "create", "make a ", "make an ", "model ", "design", "generate", "add a ", "add an ", "scene", "from scratch", "picture"];
    if words > 14 || build_words.iter().any(|w| t.contains(w)) {
        return false;
    }
    let edit_words = [
        "bigger", "smaller", "taller", "shorter", "wider", "narrower", "thicker", "thinner", "more", "less", "fewer", "larger", "higher", "lower", "increase",
        "decrease", "double", "half", "rotate", "move", "change", "set ", "twist", "smooth", "rename", "colour", "color", "turn ", "make it", "make the",
    ];
    edit_words.iter().any(|w| t.contains(w))
}

/// Fixed prompts for comparing models: each must produce a network that cooks.
pub const BENCHMARK: &[&str] = &[
    "a table with four legs and a red top",
    "a snowman made of three spheres with an orange cone nose",
    "a ring of 12 small cubes around a tall cylinder",
    "scatter 40 small spheres on a bumpy terrain",
    "a spiral of 20 boxes rising upwards",
    "a smooth rounded blob, light green",
    "a twisted tower made of a tall box",
    "a torus with small spheres copied onto its points",
];

/// How a benchmark answer did: cooked cleanly, polygon count, or the error.
#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    pub ok: bool,
    pub nodes: usize,
    pub polygons: usize,
    pub error: Option<String>,
}

pub fn score(g: &Graph) -> Score {
    let Some(d) = g.display else {
        return Score { ok: false, nodes: g.nodes.len(), polygons: 0, error: Some("nothing displayed".into()) };
    };
    match crate::graph::Cooker::default().cook(g, d) {
        Ok(geo) if geo.prims.is_empty() => Score { ok: false, nodes: g.nodes.len(), polygons: 0, error: Some("no geometry".into()) },
        Ok(geo) => Score { ok: true, nodes: g.nodes.len(), polygons: geo.polygon_count(), error: None },
        Err(e) => Score { ok: false, nodes: g.nodes.len(), polygons: 0, error: Some(e) },
    }
}

// ---------------------------------------------------------------------------------------
// Parsing the model's answer
// ---------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct AiOut {
    #[serde(default)]
    reply: String,
    #[serde(default)]
    commands: Vec<Value>,
}

/// Parses a complete answer; tolerant of code fences, <think> blocks, bare arrays and trailing text.
pub fn parse_ai_content(content: &str) -> Result<(String, Vec<Command>), String> {
    let mut s = content.trim();
    if let Some(end) = s.find("</think>") {
        s = s[end + 8..].trim();
    }
    let s = s.trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let start = s.find(['{', '[']).ok_or_else(|| format!("the model did not answer in JSON: {}", short(content)))?;
    let s = &s[start..];
    let out: AiOut = if s.starts_with('[') {
        let mut de = serde_json::Deserializer::from_str(s).into_iter::<Vec<Value>>();
        AiOut { reply: String::new(), commands: de.next().ok_or("empty answer")?.map_err(|e| format!("invalid JSON from the model: {e}"))? }
    } else {
        let mut de = serde_json::Deserializer::from_str(s).into_iter::<Value>();
        let v = de.next().ok_or("empty answer")?.map_err(|e| format!("invalid JSON from the model: {e}"))?;
        if v.get("action").is_some() {
            AiOut { reply: String::new(), commands: vec![v] }
        } else {
            serde_json::from_value(v).map_err(|e| e.to_string())?
        }
    };
    let cmds = out.commands.into_iter().filter_map(|c| serde_json::from_value::<Command>(c).ok()).filter(|c| !c.action.is_empty()).collect();
    Ok((out.reply, cmds))
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(160).collect();
    if s.chars().count() > 160 {
        format!("{t}...")
    } else {
        t
    }
}

/// Incremental parser for the streamed answer: yields each command as soon as its
/// closing brace arrives, and the reply text as it grows.
#[derive(Default)]
pub struct StreamParser {
    pub buf: String,
    scanned: usize,
    in_string: bool,
    escape: bool,
    depth: i32,
    cmds_start: Option<usize>,
    obj_start: Option<usize>,
    pub emitted: usize,
}

impl StreamParser {
    pub fn push(&mut self, chunk: &str) -> Vec<Command> {
        self.buf.push_str(chunk);
        let mut out = vec![];
        if self.cmds_start.is_none() {
            if let Some(k) = find_key(&self.buf, "commands") {
                if let Some(b) = self.buf[k..].find('[') {
                    self.cmds_start = Some(k + b + 1);
                    self.scanned = k + b + 1;
                }
            }
        }
        if self.cmds_start.is_none() {
            return out;
        }
        let bytes = self.buf.as_bytes();
        let mut i = self.scanned;
        while i < bytes.len() {
            let c = bytes[i];
            if self.in_string {
                if self.escape {
                    self.escape = false;
                } else if c == b'\\' {
                    self.escape = true;
                } else if c == b'"' {
                    self.in_string = false;
                }
            } else {
                match c {
                    b'"' => self.in_string = true,
                    b'{' => {
                        if self.depth == 0 {
                            self.obj_start = Some(i);
                        }
                        self.depth += 1;
                    }
                    b'}' => {
                        self.depth -= 1;
                        if self.depth == 0 {
                            if let Some(s) = self.obj_start.take() {
                                if let Ok(cmd) = serde_json::from_str::<Command>(&self.buf[s..=i]) {
                                    if !cmd.action.is_empty() {
                                        out.push(cmd);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        self.scanned = i;
        self.emitted += out.len();
        out
    }

    /// Best-effort decode of the (possibly incomplete) "reply" string.
    pub fn reply_so_far(&self) -> String {
        let Some(k) = find_key(&self.buf, "reply") else { return String::new() };
        let rest = &self.buf[k..];
        let Some(q) = rest.find('"') else { return String::new() };
        let mut out = String::new();
        let mut chars = rest[q + 1..].chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('u') => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            out.push(c);
                        }
                    }
                    Some(c) => out.push(c),
                    None => break,
                },
                c => out.push(c),
            }
        }
        out
    }
}

fn find_key(s: &str, key: &str) -> Option<usize> {
    let pat = format!("\"{key}\"");
    let k = s.find(&pat)? + pat.len();
    let colon = s[k..].find(':')?;
    Some(k + colon + 1)
}

// ---------------------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------------------

const COLORS: &[(&str, [f32; 3])] = &[
    ("red", [0.9, 0.15, 0.12]),
    ("dark red", [0.5, 0.05, 0.05]),
    ("orange", [0.95, 0.55, 0.15]),
    ("yellow", [0.95, 0.85, 0.2]),
    ("gold", [0.9, 0.7, 0.25]),
    ("green", [0.3, 0.7, 0.3]),
    ("dark green", [0.12, 0.4, 0.15]),
    ("lime", [0.6, 0.9, 0.2]),
    ("blue", [0.2, 0.4, 0.9]),
    ("light blue", [0.5, 0.75, 0.95]),
    ("navy", [0.1, 0.15, 0.45]),
    ("cyan", [0.2, 0.8, 0.85]),
    ("teal", [0.15, 0.55, 0.55]),
    ("purple", [0.55, 0.3, 0.75]),
    ("pink", [0.95, 0.5, 0.7]),
    ("magenta", [0.85, 0.2, 0.7]),
    ("brown", [0.5, 0.33, 0.2]),
    ("wood", [0.65, 0.45, 0.28]),
    ("white", [0.95, 0.95, 0.95]),
    ("grey", [0.55, 0.55, 0.58]),
    ("gray", [0.55, 0.55, 0.58]),
    ("silver", [0.75, 0.75, 0.78]),
    ("black", [0.08, 0.08, 0.09]),
    ("sand", [0.85, 0.75, 0.55]),
    ("stone", [0.6, 0.58, 0.55]),
];

/// A colour name, "#rrggbb", "r,g,b" or an array; components above 1 are taken as 0-255.
pub fn parse_color(v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Array(a) if a.len() >= 3 => {
            let c: Vec<f32> = a.iter().take(3).filter_map(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))).map(|x| x as f32).collect();
            if c.len() < 3 {
                return None;
            }
            let scale = if c.iter().any(|x| *x > 1.0) { 255.0 } else { 1.0 };
            Some([c[0] / scale, c[1] / scale, c[2] / scale].map(|x| x.clamp(0.0, 1.0)))
        }
        Value::String(s) => {
            let s = s.trim().to_ascii_lowercase();
            if let Some(hex) = s.strip_prefix('#') {
                if hex.len() == 6 {
                    let p = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|x| x as f32 / 255.0);
                    return Some([p(0)?, p(2)?, p(4)?]);
                }
                return None;
            }
            if s.contains(',') {
                let parts: Vec<Value> = s.split(',').map(|x| json!(x.trim())).collect();
                return parse_color(&Value::Array(parts));
            }
            COLORS.iter().find(|(n, _)| *n == s).or_else(|| COLORS.iter().find(|(n, _)| s.ends_with(n))).map(|(_, c)| *c)
        }
        _ => None,
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Converts `v` to the JSON shape of the existing parameter value `cur`.
fn coerce(key: &str, cur: &Value, v: &Value) -> Result<Value, String> {
    if key == "color" {
        return parse_color(v).map(|c| json!(c)).ok_or_else(|| format!("'{v}' is not a colour"));
    }
    if key == "axis" {
        if let Some(s) = v.as_str() {
            let i = match s.trim().to_ascii_lowercase().as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                other => other.parse().map_err(|_| format!("axis must be x, y or z, not '{s}'"))?,
            };
            return Ok(json!(i));
        }
    }
    match cur {
        Value::Array(c) => {
            let n = c.len();
            let items: Vec<Value> = match v {
                Value::Array(a) => a.clone(),
                Value::String(s) if s.contains(',') => s.split(',').map(|x| json!(x.trim())).collect(),
                other => vec![other.clone(); n],
            };
            let mut out = c.clone();
            for (i, it) in items.iter().take(n).enumerate() {
                out[i] = json!(num(it).ok_or_else(|| format!("'{it}' is not a number"))?);
            }
            Ok(Value::Array(out))
        }
        Value::Number(n) if n.is_u64() => {
            let x = num(v).ok_or_else(|| format!("'{v}' is not a number"))?;
            Ok(json!(x.round().max(0.0) as u64))
        }
        Value::Number(_) => Ok(json!(num(v).ok_or_else(|| format!("'{v}' is not a number"))?)),
        Value::Bool(_) => Ok(json!(as_bool(v).ok_or_else(|| format!("'{v}' is not true/false"))?)),
        Value::String(_) => Ok(json!(v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))),
        _ => Ok(v.clone()),
    }
}

fn key_alias(k: &str) -> String {
    let k = k.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    match k.as_str() {
        "position" | "centre" | "pos" | "location" => "center",
        "translation" | "offset_by" => "translate",
        "rotation" => "rotate",
        "colour" | "rgb" => "color",
        "levels" | "subdivisions" | "level" => "iterations",
        "number" | "amount" | "num_points" | "points_count" => "count",
        "radius_outer" | "major_radius" | "ring_radius" => "radius_major",
        "radius_inner" | "minor_radius" | "tube_radius" => "radius_minor",
        "segments" => "cols",
        _ => return k,
    }
    .to_string()
}

/// Applies parameter changes to a node; returns the new node and warnings for ignored keys.
pub fn apply_params(kind: &NodeKind, params: &Map<String, Value>) -> Result<(NodeKind, Vec<String>), String> {
    let mut obj = serde_json::to_value(kind).map_err(|e| e.to_string())?;
    let map = obj.as_object_mut().ok_or("node has no parameters")?;
    let mut warnings = vec![];
    for (k, v) in params {
        let key = key_alias(k);
        if key == "type" {
            continue;
        }
        let Some(cur) = map.get(&key).cloned() else {
            let valid: Vec<&String> = map.keys().filter(|k| *k != "type").collect();
            warnings.push(format!("{} has no parameter '{k}' (valid: {})", kind.type_name(), valid.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
            continue;
        };
        match coerce(&key, &cur, v) {
            Ok(nv) => {
                map.insert(key, nv);
            }
            Err(e) => warnings.push(format!("{k}: {e}")),
        }
    }
    let kind: NodeKind = serde_json::from_value(obj).map_err(|e| format!("bad parameters: {e}"))?;
    Ok((kind, warnings))
}

// ---------------------------------------------------------------------------------------
// Applying commands to the network
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    pub level: Level,
    pub text: String,
}

/// Things only the app can do (view, undo, examples).
#[derive(Clone, Debug, PartialEq)]
pub enum AppAction {
    Frame,
    Undo,
    Redo,
    SetFrame(f32),
    Play,
    Stop,
}

/// State that lives for one answer (so later commands can refer to earlier ones).
#[derive(Default)]
pub struct Batch {
    /// Name the model used -> node id actually created.
    pub names: HashMap<String, NodeId>,
    pub last: Option<NodeId>,
    pub selected: Option<NodeId>,
    /// Nodes added or changed by this answer.
    pub touched: Vec<NodeId>,
    pub app: Vec<AppAction>,
}

fn resolve(g: &Graph, b: &Batch, name: &str) -> Option<NodeId> {
    let n = name.trim();
    match n.to_ascii_lowercase().as_str() {
        "display" | "displayed" | "it" | "output" => return g.display,
        "selected" | "this" => return b.selected.or(g.display),
        "last" => return b.last,
        _ => {}
    }
    if let Some(id) = b.names.get(n) {
        if g.node(*id).is_some() {
            return Some(*id);
        }
    }
    g.find_by_name(n).map(|x| x.id).or_else(|| g.nodes.iter().find(|x| x.name.eq_ignore_ascii_case(n)).map(|x| x.id))
}

fn node_name(g: &Graph, id: NodeId) -> String {
    g.node(id).map(|n| n.name.clone()).unwrap_or_default()
}

/// A free spot under `below` (or right of everything).
fn place(g: &Graph, below: Option<NodeId>) -> [f32; 2] {
    let mut p = match below.and_then(|b| g.node(b)) {
        Some(n) => [n.pos[0], n.pos[1] + 70.0],
        None => {
            let x = g.nodes.iter().map(|n| n.pos[0]).fold(f32::MIN, f32::max);
            if x == f32::MIN {
                [0.0, 0.0]
            } else {
                [x + 190.0, 0.0]
            }
        }
    };
    while g.nodes.iter().any(|n| (n.pos[0] - p[0]).abs() < 150.0 && (n.pos[1] - p[1]).abs() < 40.0) {
        p[0] += 190.0;
    }
    p
}

fn merged_params(c: &Command) -> Map<String, Value> {
    let mut m = c.params.as_ref().and_then(|p| p.as_object().cloned()).unwrap_or_default();
    // top-level leftovers are parameters too (a common small-model habit)
    for (k, v) in &c.extra {
        m.entry(k.clone()).or_insert_with(|| v.clone());
    }
    if let Some(col) = &c.color {
        m.entry("color".to_string()).or_insert_with(|| col.clone());
    }
    m
}

fn ok(text: impl Into<String>) -> LogLine {
    LogLine { level: Level::Ok, text: text.into() }
}
fn warn(text: impl Into<String>) -> LogLine {
    LogLine { level: Level::Warn, text: text.into() }
}
fn err(text: impl Into<String>) -> LogLine {
    LogLine { level: Level::Error, text: text.into() }
}

/// Applies one command; returns log lines for the chat (one per effect or problem).
pub fn apply(g: &mut Graph, b: &mut Batch, c: &Command) -> Vec<LogLine> {
    let action = c.action.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let target = c.target.as_deref().map(|t| resolve(g, b, t));
    let need_target = |what: &str| -> Result<NodeId, LogLine> {
        match (&c.target, target) {
            (_, Some(Some(id))) => Ok(id),
            (Some(t), _) => Err(err(format!("{what}: no node called '{t}'"))),
            (None, _) => Err(err(format!("{what}: which node? (target is missing)"))),
        }
    };
    let mut log = vec![];
    match action.as_str() {
        "add_node" | "add" | "create" | "create_node" => {
            let ty = c.node_type.clone().or_else(|| c.extra.get("node_type").and_then(|v| v.as_str()).map(String::from));
            let Some(ty) = ty else { return vec![err("add_node: missing \"type\"")] };
            let Some(kind) = NodeKind::catalog().into_iter().find(|k| k.type_name().eq_ignore_ascii_case(ty.trim()) || k.type_name().to_ascii_lowercase() == ty.trim().to_ascii_lowercase().replace([' ', '_'], "")) else {
                return vec![err(format!("add_node: unknown node type '{ty}'"))];
            };
            let mut params = merged_params(c);
            for k in ["node_type", "inputs", "input"] {
                params.remove(k);
            }
            let (kind, warnings) = match apply_params(&kind, &params) {
                Ok(x) => x,
                Err(e) => return vec![err(format!("add_node {ty}: {e}"))],
            };
            log.extend(warnings.into_iter().map(warn));
            // inputs
            let mut ups = vec![];
            for (slot, n) in c.inputs.iter().enumerate() {
                if let Some(n) = n {
                    match resolve(g, b, n) {
                        Some(id) => ups.push((slot, id)),
                        None => log.push(warn(format!("input {}: no node called '{n}'", slot + 1))),
                    }
                }
            }
            let pos = place(g, ups.first().map(|u| u.1));
            let type_name = kind.type_name();
            let id = g.add(kind, pos);
            // a name the model asked for (small models sometimes put it in "target")
            let wanted = c.name.clone().or_else(|| c.target.clone().filter(|_| target == Some(None)));
            if let Some(w) = &wanted {
                g.rename(id, w);
                b.names.insert(w.trim().to_string(), id);
            }
            for (slot, up) in ups {
                if let Err(e) = g.connect(up, id, slot) {
                    log.push(warn(format!("wiring {} into {}: {e}", node_name(g, up), node_name(g, id))));
                }
            }
            if c.display == Some(true) {
                g.display = Some(id);
            }
            b.last = Some(id);
            b.selected = Some(id);
            b.touched.push(id);
            log.insert(0, ok(format!("added {type_name} '{}'", node_name(g, id))));
        }
        "set_params" | "set_param" | "set" | "edit" | "modify" => {
            let id = match need_target("set_params") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let params = merged_params(c);
            if params.is_empty() {
                return vec![warn("set_params: no parameters given")];
            }
            let kind = g.node(id).unwrap().kind.clone();
            match apply_params(&kind, &params) {
                Ok((k, warnings)) => {
                    let changed: Vec<String> = params.keys().cloned().collect();
                    g.node_mut(id).unwrap().kind = k;
                    b.touched.push(id);
                    log.push(ok(format!("set {} on '{}'", changed.join(", "), node_name(g, id))));
                    log.extend(warnings.into_iter().map(warn));
                }
                Err(e) => log.push(err(format!("set_params: {e}"))),
            }
            if c.display == Some(true) {
                g.display = Some(id);
            }
        }
        "set_expression" | "expression" | "set_expr" => {
            let id = match need_target("set_expression") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let Some(key) = c.name.clone().or_else(|| c.extra.get("param").and_then(|v| v.as_str()).map(String::from)) else {
                return vec![err("set_expression: which parameter? (name is missing)")];
            };
            let key = key.trim().to_string();
            let src = c.expr.clone().unwrap_or_default();
            let node_name = node_name(g, id);
            // a text parameter (PointExpression's expr or target) is set directly, not as an expression
            let kind = g.node(id).unwrap().kind.clone();
            let is_text = serde_json::to_value(&kind).ok().and_then(|v| v.get(key_alias(&key)).map(|p| p.is_string())).unwrap_or(false);
            if is_text && !src.trim().is_empty() {
                let mut params = Map::new();
                params.insert(key.clone(), Value::String(src.trim().to_string()));
                return match apply_params(&kind, &params) {
                    Ok((k, warnings)) => {
                        g.node_mut(id).unwrap().kind = k;
                        g.node_mut(id).unwrap().exprs.remove(&key);
                        b.touched.push(id);
                        let mut l = vec![ok(format!("set {node_name}/{key} = {}", src.trim()))];
                        l.extend(warnings.into_iter().map(warn));
                        l
                    }
                    Err(e) => vec![err(format!("set_expression: {e}"))],
                };
            }
            if src.trim().is_empty() {
                g.node_mut(id).unwrap().exprs.remove(&key);
                b.touched.push(id);
                return vec![ok(format!("removed the expression on {node_name}/{key}"))];
            }
            if let Err(e) = crate::expr::parse(&src) {
                return vec![err(format!("set_expression {node_name}/{key}: {e}"))];
            }
            let before = g.node(id).unwrap().exprs.clone();
            g.node_mut(id).unwrap().exprs.insert(key.clone(), src.trim().to_string());
            // reject keys the node doesn't have, keeping the old expressions
            if let Err(e) = g.effective_kind(id, 1.0, &std::cell::Cell::new(false)) {
                if e.contains("no parameter") || e.contains("component") || e.contains("not a number") {
                    g.node_mut(id).unwrap().exprs = before;
                    return vec![err(format!("set_expression: {e}"))];
                }
            }
            b.touched.push(id);
            log.push(ok(format!("{node_name}/{key} = {}", src.trim())));
        }
        "connect" | "wire" => {
            let to = match need_target("connect") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let Some(from) = c.from.as_deref().and_then(|f| resolve(g, b, f)) else {
                return vec![err(format!("connect: no source node '{}'", c.from.clone().unwrap_or_default()))];
            };
            let slot = c.slot.map(|s| s.max(0.0) as usize).unwrap_or_else(|| g.node(to).and_then(|n| n.inputs.iter().position(|i| i.is_none())).unwrap_or(0));
            match g.connect(from, to, slot) {
                Ok(()) => {
                    b.touched.push(to);
                    log.push(ok(format!("wired '{}' into input {} of '{}'", node_name(g, from), slot + 1, node_name(g, to))));
                }
                Err(e) => log.push(err(format!("connect: {e}"))),
            }
        }
        "disconnect" | "unwire" => {
            let to = match need_target("disconnect") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let slot = c.slot.unwrap_or(0.0).max(0.0) as usize;
            g.disconnect(to, slot);
            b.touched.push(to);
            log.push(ok(format!("disconnected input {} of '{}'", slot + 1, node_name(g, to))));
        }
        "delete" | "remove" => {
            let id = match need_target("delete") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let name = node_name(g, id);
            g.remove(id);
            log.push(ok(format!("deleted '{name}'")));
        }
        "rename" => {
            let id = match need_target("rename") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let Some(n) = &c.name else { return vec![err("rename: missing \"name\"")] };
            let old = node_name(g, id);
            g.rename(id, n);
            b.names.insert(n.trim().to_string(), id);
            log.push(ok(format!("renamed '{old}' to '{}'", node_name(g, id))));
        }
        "display" | "show" | "set_display" => {
            let id = match need_target("display") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            g.display = Some(id);
            log.push(ok(format!("displaying '{}'", node_name(g, id))));
        }
        "bypass" => {
            let id = match need_target("bypass") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let n = g.node_mut(id).unwrap();
            n.bypass = c.value.as_ref().and_then(as_bool).unwrap_or(!n.bypass);
            let state = if n.bypass { "bypassed" } else { "un-bypassed" };
            b.touched.push(id);
            log.push(ok(format!("{state} '{}'", node_name(g, id))));
        }
        "set_color" | "color" | "colour" => {
            let id = match c.target.as_ref().map(|_| need_target("set_color")).unwrap_or_else(|| g.display.ok_or_else(|| err("set_color: nothing is displayed"))) {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let col = c.color.as_ref().or_else(|| c.params.as_ref().and_then(|p| p.get("color"))).or_else(|| c.extra.get("value"));
            let Some(rgb) = col.and_then(parse_color) else { return vec![err("set_color: missing or unknown colour")] };
            let node = g.node(id).unwrap();
            if let NodeKind::Color { .. } = node.kind {
                g.node_mut(id).unwrap().kind = NodeKind::Color { color: rgb, random: false, seed: 0 };
                b.touched.push(id);
                log.push(ok(format!("recoloured '{}'", node_name(g, id))));
            } else {
                let was_display = g.display == Some(id);
                let pos = place(g, Some(id));
                let new = g.add(NodeKind::Color { color: rgb, random: false, seed: 0 }, pos);
                let _ = g.connect(id, new, 0);
                // re-route anything that read from the target through the colour node
                for (down, slot) in g.outputs_of(id) {
                    if down != new {
                        let _ = g.connect(new, down, slot);
                    }
                }
                if was_display {
                    g.display = Some(new);
                }
                b.last = Some(new);
                b.touched.push(new);
                log.push(ok(format!("added colour '{}' after '{}'", node_name(g, new), node_name(g, id))));
            }
        }
        "clear" | "clear_all" | "new" => {
            let n = g.nodes.len();
            *g = Graph { next_id: g.next_id, ..Default::default() };
            b.names.clear();
            b.last = None;
            b.selected = None;
            log.push(ok(format!("cleared the network ({n} nodes)")));
        }
        "load_example" | "example" => {
            let want = c.name.clone().or(c.target.clone()).unwrap_or_default().to_ascii_lowercase();
            match crate::examples::EXAMPLES.iter().find(|(n, _)| n.to_ascii_lowercase().contains(want.trim()) && !want.trim().is_empty()) {
                Some((n, make)) => {
                    *g = make();
                    b.names.clear();
                    b.last = g.display;
                    log.push(ok(format!("loaded example '{n}'")));
                }
                None => log.push(err(format!("no example called '{want}'"))),
            }
        }
        "set_key" | "key" | "keyframe" => {
            let id = match need_target("set_key") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let Some(key) = c.name.clone() else { return vec![err("set_key: which parameter? (name is missing)")] };
            let Some(frame) = c.frame else { return vec![err("set_key: missing \"frame\"")] };
            let Some(value) = c.value.as_ref().and_then(num) else { return vec![err("set_key: missing a number \"value\"")] };
            let node_name = node_name(g, id);
            let key = key.trim().to_string();
            // check the parameter exists before keeping the key
            let mut probe = serde_json::to_value(&g.node(id).unwrap().kind).unwrap_or_default();
            if crate::graph::read_param(&probe, &key).is_none() {
                probe.as_object_mut().map(|o| o.remove("type"));
                return vec![err(format!("set_key: {node_name} has no number parameter '{key}' (it has {})", probe.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default()))];
            }
            let interp = match c.extra.get("interp").and_then(|v| v.as_str()) {
                Some("linear") => crate::graph::Interp::Linear,
                Some("constant") | Some("step") => crate::graph::Interp::Constant,
                _ => crate::graph::Interp::Smooth,
            };
            let keys = g.node_mut(id).unwrap().keys.entry(key.clone()).or_default();
            crate::graph::set_key(keys, frame as f32, value as f32, interp);
            b.touched.push(id);
            log.push(ok(format!("key {node_name}/{key} = {value} at frame {frame}")));
        }
        "clear_keys" => {
            let id = match need_target("clear_keys") {
                Ok(id) => id,
                Err(e) => return vec![e],
            };
            let n = g.node_mut(id).unwrap();
            match &c.name {
                Some(k) => {
                    n.keys.remove(k.trim());
                }
                None => n.keys.clear(),
            }
            b.touched.push(id);
            log.push(ok(format!("cleared keys on '{}'", node_name(g, id))));
        }
        "set_frame" | "goto_frame" => {
            let Some(f) = c.frame.or_else(|| c.value.as_ref().and_then(num)) else { return vec![err("set_frame: missing \"frame\"")] };
            b.app.push(AppAction::SetFrame(f as f32));
            log.push(ok(format!("frame {f}")));
        }
        "set_frame_range" | "frame_range" => {
            let start = c.extra.get("start").and_then(num);
            let end = c.extra.get("end").and_then(num);
            let (Some(s), Some(e)) = (start, end) else { return vec![err("set_frame_range: needs \"start\" and \"end\"")] };
            if e <= s {
                return vec![err("set_frame_range: end must be after start")];
            }
            g.range = [s as f32, e as f32];
            log.push(ok(format!("frame range {s}-{e}")));
        }
        "play" => {
            b.app.push(AppAction::Play);
            log.push(ok("playing"));
        }
        "stop" | "pause" => {
            b.app.push(AppAction::Stop);
            log.push(ok("stopped"));
        }
        "collapse_subnet" | "collapse" => {
            let mut ids = vec![];
            for n in c.inputs.iter().flatten() {
                match resolve(g, b, n) {
                    Some(id) => ids.push(id),
                    None => return vec![err(format!("collapse_subnet: no node called '{n}'"))],
                }
            }
            if ids.is_empty() {
                return vec![err("collapse_subnet: list the nodes in \"inputs\"")];
            }
            match g.collapse(&ids, c.name.as_deref().unwrap_or("subnet")) {
                Ok(id) => {
                    if let Some(n) = &c.name {
                        b.names.insert(n.clone(), id);
                    }
                    b.last = Some(id);
                    b.touched.push(id);
                    log.push(ok(format!("collapsed {} node(s) into '{}'", ids.len(), node_name(g, id))));
                }
                Err(e) => log.push(err(format!("collapse_subnet: {e}"))),
            }
        }
        "add_asset" => {
            let Some(name) = c.name.clone().or(c.node_type.clone()) else { return vec![err("add_asset: missing the asset \"name\"")] };
            match crate::assets::instance(&crate::assets::default_dir(), &name) {
                Ok(kind) => {
                    let ups: Vec<(usize, NodeId)> = c.inputs.iter().enumerate().filter_map(|(i, n)| n.as_ref().and_then(|n| resolve(g, b, n)).map(|id| (i, id))).collect();
                    let pos = place(g, ups.first().map(|u| u.1));
                    let id = g.add(kind, pos);
                    g.rename(id, &name.to_ascii_lowercase().replace(' ', "_"));
                    for (slot, up) in ups {
                        let _ = g.connect(up, id, slot);
                    }
                    if c.display == Some(true) {
                        g.display = Some(id);
                    }
                    b.last = Some(id);
                    b.touched.push(id);
                    log.push(ok(format!("added asset '{name}' as '{}'", node_name(g, id))));
                }
                Err(e) => log.push(err(format!("add_asset: {e}"))),
            }
        }
        "frame" | "view" | "focus" => {
            b.app.push(AppAction::Frame);
            log.push(ok("framed the view"));
        }
        "undo" => {
            b.app.push(AppAction::Undo);
            log.push(ok("undo"));
        }
        "redo" => {
            b.app.push(AppAction::Redo);
            log.push(ok("redo"));
        }
        "chat" | "answer" | "none" => {}
        other => log.push(err(format!("unknown action '{other}'"))),
    }
    log
}

/// After a batch: make sure something sensible is displayed.
pub fn finish_batch(g: &mut Graph, b: &Batch) {
    if g.display.is_none_or(|d| g.node(d).is_none()) {
        g.display = b.last.filter(|l| g.node(*l).is_some()).or_else(|| g.nodes.last().map(|n| n.id));
    }
}

/// A compact description of the network for the model.
pub fn scene_summary(g: &Graph, status: &dyn Fn(NodeId) -> Option<Result<String, String>>) -> String {
    if g.nodes.is_empty() {
        return "(empty: no nodes yet)".into();
    }
    let mut s = String::new();
    for n in &g.nodes {
        let mut params = serde_json::to_value(&n.kind).unwrap_or_default();
        if let Some(o) = params.as_object_mut() {
            o.remove("type");
        }
        let ins: Vec<String> = n.inputs.iter().filter_map(|i| i.map(|id| node_name(g, id))).collect();
        s += &format!("{}: {} {}", n.name, n.kind.type_name(), params);
        if !ins.is_empty() {
            s += &format!(" <- [{}]", ins.join(", "));
        }
        if !n.exprs.is_empty() {
            s += &format!(" exprs {}", serde_json::to_string(&n.exprs).unwrap_or_default());
        }
        if g.display == Some(n.id) {
            s += " [DISPLAY]";
        }
        if n.bypass {
            s += " [BYPASSED]";
        }
        match status(n.id) {
            Some(Ok(info)) if g.display == Some(n.id) => s += &format!(" => {info}"),
            Some(Err(e)) => s += &format!(" [ERROR: {e}]"),
            _ => {}
        }
        s.push('\n');
    }
    s
}

// ---------------------------------------------------------------------------------------
// Instant commands (no model needed)
// ---------------------------------------------------------------------------------------

/// Simple requests handled by rules, so they're instant and work offline.
pub fn parse_simple(text: &str) -> Option<Vec<Command>> {
    let t = text.trim().trim_end_matches(['.', '!']).to_ascii_lowercase();
    let words: Vec<&str> = t.split_whitespace().collect();
    let cmd = |action: &str| Command { action: action.into(), ..Default::default() };
    let with_target = |action: &str, target: &str| Command { action: action.into(), target: Some(target.into()), ..Default::default() };
    let rest = |n: usize| -> String { words.iter().skip(n).copied().collect::<Vec<_>>().join(" ") };
    let target_of = |s: String| -> String {
        match s.as_str() {
            "" | "it" | "this" | "that" => "display".to_string(),
            other => other.trim_start_matches("the ").trim_end_matches(" node").to_string(),
        }
    };
    match words.as_slice() {
        ["undo"] | ["undo", "that"] | ["undo", "it"] => return Some(vec![cmd("undo")]),
        ["redo"] | ["redo", "that"] => return Some(vec![cmd("redo")]),
        ["frame"] | ["frame", "it"] | ["frame", "all"] | ["zoom", "to", "fit"] | ["fit", "view"] => return Some(vec![cmd("frame")]),
        ["clear"] | ["clear", "all"] | ["start", "over"] | ["new", "network"] => return Some(vec![cmd("clear")]),
        _ => {}
    }
    match words.first().copied() {
        Some("delete") | Some("remove") if words.len() <= 4 => return Some(vec![with_target("delete", &target_of(rest(1)))]),
        Some("display") | Some("show") if words.len() <= 4 => return Some(vec![with_target("display", &target_of(rest(1)))]),
        Some("bypass") if words.len() <= 4 => return Some(vec![with_target("bypass", &target_of(rest(1)))]),
        _ => {}
    }
    // "make it red", "colour it light blue", "make box1 green"
    let color_form = match words.as_slice() {
        ["make", who, ..] | ["color", who, ..] | ["colour", who, ..] | ["paint", who, ..] => Some((*who, rest(2))),
        _ => None,
    };
    if let Some((who, col)) = color_form.filter(|(w, _)| !matches!(*w, "a" | "an" | "the" | "some" | "me")) {
        let col = col.trim_start_matches("in ").to_string();
        if parse_color(&json!(col)).is_some() {
            let mut c = with_target("set_color", &target_of(who.to_string()));
            c.color = Some(json!(col));
            return Some(vec![c]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Cooker;

    fn run(g: &mut Graph, json_answer: &str) -> (Batch, Vec<LogLine>) {
        let (_, cmds) = parse_ai_content(json_answer).unwrap();
        let mut b = Batch::default();
        let mut log = vec![];
        for c in &cmds {
            log.extend(apply(g, &mut b, c));
        }
        finish_batch(g, &b);
        (b, log)
    }

    #[test]
    fn schema_lists_every_action_and_node_type() {
        let s = command_schema();
        let acts = s["properties"]["commands"]["items"]["properties"]["action"]["enum"].as_array().unwrap();
        assert_eq!(acts.len(), ACTIONS.len());
        let types = s["properties"]["commands"]["items"]["properties"]["type"]["enum"].as_array().unwrap();
        assert_eq!(types.len(), NodeKind::catalog().len());
        let p = system_prompt("(empty)");
        for k in NodeKind::catalog().into_iter().filter(|k| !matches!(k, NodeKind::Subnet { .. } | NodeKind::SubnetInput { .. })) {
            assert!(p.contains(&format!("- {} (", k.type_name())), "{}", k.type_name());
        }
        assert!(!p.contains("- Subnet ("), "subnets are made by collapsing, not listed with their contents");
    }

    #[test]
    fn worked_example_builds_a_valid_network() {
        let mut g = Graph::default();
        let (_, log) = run(&mut g, EXAMPLE_ANSWER);
        assert!(log.iter().all(|l| l.level == Level::Ok), "{log:?}");
        assert_eq!(g.nodes.len(), 8);
        let out = g.find_by_name("OUT").unwrap().id;
        assert_eq!(g.display, Some(out));
        let geo = Cooker::default().cook(&g, out).unwrap();
        // the smoothed box plus 20 spheres of 10 rows x 16 cols
        assert!(geo.prims.len() > 20 * 16 * 10);
    }

    #[test]
    fn lenient_parsing_of_small_model_habits() {
        let mut g = Graph::default();
        // params at the top level, numbers as strings, a single input as a string,
        // the name in "target", lowercase type, colour by name
        let answer = r#"```json
        {"reply":"ok","commands":[
          {"action":"add_node","type":"box","target":"crate","size":"2","divisions":"3"},
          {"action":"add_node","type":"Subdivide","name":"smooth","input":"crate","iterations":2.0},
          {"action":"add_node","node_type":"Color","inputs":"smooth","color":"light blue","display":"true"}
        ]}
        ```"#;
        let (_, log) = run(&mut g, answer);
        assert!(log.iter().all(|l| l.level == Level::Ok), "{log:?}");
        let crate_ = g.find_by_name("crate").unwrap();
        assert_eq!(crate_.kind, NodeKind::Box { size: [2.0, 2.0, 2.0], center: [0.0, 0.5, 0.0], divisions: 3 });
        let smooth = g.find_by_name("smooth").unwrap();
        assert_eq!(smooth.inputs, vec![Some(crate_.id)]);
        let col = g.nodes.iter().find(|n| matches!(n.kind, NodeKind::Color { .. })).unwrap();
        assert_eq!(g.display, Some(col.id));
        assert!(matches!(col.kind, NodeKind::Color { color, .. } if (color[2] - 0.95).abs() < 1e-6));
    }

    #[test]
    fn bare_arrays_single_commands_and_think_blocks() {
        assert_eq!(parse_ai_content(r#"[{"action":"frame"}]"#).unwrap().1.len(), 1);
        assert_eq!(parse_ai_content(r#"{"action":"undo"}"#).unwrap().1[0].action, "undo");
        let (r, c) = parse_ai_content("<think>hmm</think>{\"reply\":\"hi\",\"commands\":[]} trailing").unwrap();
        assert_eq!((r.as_str(), c.len()), ("hi", 0));
        assert!(parse_ai_content("I can't do that").is_err());
    }

    #[test]
    fn stream_parser_emits_commands_as_they_close() {
        let mut p = StreamParser::default();
        let mut got = vec![];
        let text = EXAMPLE_ANSWER;
        // feed in awkward 7-byte pieces
        let bytes: Vec<char> = text.chars().collect();
        for chunk in bytes.chunks(7) {
            got.extend(p.push(&chunk.iter().collect::<String>()));
        }
        assert_eq!(got.len(), 8);
        assert_eq!(got[0].node_type.as_deref(), Some("Box"));
        assert!(p.reply_so_far().starts_with("Built a smoothed box"));
        // a half-finished command isn't emitted
        let mut p = StreamParser::default();
        assert!(p.push(r#"{"reply":"x","commands":[{"action":"add_node","type":"Bo"#).is_empty());
        assert_eq!(p.push(r#"x"}]}"#).len(), 1);
    }

    #[test]
    fn every_action_does_something_sensible() {
        let mut g = crate::examples::twisted_tower();
        let mut b = Batch::default();
        let c = |j: &str| -> Command { serde_json::from_str(j).unwrap() };
        let lvl = |l: Vec<LogLine>| l.iter().map(|x| x.level).max_by_key(|l| *l as u8).unwrap_or(Level::Ok);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"set_params","target":"twist1","params":{"angle":45}}"#))), Level::Ok);
        assert!(matches!(g.find_by_name("twist1").unwrap().kind, NodeKind::Twist { angle } if angle == 45.0));
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"bypass","target":"twist1","value":true}"#))), Level::Ok);
        assert!(g.find_by_name("twist1").unwrap().bypass);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"rename","target":"twist1","name":"spin"}"#))), Level::Ok);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"display","target":"spin"}"#))), Level::Ok);
        assert_eq!(g.display, g.find_by_name("spin").map(|n| n.id));
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"disconnect","target":"spin","slot":0}"#))), Level::Ok);
        assert_eq!(g.find_by_name("spin").unwrap().inputs, vec![None]);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"connect","from":"polyextrude1","target":"spin"}"#))), Level::Ok);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"connect","from":"color1","target":"box1","slot":0}"#))), Level::Error);
        // set_color after a non-colour node inserts a Color node and keeps the display on it
        apply(&mut g, &mut b, &c(r#"{"action":"display","target":"spin"}"#));
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r##"{"action":"set_color","target":"display","color":"#ff0000"}"##))), Level::Ok);
        let shown = g.node(g.display.unwrap()).unwrap();
        assert!(matches!(shown.kind, NodeKind::Color { color, .. } if color == [1.0, 0.0, 0.0]));
        // ...and on a colour node edits it in place
        let n = g.nodes.len();
        apply(&mut g, &mut b, &c(r#"{"action":"set_color","color":"blue"}"#));
        assert_eq!(g.nodes.len(), n);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"delete","target":"box1"}"#))), Level::Ok);
        assert!(g.find_by_name("box1").is_none());
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"delete","target":"nope"}"#))), Level::Error);
        for a in ["frame", "undo", "redo"] {
            apply(&mut g, &mut b, &c(&format!(r#"{{"action":"{a}"}}"#)));
        }
        assert_eq!(b.app, vec![AppAction::Frame, AppAction::Undo, AppAction::Redo]);
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"load_example","name":"staircase"}"#))), Level::Ok);
        assert!(g.find_by_name("OUT").is_some());
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"clear"}"#))), Level::Ok);
        assert!(g.nodes.is_empty());
        assert_eq!(lvl(apply(&mut g, &mut b, &c(r#"{"action":"explode"}"#))), Level::Error);
        assert!(apply(&mut g, &mut b, &c(r#"{"action":"chat"}"#)).is_empty());
    }

    #[test]
    fn set_expression_links_and_animates() {
        let mut g = crate::examples::twisted_tower();
        let mut b = Batch::default();
        let c = |j: &str| -> Command { serde_json::from_str(j).unwrap() };
        let log = apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"twist1","name":"angle","expr":"$F * 4"}"#));
        assert_eq!(log[0].level, Level::Ok, "{log:?}");
        let log = apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"box1","name":"size.y","expression":"ch(\"../twist1/angle\") / 100"}"#));
        assert_eq!(log[0].level, Level::Ok, "{log:?}");
        let mut cook = crate::graph::Cooker::default();
        cook.frame = 50.0;
        let geo = cook.cook(&g, g.display.unwrap()).unwrap();
        let (mn, mx) = geo.bounds().unwrap();
        // box height 50*4/100 = 2, plus the tower's 0.06 extrusion at top and bottom
        assert!((mx.y - mn.y - 2.12).abs() < 1e-3, "got {}", mx.y - mn.y);
        assert!(scene_summary(&g, &|_| None).contains(r#"exprs {"angle":"$F * 4"}"#));
        // bad syntax and unknown parameters are refused; "" removes
        assert_eq!(apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"twist1","name":"angle","expr":"1 +"}"#))[0].level, Level::Error);
        assert_eq!(apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"twist1","name":"wobble","expr":"1"}"#))[0].level, Level::Error);
        assert_eq!(g.find_by_name("twist1").unwrap().exprs.len(), 1);
        apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"twist1","name":"angle","expr":""}"#));
        assert!(g.find_by_name("twist1").unwrap().exprs.is_empty());
    }

    #[test]
    fn set_expression_on_a_text_parameter_sets_the_text() {
        // models often "fix" a PointExpression with set_expression name=expr
        let mut g = crate::graph::Graph::default();
        let mut b = Batch::default();
        let c = |j: &str| -> Command { serde_json::from_str(j).unwrap() };
        apply(&mut g, &mut b, &c(r#"{"action":"add_node","type":"Box","name":"box1"}"#));
        let log = apply(&mut g, &mut b, &c(r#"{"action":"add_node","type":"PointExpression","name":"lift","inputs":["box1"],"params":{"target":"P.y","expr":"vector(1, 2, 3)"},"display":true}"#));
        assert!(log.iter().all(|l| l.level == Level::Ok), "{log:?}");
        let mut cook = crate::graph::Cooker::default();
        let Err(e) = cook.cook(&g, g.display.unwrap()) else { panic!("vector code should fail") };
        assert!(e.contains("not vectors"), "{e}");
        let log = apply(&mut g, &mut b, &c(r#"{"action":"set_expression","target":"lift","name":"expr","expr":"$TY + 2"}"#));
        assert_eq!(log[0].level, Level::Ok, "{log:?}");
        let n = g.find_by_name("lift").unwrap();
        assert!(n.exprs.is_empty());
        assert!(serde_json::to_string(&n.kind).unwrap().contains(r#""expr":"$TY + 2""#));
        let mut cook = crate::graph::Cooker::default();
        let (mn, _) = cook.cook(&g, g.display.unwrap()).unwrap().bounds().unwrap();
        assert!((mn.y - 2.0).abs() < 1e-4, "got {}", mn.y);
    }

    #[test]
    fn animation_actions() {
        let mut g = crate::examples::twisted_tower();
        let mut b = Batch::default();
        let c = |j: &str| -> Command { serde_json::from_str(j).unwrap() };
        for j in [
            r#"{"action":"set_key","target":"twist1","name":"angle","frame":1,"value":0}"#,
            r#"{"action":"set_key","target":"twist1","name":"angle","frame":"48","value":"360","interp":"linear"}"#,
            r#"{"action":"set_frame_range","start":1,"end":48}"#,
            r#"{"action":"set_frame","frame":24}"#,
            r#"{"action":"play"}"#,
        ] {
            let log = apply(&mut g, &mut b, &c(j));
            assert!(log.iter().all(|l| l.level == Level::Ok), "{j}: {log:?}");
        }
        let keys = &g.find_by_name("twist1").unwrap().keys["angle"];
        assert_eq!(keys.len(), 2);
        assert_eq!(crate::graph::eval_keys(keys, 24.5), Some(180.0));
        assert_eq!(g.frame_range(), (1.0, 48.0));
        assert_eq!(b.app, vec![AppAction::SetFrame(24.0), AppAction::Play]);
        // bypass still takes booleans in "value"
        apply(&mut g, &mut b, &c(r#"{"action":"bypass","target":"twist1","value":"true"}"#));
        assert!(g.find_by_name("twist1").unwrap().bypass);
        assert_eq!(apply(&mut g, &mut b, &c(r#"{"action":"set_key","target":"twist1","name":"wobble","frame":1,"value":1}"#))[0].level, Level::Error);
        apply(&mut g, &mut b, &c(r#"{"action":"clear_keys","target":"twist1"}"#));
        assert!(g.find_by_name("twist1").unwrap().keys.is_empty());
    }

    #[test]
    fn bad_parameters_warn_but_good_ones_apply() {
        let k = NodeKind::from_type_name("Sphere").unwrap();
        let mut p = Map::new();
        p.insert("radius".into(), json!("2.5"));
        p.insert("wobble".into(), json!(3));
        p.insert("rows".into(), json!(7.6));
        let (k2, w) = apply_params(&k, &p).unwrap();
        assert!(matches!(k2, NodeKind::Sphere { radius, rows, .. } if radius == 2.5 && rows == 8));
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("wobble") && w[0].contains("radius"));
        let mut p = Map::new();
        p.insert("axis".into(), json!("z"));
        let (m, _) = apply_params(&NodeKind::Mirror { axis: 0, keep_original: true }, &p).unwrap();
        assert_eq!(m, NodeKind::Mirror { axis: 2, keep_original: true });
    }

    #[test]
    fn colours() {
        assert_eq!(parse_color(&json!("#00ff00")), Some([0.0, 1.0, 0.0]));
        assert_eq!(parse_color(&json!([255, 0, 0])), Some([1.0, 0.0, 0.0]));
        assert_eq!(parse_color(&json!("0.1, 0.2, 0.3")), Some([0.1, 0.2, 0.3]));
        assert!(parse_color(&json!("dark green")).is_some());
        assert!(parse_color(&json!("bright red")).is_some());
        assert!(parse_color(&json!("sparkly")).is_none());
    }

    #[test]
    fn compact_prompt_is_much_shorter_and_complete() {
        let full = system_prompt("(empty)");
        let compact = system_prompt_compact("(empty)");
        assert!(compact.len() * 3 < full.len() * 1, "compact {} vs full {}", compact.len(), full.len());
        for k in NodeKind::catalog().into_iter().filter(|k| !matches!(k, NodeKind::Subnet { .. } | NodeKind::SubnetInput { .. })) {
            assert!(compact.contains(&format!("{} in:", k.type_name())), "{}", k.type_name());
        }
        assert!(compact.contains("Box in:0 center[3] divisions size[3]"));
        // the compact example is valid and builds something that cooks
        let mut g = Graph::default();
        let (_, log) = run(&mut g, EXAMPLE_ANSWER_COMPACT);
        assert!(log.iter().all(|l| l.level == Level::Ok), "{log:?}");
        assert!(score(&g).ok);
    }

    #[test]
    fn routing_sends_small_edits_to_the_fast_model() {
        assert!(is_quick_edit("make it taller", false));
        assert!(is_quick_edit("more spheres please", false));
        assert!(is_quick_edit("twist the tower by 90 degrees", false));
        assert!(!is_quick_edit("make it taller", true), "nothing to edit yet");
        assert!(!is_quick_edit("make a castle with four towers and a moat", false));
        assert!(!is_quick_edit("build a chair", false));
        assert!(!is_quick_edit("what does the Fuse node do?", false));
    }

    #[test]
    fn scoring_benchmark_results() {
        let g = crate::examples::spiral_staircase();
        let s = score(&g);
        assert!(s.ok && s.polygons > 100 && s.nodes == 8, "{s:?}");
        let mut broken = Graph::default();
        broken.add(NodeKind::from_type_name("Transform").unwrap(), [0.0, 0.0]);
        assert!(!score(&broken).ok);
        assert_eq!(score(&Graph::default()).error.as_deref(), Some("nothing displayed"));
        assert_eq!(BENCHMARK.len(), 8);
    }

    #[test]
    fn instant_rules() {
        assert_eq!(parse_simple("Undo").unwrap().len(), 1);
        assert!(parse_simple("make a tree with green leaves").is_none());
        let c = &parse_simple("make it red").unwrap()[0];
        assert_eq!((c.action.as_str(), c.target.as_deref()), ("set_color", Some("display")));
        let c = &parse_simple("delete box1").unwrap()[0];
        assert_eq!((c.action.as_str(), c.target.as_deref()), ("delete", Some("box1")));
        assert_eq!(parse_simple("display the out node").unwrap()[0].target.as_deref(), Some("out"));
        assert!(parse_simple("make a castle with four towers").is_none());
        assert!(parse_simple("make it taller").is_none());
    }

    #[test]
    fn scene_summary_lists_wiring_and_errors() {
        let g = crate::examples::twisted_tower();
        let s = scene_summary(&g, &|id| if Some(id) == g.display { Some(Ok("10 points".into())) } else { None });
        assert!(s.contains("twist1: Twist {\"angle\":180.0} <- [polyextrude1]"), "{s}");
        assert!(s.contains("[DISPLAY] => 10 points"));
        let s = scene_summary(&g, &|_| Some(Err("boom".into())));
        assert!(s.contains("[ERROR: boom]"));
        assert!(scene_summary(&Graph::default(), &|_| None).contains("empty"));
    }
}
