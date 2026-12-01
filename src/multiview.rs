//! Multi-view pictures to a procedural model: tagged views are described by a vision
//! model, a planner turns the descriptions into an editable parts list, and a builder
//! makes each part as its own Subnet, merged into OUT.

use crate::graph::{Graph, NodeId};
use crate::nodes::NodeKind;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const VIEWS: &[&str] = &["Front", "Back", "Left", "Right", "Top", "Bottom", "Iso", "Detail"];
pub const MAX_PICTURES: usize = 9;

/// One row of the parts table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    /// How to make it ("a tube, slightly tapered", "box with bevelled edges").
    pub approach: String,
    /// Size in metres (x, y, z).
    pub size: [f32; 3],
    /// Centre of the part (x, y up, z), metres.
    pub position: [f32; 3],
    /// How many identical copies (1 = just one).
    pub repeat: u32,
    pub color: String,
}

impl Default for Part {
    fn default() -> Self {
        Part { name: "part".into(), approach: "box".into(), size: [0.5; 3], position: [0.0, 0.25, 0.0], repeat: 1, color: "grey".into() }
    }
}

/// What the vision model is asked for one picture.
pub fn describe_prompt(view: &str, scale: &str, request: &str) -> String {
    let mut p = format!(
        "This picture shows the {} view of an object to rebuild as a procedural 3D model from simple shapes \
(boxes, spheres, tubes / cylinders / cones, tori, swept or revolved curves) in a Y-up world measured in metres. \
List its main parts (at most 12). For each give: name, the shape that approximates it, approximate size, where it is \
(left/right, up/down, front/back) relative to the whole object, colour, and repetition (e.g. '4 identical legs'). \
Be concrete and brief; no introduction.",
        view.to_ascii_lowercase()
    );
    if !scale.trim().is_empty() {
        p += &format!("\nScale: {scale}");
    }
    if !request.trim().is_empty() {
        p += &format!("\nThe user wants: {request}");
    }
    p
}

pub fn plan_schema() -> Value {
    let v3 = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
    json!({
        "type": "object",
        "properties": {"parts": {"type": "array", "items": {"type": "object", "properties": {
            "name": {"type": "string"}, "approach": {"type": "string"}, "size": v3, "position": v3,
            "repeat": {"type": "integer"}, "color": {"type": "string"}
        }, "required": ["name", "approach", "size", "position"]}}},
        "required": ["parts"]
    })
}

pub fn plan_system_prompt() -> String {
    "You plan procedural 3D models for ProcForge. You get descriptions of several views of ONE object \
(front, side, top...). Merge them into one consistent list of parts (at most 15). Use a Y-up world in metres: \
x = right, y = up, z = towards the viewer; the object stands on the ground (y = 0). For each part give name \
(short, unique), approach (which simple shapes, e.g. 'tube tapering to the top', 'box with rounded edges', \
'torus'), size [x, y, z], position = the centre of the part [x, y, z], repeat (identical copies, e.g. 4 legs; \
then position is the first copy and the approach says how they're arranged), color (a name). \
Answer ONLY JSON: {\"parts\": [ ... ]}."
        .to_string()
}

pub fn plan_user_prompt(descriptions: &[(String, String)], scale: &str, request: &str) -> String {
    let mut s = String::new();
    if !request.trim().is_empty() {
        s += &format!("The user wants: {request}\n");
    }
    if !scale.trim().is_empty() {
        s += &format!("Scale: {scale}\n");
    }
    for (view, d) in descriptions {
        s += &format!("\n{view} view:\n{d}\n");
    }
    s
}

fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|x| x as f32).or_else(|| v.as_str().and_then(|s| s.trim().trim_end_matches('m').trim().parse().ok()))
}

fn vec3(v: &Value, default: [f32; 3]) -> [f32; 3] {
    match v {
        Value::Array(a) => {
            let mut out = default;
            for (i, x) in a.iter().take(3).enumerate() {
                if let Some(n) = num(x) {
                    out[i] = n;
                }
            }
            out
        }
        other => num(other).map(|n| [n; 3]).unwrap_or(default),
    }
}

/// Reads the planner's answer leniently (code fences, think blocks, strings for numbers).
pub fn parse_parts(text: &str) -> Result<Vec<Part>, String> {
    let mut s = text.trim();
    if let Some(end) = s.find("</think>") {
        s = s[end + 8..].trim();
    }
    let start = s.find(['{', '[']).ok_or("the planner did not answer with a parts list")?;
    let mut de = serde_json::Deserializer::from_str(&s[start..]).into_iter::<Value>();
    let v = de.next().ok_or("empty answer")?.map_err(|e| format!("the planner's JSON is broken: {e}"))?;
    let list = match &v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.get("parts").and_then(|p| p.as_array()).cloned().ok_or("no \"parts\" in the planner's answer")?,
        _ => return Err("no parts".into()),
    };
    let d = Part::default();
    let mut parts: Vec<Part> = list
        .iter()
        .enumerate()
        .map(|(i, p)| Part {
            name: p["name"].as_str().map(str::to_string).unwrap_or_else(|| format!("part{}", i + 1)),
            approach: p["approach"].as_str().or(p["shape"].as_str()).unwrap_or("box").to_string(),
            size: vec3(&p["size"], d.size),
            position: vec3(p.get("position").or(p.get("center")).unwrap_or(&Value::Null), d.position),
            repeat: p.get("repeat").or(p.get("count")).and_then(num).map(|n| n.round().clamp(1.0, 500.0) as u32).unwrap_or(1),
            color: p["color"].as_str().unwrap_or("grey").to_string(),
        })
        .collect();
    if parts.is_empty() {
        return Err("the planner found no parts".into());
    }
    // unique, tidy names (they become subnet names)
    let mut seen = std::collections::HashSet::new();
    for p in &mut parts {
        let base: String = p.name.trim().chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        let base = if base.trim_matches('_').is_empty() { "part".to_string() } else { base.trim_matches('_').to_string() };
        let mut name = base.clone();
        let mut k = 2;
        while !seen.insert(name.clone()) {
            name = format!("{base}{k}");
            k += 1;
        }
        p.name = name;
    }
    Ok(parts)
}

/// The builder's request for one part.
pub fn part_prompt(p: &Part, all: &[Part]) -> String {
    let others: Vec<String> = all.iter().filter(|o| o.name != p.name).map(|o| format!("{} at {:?}", o.name, o.position)).collect();
    format!(
        "Build ONLY this one part of a larger object, in world coordinates (metres, Y up):\n\
name: {}\nhow: {}\nsize: {:?}\ncentre: {:?}\ncopies: {}\ncolour: {}\n\
(Other parts, built separately: {}.)\n\
Use as few nodes as you need. Put the part exactly at its centre with its size. If copies > 1, make one copy and \
arrange the rest with CopyTransform or CopyToPoints as the 'how' says. Colour it with a Color node. End with a Null \
named OUT that has display true.",
        p.name,
        p.approach,
        p.size,
        p.position,
        p.repeat,
        p.color,
        if others.is_empty() { "none".to_string() } else { others.join("; ") }
    )
}

/// Puts each built part into its own Subnet node and merges them into OUT (display).
/// Returns the OUT node.
pub fn assemble(g: &mut Graph, parts: Vec<(String, Graph)>) -> Result<NodeId, String> {
    if parts.is_empty() {
        return Err("no parts were built".into());
    }
    let x0 = g.nodes.iter().map(|n| n.pos[0]).fold(f32::MIN, f32::max);
    let x0 = if x0 == f32::MIN { 0.0 } else { x0 + 220.0 };
    let mut ids = vec![];
    for (i, (name, inner)) in parts.into_iter().enumerate() {
        let id = g.add(NodeKind::Subnet { asset: None, graph: Box::new(inner), params: Default::default() }, [x0 + i as f32 * 170.0, 0.0]);
        g.rename(id, &name);
        ids.push(id);
    }
    let mid = x0 + (ids.len() as f32 - 1.0) * 85.0;
    let merge = g.add(NodeKind::Merge, [mid, 90.0]);
    for (slot, id) in ids.iter().enumerate() {
        g.connect(*id, merge, slot)?;
    }
    let out = g.add(NodeKind::Null, [mid, 170.0]);
    g.rename(out, "OUT");
    g.connect(merge, out, 0)?;
    g.display = Some(out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Cooker;

    #[test]
    fn parts_parse_leniently() {
        let text = r#"<think>hmm</think>```json
        {"parts":[
          {"name":"Seat","approach":"flat box","size":[0.5,"0.05",0.5],"position":[0,0.45,0],"color":"wood"},
          {"name":"Leg","approach":"thin box at each corner","size":[0.05,0.45,0.05],"center":[0.2,0.225,0.2],"count":"4"},
          {"name":"Leg","approach":"spare","size":0.1,"position":[0,0,0]},
          {"approach":"back rest","size":[0.5,0.5,0.04],"position":[0,0.75,-0.23]}
        ]}
        ```"#;
        let p = parse_parts(text).unwrap();
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].name, "seat");
        assert_eq!(p[0].size, [0.5, 0.05, 0.5]);
        assert_eq!((p[1].repeat, p[1].position), (4, [0.2, 0.225, 0.2]));
        assert_eq!(p[2].name, "leg2", "names stay unique");
        assert_eq!(p[2].size, [0.1; 3]);
        assert_eq!(p[3].name, "part4");
        assert!(parse_parts("I see a chair.").is_err());
        assert!(parse_parts(r#"{"parts":[]}"#).is_err());
    }

    #[test]
    fn prompts_carry_views_scale_and_neighbours() {
        let d = describe_prompt("Top", "the base is 40 cm wide", "a desk lamp");
        assert!(d.contains("top view") && d.contains("40 cm") && d.contains("desk lamp"));
        let u = plan_user_prompt(&[("Front".into(), "a pole".into()), ("Top".into(), "a disc".into())], "", "lamp");
        assert!(u.contains("Front view:\na pole") && u.contains("Top view:\na disc"));
        let parts = vec![Part { name: "base".into(), ..Default::default() }, Part { name: "pole".into(), position: [0.0, 1.0, 0.0], ..Default::default() }];
        let p = part_prompt(&parts[0], &parts);
        assert!(p.contains("name: base") && p.contains("pole at [0.0, 1.0, 0.0]") && p.contains("Null"));
        assert_eq!(plan_schema()["properties"]["parts"]["items"]["required"][0], "name");
    }

    #[test]
    fn built_parts_become_subnets_merged_into_out() {
        let mut main = Graph::default();
        let mut parts = vec![];
        for (name, ex) in [("tower", crate::examples::twisted_tower()), ("blob", crate::examples::creature_blob())] {
            parts.push((name.to_string(), ex));
        }
        let out = assemble(&mut main, parts).unwrap();
        assert_eq!(main.display, Some(out));
        assert!(main.find_by_name("tower").is_some() && main.find_by_name("blob").is_some());
        let geo = Cooker::default().cook(&main, out).unwrap();
        let tower = Cooker::default().cook(&crate::examples::twisted_tower(), crate::examples::twisted_tower().display.unwrap()).unwrap();
        assert!(geo.prims.len() > tower.prims.len(), "both parts are in the result");
        assert!(assemble(&mut Graph::default(), vec![]).is_err());
    }
}
