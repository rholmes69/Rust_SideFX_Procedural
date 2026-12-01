//! The node network (pure data, saved to disk) and the cooker that evaluates
//! it with a per-node cache keyed by a hash of parameters and upstream results.

use crate::geo::Geo;
use crate::nodes::{self, Inputs, NodeKind};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

pub type NodeId = u64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    /// Position in the network editor (graph units).
    pub pos: [f32; 2],
    pub inputs: Vec<Option<NodeId>>,
    #[serde(default)]
    pub bypass: bool,
    /// Colour override for the node box in the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    /// Parameter expressions by key ("radius", "size.y"); they override the stored value.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exprs: BTreeMap<String, String>,
    /// Keyframed parameters by key; an expression on the same key wins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, Vec<Key>>,
}

/// How a keyframe eases into the next one.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Interp {
    Linear,
    #[default]
    Smooth,
    Constant,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Key {
    pub frame: f32,
    pub value: f32,
    #[serde(default)]
    pub interp: Interp,
}

/// Value of an animation channel at `frame` (keys sorted by frame). Holds the first and
/// last values outside the keyed range; Smooth uses Catmull-Rom tangents.
pub fn eval_keys(keys: &[Key], frame: f32) -> Option<f32> {
    let first = keys.first()?;
    let last = keys.last()?;
    if frame <= first.frame {
        return Some(first.value);
    }
    if frame >= last.frame {
        return Some(last.value);
    }
    let i = keys.windows(2).position(|w| frame >= w[0].frame && frame < w[1].frame)?;
    let (a, b) = (keys[i], keys[i + 1]);
    let span = (b.frame - a.frame).max(1e-6);
    let t = (frame - a.frame) / span;
    Some(match a.interp {
        Interp::Constant => a.value,
        Interp::Linear => a.value + (b.value - a.value) * t,
        Interp::Smooth => {
            // tangents (per frame) from the neighbours; flat at the ends
            let slope = |j: usize| -> f32 {
                if j == 0 || j + 1 >= keys.len() {
                    0.0
                } else {
                    (keys[j + 1].value - keys[j - 1].value) / (keys[j + 1].frame - keys[j - 1].frame).max(1e-6)
                }
            };
            let (m0, m1) = (slope(i) * span, slope(i + 1) * span);
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * a.value + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * b.value + (t3 - t2) * m1
        }
    })
}

/// Adds or replaces the key at `frame`, keeping keys sorted.
pub fn set_key(keys: &mut Vec<Key>, frame: f32, value: f32, interp: Interp) {
    match keys.iter_mut().find(|k| (k.frame - frame).abs() < 1e-3) {
        Some(k) => {
            k.value = value;
            k.interp = interp;
        }
        None => {
            keys.push(Key { frame, value, interp });
            keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        }
    }
}

/// Writes a number into a node's JSON at "radius" / "size.y", matching the stored type.
fn write_param(v: &mut serde_json::Value, key: &str, x: f32, type_name: &str) -> Result<(), String> {
    let (field, comp) = split_key(key);
    let slot = v.get_mut(field).ok_or_else(|| format!("{type_name} has no parameter '{field}'"))?;
    let target = match (slot.is_array(), comp) {
        (true, Some(i)) => slot.get_mut(i).ok_or_else(|| format!("{key}: no such component"))?,
        (true, None) => return Err(format!("{key}: pick a component, like {field}.x")),
        (false, _) => slot,
    };
    *target = if target.is_u64() {
        serde_json::json!(x.round().max(0.0) as u64)
    } else if target.is_boolean() {
        serde_json::json!(x != 0.0)
    } else if target.is_number() {
        serde_json::json!(x)
    } else {
        return Err(format!("{key} is not a number parameter"));
    };
    Ok(())
}

/// Frames per second for `$T`.
pub const FPS: f32 = 24.0;

/// Splits "size.y" into ("size", Some(1)).
pub fn split_key(key: &str) -> (&str, Option<usize>) {
    match key.split_once('.') {
        Some((f, c)) => (
            f,
            match c {
                "x" | "r" | "0" => Some(0),
                "y" | "g" | "1" => Some(1),
                "z" | "b" | "2" => Some(2),
                _ => None,
            },
        ),
        None => (key, None),
    }
}

/// Reads a numeric parameter ("radius", "size.y") from a node's JSON.
pub fn read_param(v: &serde_json::Value, key: &str) -> Option<f32> {
    let (f, c) = split_key(key);
    let x = v.get(f)?;
    let x = match (x.as_array(), c) {
        (Some(a), Some(i)) => a.get(i)?,
        (Some(a), None) => a.first()?,
        (None, _) => x,
    };
    x.as_f64().map(|n| n as f32).or_else(|| x.as_bool().map(|b| b as u8 as f32))
}

/// Expression context for one node's parameters: $F, $T and ch() into the network.
struct ParamCtx<'a> {
    g: &'a Graph,
    node: NodeId,
    frame: f32,
    depth: usize,
    used_time: &'a Cell<bool>,
}

impl crate::expr::Ctx for ParamCtx<'_> {
    fn var(&self, name: &str) -> Option<f32> {
        match name {
            "F" => {
                self.used_time.set(true);
                Some(self.frame)
            }
            "T" => {
                self.used_time.set(true);
                Some(self.frame / FPS)
            }
            "FPS" => Some(FPS),
            _ => None,
        }
    }

    fn ch(&self, path: &str) -> Result<f32, String> {
        let p = path.trim().trim_start_matches("../");
        // ch("../name") inside a subnet: the subnet's promoted parameter
        if path.trim().starts_with("../") && !p.contains('/') {
            if let Some(v) = self.g.parent_params.get(p) {
                return Ok(*v);
            }
        }
        let (node_name, key) = match p.rsplit_once('/') {
            Some((n, k)) => (Some(n), k),
            None => (None, p),
        };
        let target = match node_name {
            None | Some(".") => self.node,
            Some(n) => self.g.find_by_name(n).map(|x| x.id).ok_or_else(|| format!("ch(): no node called '{n}'"))?,
        };
        self.g.param_value(target, key, self.frame, self.depth + 1, self.used_time)
    }
}

/// A sticky note in the network editor.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub id: u64,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub text: String,
}

/// A titled, coloured frame; moving it moves the nodes inside.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NetBox {
    pub id: u64,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub title: String,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// The node whose result is shown in the viewport (Houdini's display flag).
    pub display: Option<NodeId>,
    pub next_id: NodeId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boxes: Vec<NetBox>,
    /// Timeline start and end frame ([0, 0] = the default 1-120).
    #[serde(default)]
    pub range: [f32; 2],
    /// Promoted parameters of the subnet this graph lives in (set while cooking or
    /// editing inside it); inner nodes read them with ch("../name").
    #[serde(skip)]
    pub parent_params: BTreeMap<String, f32>,
}

/// Copied nodes, as put on the clipboard (JSON text, so it works between windows).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    pub format: String,
    pub nodes: Vec<Node>,
}

pub const CLIP_FORMAT: &str = "procforge-clip";

impl Graph {
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn unique_name(&self, base: &str) -> String {
        let base: String = base.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
        let base = if base.is_empty() { "node".to_string() } else { base };
        let base = base.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        (1..).map(|i| format!("{base}{i}")).find(|n| self.find_by_name(n).is_none()).unwrap()
    }

    /// A fresh id for a node, note or box (never reused).
    pub fn alloc_id(&mut self) -> u64 {
        let used = self.nodes.iter().map(|n| n.id).chain(self.notes.iter().map(|n| n.id)).chain(self.boxes.iter().map(|b| b.id));
        self.next_id = self.next_id.max(used.max().map_or(0, |m| m + 1));
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add(&mut self, kind: NodeKind, pos: [f32; 2]) -> NodeId {
        let id = self.alloc_id();
        let name = self.unique_name(&kind.type_name().to_ascii_lowercase());
        let mut node = Node { id, name, kind, pos, inputs: Vec::new(), bypass: false, color: None, exprs: BTreeMap::new(), keys: BTreeMap::new() };
        normalize_inputs(&mut node);
        self.nodes.push(node);
        if self.display.is_none() {
            self.display = Some(id);
        }
        id
    }

    /// Renames a node; the name is made unique among the other nodes.
    pub fn rename(&mut self, id: NodeId, name: &str) {
        let wanted: String = name.trim().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
        if wanted.is_empty() {
            return;
        }
        let taken = self.nodes.iter().any(|n| n.id != id && n.name == wanted);
        let final_name = if taken { self.unique_name(&wanted) } else { wanted };
        if let Some(n) = self.node_mut(id) {
            n.name = final_name;
        }
    }

    pub fn remove(&mut self, id: NodeId) {
        // keep the chain displayed: hand the display flag to the first input
        let upstream = self.node(id).and_then(|n| n.inputs.iter().flatten().next().copied());
        self.nodes.retain(|n| n.id != id);
        for n in &mut self.nodes {
            for i in &mut n.inputs {
                if *i == Some(id) {
                    *i = None;
                }
            }
            normalize_inputs(n);
        }
        if self.display == Some(id) {
            self.display = upstream.or_else(|| self.nodes.last().map(|n| n.id));
        }
    }

    /// Every node that `id` depends on (not including itself).
    pub fn upstream(&self, id: NodeId) -> HashSet<NodeId> {
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(n) = self.node(cur) {
                for &up in n.inputs.iter().flatten() {
                    if seen.insert(up) {
                        stack.push(up);
                    }
                }
            }
        }
        seen
    }

    /// Wires `from`'s output into input `slot` of `to`.
    pub fn connect(&mut self, from: NodeId, to: NodeId, slot: usize) -> Result<(), String> {
        if from == to || self.upstream(from).contains(&to) {
            return Err("that connection would make a loop".into());
        }
        if self.node(from).is_none() {
            return Err("source node not found".into());
        }
        let n = self.node_mut(to).ok_or("target node not found")?;
        if slot >= n.inputs.len() {
            return Err(format!("{} has no input {}", n.name, slot + 1));
        }
        n.inputs[slot] = Some(from);
        normalize_inputs(n);
        Ok(())
    }

    pub fn disconnect(&mut self, to: NodeId, slot: usize) {
        if let Some(n) = self.node_mut(to) {
            if let Some(i) = n.inputs.get_mut(slot) {
                *i = None;
            }
            normalize_inputs(n);
        }
    }

    /// The node a subnet outputs: the display node, else the last node.
    pub fn output_node(&self) -> Option<NodeId> {
        self.display.filter(|d| self.node(*d).is_some()).or_else(|| self.nodes.last().map(|n| n.id))
    }

    /// Does anything in this network depend on the frame (keys, $F/$T, nested subnets)?
    pub fn uses_time(&self) -> bool {
        self.nodes.iter().any(|n| !n.keys.is_empty() || n.exprs.values().any(|e| crate::expr::uses_time(e)) || n.kind.uses_time())
    }

    /// Moves the given nodes into a new Subnet node. Wires from outside become subnet
    /// inputs (SubnetInput nodes inside); at most one selected node may feed the rest.
    pub fn collapse(&mut self, ids: &[NodeId], name: &str) -> Result<NodeId, String> {
        let set: HashSet<NodeId> = ids.iter().copied().filter(|i| self.node(*i).is_some()).collect();
        if set.is_empty() {
            return Err("select the nodes to put in the subnet".into());
        }
        let members: Vec<Node> = self.nodes.iter().filter(|n| set.contains(&n.id)).cloned().collect();
        let mut ups: Vec<NodeId> = vec![];
        for n in &members {
            for u in n.inputs.iter().flatten() {
                if !set.contains(u) && !ups.contains(u) {
                    ups.push(*u);
                }
            }
        }
        let mut outs: Vec<NodeId> = vec![];
        for n in self.nodes.iter().filter(|n| !set.contains(&n.id)) {
            for u in n.inputs.iter().flatten() {
                if set.contains(u) && !outs.contains(u) {
                    outs.push(*u);
                }
            }
        }
        if outs.len() > 1 {
            return Err("only one of the selected nodes may feed nodes outside the selection".into());
        }
        let out = outs.first().copied().or(self.display.filter(|d| set.contains(d))).unwrap_or(members.last().unwrap().id);
        // the inner network keeps the nodes (and their ids)
        let mut inner = Graph { nodes: members.clone(), next_id: self.next_id, ..Default::default() };
        let min = members.iter().fold([f32::MAX, f32::MAX], |m, n| [m[0].min(n.pos[0]), m[1].min(n.pos[1])]);
        for (i, u) in ups.iter().enumerate() {
            let sid = inner.add(NodeKind::SubnetInput { index: i as u32 }, [min[0] + i as f32 * 190.0, min[1] - 80.0]);
            inner.rename(sid, &format!("input{}", i + 1));
            for n in &mut inner.nodes {
                if n.id != sid {
                    for inp in &mut n.inputs {
                        if *inp == Some(*u) {
                            *inp = Some(sid);
                        }
                    }
                }
            }
        }
        inner.display = Some(out);
        let center = {
            let s = members.iter().fold([0.0, 0.0], |a, n| [a[0] + n.pos[0], a[1] + n.pos[1]]);
            [s[0] / members.len() as f32, s[1] / members.len() as f32]
        };
        let was_display = self.display.is_some_and(|d| set.contains(&d));
        self.nodes.retain(|n| !set.contains(&n.id));
        let sub = self.add(NodeKind::Subnet { asset: None, graph: Box::new(inner), params: BTreeMap::new() }, center);
        self.rename(sub, if name.trim().is_empty() { "subnet" } else { name });
        for (i, u) in ups.iter().enumerate() {
            let n = self.node_mut(sub).unwrap();
            while n.inputs.len() <= i {
                n.inputs.push(None);
            }
            n.inputs[i] = Some(*u);
            normalize_inputs(n);
        }
        for n in &mut self.nodes {
            for inp in &mut n.inputs {
                if inp.is_some_and(|x| set.contains(&x)) {
                    *inp = Some(sub);
                }
            }
        }
        if was_display || self.display.is_none_or(|d| self.node(d).is_none()) {
            self.display = Some(sub);
        }
        Ok(sub)
    }

    /// Timeline range, with the 1-120 default for networks that never set one.
    pub fn frame_range(&self) -> (f32, f32) {
        let [a, b] = self.range;
        if b > a {
            (a, b)
        } else {
            (1.0, 120.0)
        }
    }

    /// The value of a parameter after its expression (if any) is evaluated.
    pub fn param_value(&self, id: NodeId, key: &str, frame: f32, depth: usize, used_time: &Cell<bool>) -> Result<f32, String> {
        if depth > 16 {
            return Err("ch() references go round in a loop".into());
        }
        let n = self.node(id).ok_or("ch(): node not found")?;
        if let Some(src) = n.exprs.get(key) {
            let ctx = ParamCtx { g: self, node: id, frame, depth, used_time };
            return crate::expr::eval_str(src, &ctx).map_err(|e| format!("{}/{key}: {e}", n.name));
        }
        if let Some(v) = n.keys.get(key).and_then(|k| eval_keys(k, frame)) {
            used_time.set(true);
            return Ok(v);
        }
        let v = serde_json::to_value(&n.kind).map_err(|e| e.to_string())?;
        read_param(&v, key).ok_or_else(|| format!("ch(): {} has no number parameter '{key}'", n.name))
    }

    /// The node's parameters with every expression evaluated.
    pub fn effective_kind(&self, id: NodeId, frame: f32, used_time: &Cell<bool>) -> Result<NodeKind, String> {
        let n = self.node(id).ok_or("node not found")?;
        if n.exprs.is_empty() && n.keys.is_empty() {
            return Ok(n.kind.clone());
        }
        let mut v = serde_json::to_value(&n.kind).map_err(|e| e.to_string())?;
        let tn = n.kind.type_name();
        for (key, keys) in &n.keys {
            if n.exprs.contains_key(key) {
                continue; // the expression wins
            }
            if let Some(x) = eval_keys(keys, frame) {
                used_time.set(true);
                write_param(&mut v, key, x, tn)?;
            }
        }
        for (key, src) in &n.exprs {
            let ctx = ParamCtx { g: self, node: id, frame, depth: 0, used_time };
            let x = crate::expr::eval_str(src, &ctx).map_err(|e| format!("{key}: {e}"))?;
            write_param(&mut v, key, x, tn)?;
        }
        serde_json::from_value(v).map_err(|e| format!("bad parameters: {e}"))
    }

    /// Copies nodes; wires to nodes outside the set are dropped.
    pub fn copy(&self, ids: &[NodeId]) -> Clip {
        let nodes = self
            .nodes
            .iter()
            .filter(|n| ids.contains(&n.id))
            .map(|n| {
                let mut c = n.clone();
                for i in &mut c.inputs {
                    if i.is_some_and(|up| !ids.contains(&up)) {
                        *i = None;
                    }
                }
                c
            })
            .collect();
        Clip { format: CLIP_FORMAT.into(), nodes }
    }

    /// Pastes copied nodes shifted by `offset`, with new ids and unique names.
    /// Returns the new node ids.
    pub fn paste(&mut self, clip: &Clip, offset: [f32; 2]) -> Vec<NodeId> {
        let mut map: HashMap<NodeId, NodeId> = HashMap::new();
        for n in &clip.nodes {
            let id = self.alloc_id();
            map.insert(n.id, id);
        }
        let mut out = vec![];
        for n in &clip.nodes {
            let mut c = n.clone();
            c.id = map[&n.id];
            c.pos = [n.pos[0] + offset[0], n.pos[1] + offset[1]];
            if self.find_by_name(&c.name).is_some() {
                c.name = self.unique_name(&c.name);
            }
            c.inputs = n.inputs.iter().map(|i| i.and_then(|up| map.get(&up).copied())).collect();
            normalize_inputs(&mut c);
            out.push(c.id);
            self.nodes.push(c);
        }
        if self.display.is_none() {
            self.display = out.last().copied();
        }
        out
    }

    /// Tidies nodes into rows by depth (inputs above outputs), keeping their left-to-right order.
    pub fn layout(&mut self, ids: &[NodeId]) {
        if ids.is_empty() {
            return;
        }
        let mut depth: HashMap<NodeId, usize> = HashMap::new();
        fn depth_of(g: &Graph, id: NodeId, ids: &[NodeId], memo: &mut HashMap<NodeId, usize>, guard: usize) -> usize {
            if let Some(d) = memo.get(&id) {
                return *d;
            }
            let d = if guard > 512 {
                0
            } else {
                g.node(id)
                    .map(|n| n.inputs.iter().flatten().filter(|u| ids.contains(u)).map(|u| depth_of(g, *u, ids, memo, guard + 1) + 1).max().unwrap_or(0))
                    .unwrap_or(0)
            };
            memo.insert(id, d);
            d
        }
        for &id in ids {
            depth_of(self, id, ids, &mut depth, 0);
        }
        let x0 = ids.iter().filter_map(|i| self.node(*i)).map(|n| n.pos[0]).fold(f32::MAX, f32::min);
        let y0 = ids.iter().filter_map(|i| self.node(*i)).map(|n| n.pos[1]).fold(f32::MAX, f32::min);
        let max_d = depth.values().copied().max().unwrap_or(0);
        for d in 0..=max_d {
            let mut row: Vec<NodeId> = ids.iter().copied().filter(|i| depth.get(i) == Some(&d)).collect();
            row.sort_by(|a, b| self.node(*a).map(|n| n.pos[0]).unwrap_or(0.0).total_cmp(&self.node(*b).map(|n| n.pos[0]).unwrap_or(0.0)));
            for (k, id) in row.into_iter().enumerate() {
                if let Some(n) = self.node_mut(id) {
                    n.pos = [x0 + k as f32 * 190.0, y0 + d as f32 * 70.0];
                }
            }
        }
    }

    /// Splices `node` into the wire feeding input `slot` of `to`.
    pub fn insert_into_wire(&mut self, node: NodeId, to: NodeId, slot: usize) -> Result<(), String> {
        let up = self.node(to).and_then(|n| n.inputs.get(slot).copied().flatten()).ok_or("there is no wire there")?;
        if self.node(node).is_none_or(|n| n.inputs.is_empty()) {
            return Err("that node has no input".into());
        }
        self.connect(up, node, 0)?;
        if let Err(e) = self.connect(node, to, slot) {
            self.disconnect(node, 0);
            return Err(e);
        }
        Ok(())
    }

    /// Nodes that read from `id`, as (node, slot).
    #[allow(dead_code)] // used by tests and the scripting / copilot layer
    pub fn outputs_of(&self, id: NodeId) -> Vec<(NodeId, usize)> {
        let mut out = Vec::new();
        for n in &self.nodes {
            for (slot, i) in n.inputs.iter().enumerate() {
                if *i == Some(id) {
                    out.push((n.id, slot));
                }
            }
        }
        out
    }
}

/// Sizes a node's input list to its type: fixed inputs get exactly their
/// count, variadic inputs keep their connections plus one empty slot.
pub fn normalize_inputs(n: &mut Node) {
    match n.kind.inputs() {
        Inputs::Fixed(labels) => n.inputs.resize(labels.len(), None),
        Inputs::Variadic => {
            while n.inputs.len() > 1 && n.inputs[n.inputs.len() - 1].is_none() && n.inputs[n.inputs.len() - 2].is_none() {
                n.inputs.pop();
            }
            if n.inputs.last().map_or(true, |i| i.is_some()) {
                n.inputs.push(None);
            }
        }
    }
}

pub type CookResult = Result<Arc<Geo>, String>;

/// Evaluates nodes on demand and caches each node's last result.
pub struct Cooker {
    cache: HashMap<NodeId, (u64, CookResult)>,
    /// Milliseconds spent actually cooking (not cache hits) in the last call.
    pub last_ms: f32,
    /// How many nodes really cooked in the last call.
    pub last_cooked: usize,
    /// Current frame for `$F` (time-dependent nodes re-cook when it changes).
    pub frame: f32,
    /// Geometry arriving at the subnet being cooked (or edited): SubnetInput i reads slot i.
    pub subnet_inputs: Vec<Option<Arc<Geo>>>,
}

impl Default for Cooker {
    fn default() -> Self {
        Self { cache: HashMap::new(), last_ms: 0.0, last_cooked: 0, frame: 1.0, subnet_inputs: vec![] }
    }
}

impl Cooker {
    pub fn cook(&mut self, g: &Graph, id: NodeId) -> CookResult {
        self.last_ms = 0.0;
        self.last_cooked = 0;
        let mut stack = HashSet::new();
        self.cook_inner(g, id, &mut stack).1
    }

    /// The cached result of a node from its most recent cook, if any.
    pub fn status(&self, id: NodeId) -> Option<&CookResult> {
        self.cache.get(&id).map(|(_, r)| r)
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// Drops cache entries for nodes that no longer exist.
    pub fn prune(&mut self, g: &Graph) {
        self.cache.retain(|id, _| g.node(*id).is_some());
    }

    fn cook_inner(&mut self, g: &Graph, id: NodeId, stack: &mut HashSet<NodeId>) -> (u64, CookResult) {
        let Some(node) = g.node(id) else { return (0, Err("missing node".into())) };
        if !stack.insert(id) {
            return (0, Err("the network has a loop".into()));
        }
        let mut h = DefaultHasher::new();
        // parameters with their expressions evaluated: an expression change, a referenced
        // parameter or the frame all show up here
        let used_time = Cell::new(false);
        let kind = match g.effective_kind(id, self.frame, &used_time) {
            Ok(k) => k,
            Err(e) => {
                stack.remove(&id);
                let r: CookResult = Err(e);
                self.cache.insert(id, (0, r.clone()));
                return (0, r);
            }
        };
        serde_json::to_string(&kind).unwrap_or_default().hash(&mut h);
        kind.hash_external(&mut h);
        if used_time.get() || kind.uses_time() {
            self.frame.to_bits().hash(&mut h);
        }
        if let NodeKind::SubnetInput { index } = &kind {
            match self.subnet_inputs.get(*index as usize) {
                Some(Some(g)) => (Arc::as_ptr(g) as usize).hash(&mut h),
                _ => 0usize.hash(&mut h),
            }
        }
        node.bypass.hash(&mut h);
        let mut inputs = Vec::with_capacity(node.inputs.len());
        let mut upstream_err = None;
        for (slot, inp) in node.inputs.iter().enumerate() {
            match inp {
                Some(up) => {
                    let (uh, r) = self.cook_inner(g, *up, stack);
                    uh.hash(&mut h);
                    match r {
                        Ok(geo) => inputs.push(Some(geo)),
                        Err(_) => {
                            let name = g.node(*up).map(|n| n.name.clone()).unwrap_or_default();
                            upstream_err.get_or_insert(format!("input {} ({name}) has an error", slot + 1));
                            inputs.push(None);
                        }
                    }
                }
                None => {
                    0u64.hash(&mut h);
                    inputs.push(None);
                }
            }
        }
        stack.remove(&id);
        let hash = h.finish();
        if let Some(e) = upstream_err {
            let r: CookResult = Err(e);
            self.cache.insert(id, (hash, r.clone()));
            return (hash, r);
        }
        if let Some((ch, r)) = self.cache.get(&id) {
            if *ch == hash {
                return (hash, r.clone());
            }
        }
        let t0 = Instant::now();
        let r: CookResult = if node.bypass {
            Ok(inputs.first().cloned().flatten().unwrap_or_default())
        } else if let NodeKind::SubnetInput { index } = &kind {
            self.subnet_inputs.get(*index as usize).cloned().flatten().ok_or_else(|| format!("subnet input {} is not connected", index + 1))
        } else {
            nodes::cook_at(&kind, &inputs, self.frame).map(Arc::new)
        };
        self.last_ms += t0.elapsed().as_secs_f32() * 1000.0;
        self.last_cooked += 1;
        self.cache.insert(id, (hash, r.clone()));
        (hash, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(n: &str) -> NodeKind {
        NodeKind::from_type_name(n).unwrap()
    }

    #[test]
    fn add_connect_cook_and_cache() {
        let mut g = Graph::default();
        let b = g.add(kind("Box"), [0.0, 0.0]);
        let t = g.add(kind("Transform"), [0.0, 60.0]);
        g.connect(b, t, 0).unwrap();
        assert_eq!(g.node(b).unwrap().name, "box1");
        let mut c = Cooker::default();
        let r1 = c.cook(&g, t).unwrap();
        assert_eq!(c.last_cooked, 2);
        let r2 = c.cook(&g, t).unwrap();
        assert_eq!(c.last_cooked, 0, "second cook is all cache hits");
        assert!(Arc::ptr_eq(&r1, &r2));
        // changing a parameter upstream recooks both nodes
        if let NodeKind::Box { size, .. } = &mut g.node_mut(b).unwrap().kind {
            size[0] = 3.0;
        }
        let r3 = c.cook(&g, t).unwrap();
        assert_eq!(c.last_cooked, 2);
        assert!((r3.volume() - 3.0).abs() < 1e-4);
    }

    #[test]
    fn loops_are_rejected() {
        let mut g = Graph::default();
        let a = g.add(kind("Transform"), [0.0, 0.0]);
        let b = g.add(kind("Transform"), [0.0, 0.0]);
        g.connect(a, b, 0).unwrap();
        assert!(g.connect(b, a, 0).is_err());
        assert!(g.connect(a, a, 0).is_err());
    }

    #[test]
    fn errors_propagate_downstream() {
        let mut g = Graph::default();
        let t = g.add(kind("Transform"), [0.0, 0.0]);
        let n = g.add(kind("Null"), [0.0, 0.0]);
        g.connect(t, n, 0).unwrap();
        let mut c = Cooker::default();
        let e = c.cook(&g, n).unwrap_err();
        assert!(e.contains("transform1"), "{e}");
        assert!(c.status(t).unwrap().is_err());
    }

    #[test]
    fn bypass_passes_input_through() {
        let mut g = Graph::default();
        let b = g.add(kind("Box"), [0.0, 0.0]);
        let s = g.add(kind("Subdivide"), [0.0, 0.0]);
        g.connect(b, s, 0).unwrap();
        g.node_mut(s).unwrap().bypass = true;
        let mut c = Cooker::default();
        assert_eq!(c.cook(&g, s).unwrap().prims.len(), 6);
    }

    #[test]
    fn variadic_inputs_grow_and_shrink() {
        let mut g = Graph::default();
        let a = g.add(kind("Box"), [0.0, 0.0]);
        let b = g.add(kind("Sphere"), [0.0, 0.0]);
        let m = g.add(kind("Merge"), [0.0, 0.0]);
        assert_eq!(g.node(m).unwrap().inputs.len(), 1);
        g.connect(a, m, 0).unwrap();
        g.connect(b, m, 1).unwrap();
        assert_eq!(g.node(m).unwrap().inputs.len(), 3);
        g.disconnect(m, 1);
        assert_eq!(g.node(m).unwrap().inputs, vec![Some(a), None]);
        assert_eq!(g.outputs_of(a), vec![(m, 0)]);
    }

    #[test]
    fn remove_clears_wires_and_moves_display() {
        let mut g = Graph::default();
        let b = g.add(kind("Box"), [0.0, 0.0]);
        let t = g.add(kind("Transform"), [0.0, 0.0]);
        g.connect(b, t, 0).unwrap();
        g.display = Some(t);
        g.remove(t);
        assert_eq!(g.display, Some(b));
        g.remove(b);
        assert_eq!(g.display, None);
        // ids are never reused after removal
        let n = g.add(kind("Box"), [0.0, 0.0]);
        assert!(n > t);
    }

    #[test]
    fn copy_paste_keeps_internal_wires_only() {
        let mut g = crate::examples::twisted_tower();
        let ids: Vec<NodeId> = ["polyextrude1", "twist1"].iter().map(|n| g.find_by_name(n).unwrap().id).collect();
        let clip = g.copy(&ids);
        // the wire from box1 (not copied) is dropped; polyextrude1 -> twist1 stays
        assert_eq!(clip.nodes[0].inputs, vec![None]);
        let text = serde_json::to_string(&clip).unwrap();
        let back: Clip = serde_json::from_str(&text).unwrap();
        let new = g.paste(&back, [200.0, 0.0]);
        assert_eq!(new.len(), 2);
        let (a, b) = (g.node(new[0]).unwrap(), g.node(new[1]).unwrap());
        assert_eq!(b.inputs, vec![Some(a.id)]);
        assert_eq!((a.name.as_str(), b.name.as_str()), ("polyextrude2", "twist2"));
        assert!(a.pos[0] > 150.0);
        assert!(new.iter().all(|id| !ids.contains(id)));
    }

    #[test]
    fn layout_rows_follow_the_wiring() {
        let mut g = crate::examples::scattered_spheres();
        for n in &mut g.nodes {
            n.pos = [0.0, 0.0];
        }
        let ids: Vec<NodeId> = g.nodes.iter().map(|n| n.id).collect();
        g.layout(&ids);
        let y = |name: &str| g.find_by_name(name).unwrap().pos[1];
        assert!(y("grid1") < y("mountain1") && y("mountain1") < y("scatter1"));
        assert!(y("copytopoints1") < y("merge1") && y("merge1") < y("OUT"));
        // nothing overlaps
        for a in &g.nodes {
            for b in &g.nodes {
                assert!(a.id == b.id || a.pos != b.pos, "{} and {} overlap", a.name, b.name);
            }
        }
    }

    #[test]
    fn insert_a_node_into_a_wire() {
        let mut g = crate::examples::twisted_tower();
        let tw = g.find_by_name("twist1").unwrap().id;
        let up = g.node(tw).unwrap().inputs[0].unwrap();
        let sub = g.add(kind("Subdivide"), [0.0, 0.0]);
        g.insert_into_wire(sub, tw, 0).unwrap();
        assert_eq!(g.node(sub).unwrap().inputs, vec![Some(up)]);
        assert_eq!(g.node(tw).unwrap().inputs, vec![Some(sub)]);
        let b = g.add(kind("Box"), [0.0, 0.0]);
        assert!(g.insert_into_wire(b, tw, 0).is_err(), "a generator has no input");
    }

    #[test]
    fn ids_are_shared_with_notes_and_boxes() {
        let mut g = Graph::default();
        let n = g.alloc_id();
        g.notes.push(Note { id: n, pos: [0.0, 0.0], size: [100.0, 60.0], text: "hi".into() });
        let b = g.add(kind("Box"), [0.0, 0.0]);
        assert_ne!(n, b);
        let json = crate::document::to_json(&g);
        assert_eq!(crate::document::from_json(&json).unwrap(), g);
        // older files without notes/boxes/colours still load
        let old = r#"{"format":"procforge-network","version":1,"graph":{"nodes":[],"display":null,"next_id":0}}"#;
        assert!(crate::document::from_json(old).unwrap().notes.is_empty());
    }

    #[test]
    fn expressions_and_channel_references() {
        let mut g = Graph::default();
        let s = g.add(kind("Sphere"), [0.0, 0.0]);
        let b = g.add(kind("Box"), [0.0, 0.0]);
        g.display = Some(b);
        // the box is as tall as the sphere is wide, and sits on the ground
        g.node_mut(b).unwrap().exprs.insert("size.y".into(), "ch(\"../sphere1/radius\") * 2".into());
        g.node_mut(b).unwrap().exprs.insert("center.y".into(), "ch(\"size.y\") / 2".into());
        let mut c = Cooker::default();
        let (_, mx) = c.cook(&g, b).unwrap().bounds().unwrap();
        assert!((mx.y - 1.0).abs() < 1e-5, "sphere radius 0.5 -> height 1, got {}", mx.y);
        // changing the referenced parameter recooks the box
        if let NodeKind::Sphere { radius, .. } = &mut g.node_mut(s).unwrap().kind {
            *radius = 2.0;
        }
        let (_, mx) = c.cook(&g, b).unwrap().bounds().unwrap();
        assert!((mx.y - 4.0).abs() < 1e-4);
        // integer parameters round; errors name the parameter
        g.node_mut(b).unwrap().exprs.insert("divisions".into(), "2.6".into());
        assert!(matches!(g.effective_kind(b, 1.0, &Cell::new(false)).unwrap(), NodeKind::Box { divisions: 3, .. }));
        g.node_mut(b).unwrap().exprs.insert("divisions".into(), "ch(\"../nope/x\")".into());
        assert!(c.cook(&g, b).unwrap_err().contains("no node called 'nope'"));
        // a reference loop is caught instead of overflowing the stack
        g.node_mut(b).unwrap().exprs.insert("divisions".into(), "ch(\"divisions\")".into());
        assert!(c.cook(&g, b).unwrap_err().contains("loop"));
    }

    #[test]
    fn time_dependent_nodes_recook_per_frame() {
        let mut g = Graph::default();
        let t = g.add(kind("Twist"), [0.0, 0.0]);
        let b = g.add(kind("Box"), [0.0, 0.0]);
        g.connect(b, t, 0).unwrap();
        g.node_mut(t).unwrap().exprs.insert("angle".into(), "$F * 10".into());
        let mut c = Cooker::default();
        c.frame = 1.0;
        c.cook(&g, t).unwrap();
        c.frame = 2.0;
        c.cook(&g, t).unwrap();
        assert_eq!(c.last_cooked, 1, "only the twist depends on time");
        c.cook(&g, t).unwrap();
        assert_eq!(c.last_cooked, 0, "same frame is a cache hit");
        let json = crate::document::to_json(&g);
        assert_eq!(crate::document::from_json(&json).unwrap(), g, "expressions are saved");
    }

    #[test]
    fn keyframe_channels() {
        let k = |f: f32, v: f32, i: Interp| Key { frame: f, value: v, interp: i };
        let lin = [k(1.0, 0.0, Interp::Linear), k(11.0, 10.0, Interp::Linear)];
        assert_eq!(eval_keys(&lin, 6.0), Some(5.0));
        assert_eq!(eval_keys(&lin, -5.0), Some(0.0), "holds before the first key");
        assert_eq!(eval_keys(&lin, 50.0), Some(10.0), "holds after the last key");
        let con = [k(1.0, 2.0, Interp::Constant), k(10.0, 7.0, Interp::Constant)];
        assert_eq!(eval_keys(&con, 9.9), Some(2.0));
        // smooth: eases in and out, passes through the keys, symmetric about the middle
        let sm = [k(0.0, 0.0, Interp::Smooth), k(10.0, 1.0, Interp::Smooth)];
        assert_eq!(eval_keys(&sm, 5.0), Some(0.5));
        assert!(eval_keys(&sm, 1.0).unwrap() < 0.1, "slow start");
        assert!(eval_keys(&[], 1.0).is_none());
        let mut keys = vec![];
        set_key(&mut keys, 10.0, 1.0, Interp::Smooth);
        set_key(&mut keys, 1.0, 0.0, Interp::Smooth);
        set_key(&mut keys, 10.0, 3.0, Interp::Linear);
        assert_eq!(keys.len(), 2);
        assert_eq!((keys[0].frame, keys[1].value, keys[1].interp), (1.0, 3.0, Interp::Linear));
    }

    #[test]
    fn keyed_parameters_animate_and_expressions_win() {
        let mut g = Graph::default();
        let b = g.add(kind("Box"), [0.0, 0.0]);
        let keys = vec![Key { frame: 1.0, value: 1.0, interp: Interp::Linear }, Key { frame: 21.0, value: 3.0, interp: Interp::Linear }];
        g.node_mut(b).unwrap().keys.insert("size.y".into(), keys);
        let mut c = Cooker::default();
        c.frame = 11.0;
        let (mn, mx) = c.cook(&g, b).unwrap().bounds().unwrap();
        assert!((mx.y - mn.y - 2.0).abs() < 1e-4);
        c.frame = 21.0;
        c.cook(&g, b).unwrap();
        assert_eq!(c.last_cooked, 1, "keys make the node time-dependent");
        // ch() sees the animated value
        let s = g.add(kind("Sphere"), [0.0, 0.0]);
        g.node_mut(s).unwrap().exprs.insert("radius".into(), "ch(\"../box1/size.y\")".into());
        assert!(matches!(g.effective_kind(s, 21.0, &Cell::new(false)).unwrap(), NodeKind::Sphere { radius, .. } if (radius - 3.0).abs() < 1e-5));
        // an expression on the same parameter overrides the keys
        g.node_mut(b).unwrap().exprs.insert("size.y".into(), "5".into());
        assert!(matches!(g.effective_kind(b, 11.0, &Cell::new(false)).unwrap(), NodeKind::Box { size, .. } if size[1] == 5.0));
        assert_eq!(g.frame_range(), (1.0, 120.0));
        g.range = [10.0, 50.0];
        assert_eq!(g.frame_range(), (10.0, 50.0));
        assert_eq!(crate::document::from_json(&crate::document::to_json(&g)).unwrap(), g, "keys and range are saved");
    }

    #[test]
    fn collapse_into_a_subnet_keeps_the_result() {
        let mut g = crate::examples::twisted_tower();
        let before = Cooker::default().cook(&g, g.display.unwrap()).unwrap();
        let ids: Vec<NodeId> = ["polyextrude1", "twist1"].iter().map(|n| g.find_by_name(n).unwrap().id).collect();
        let sub = g.collapse(&ids, "tower_core").unwrap();
        assert_eq!(g.nodes.len(), 3, "box1, tower_core, color1");
        assert_eq!(g.node(sub).unwrap().name, "tower_core");
        let NodeKind::Subnet { graph: inner, .. } = &g.node(sub).unwrap().kind else { panic!() };
        assert_eq!(inner.nodes.len(), 3, "the two nodes plus input1");
        assert!(inner.find_by_name("input1").is_some());
        let after = Cooker::default().cook(&g, g.display.unwrap()).unwrap();
        assert_eq!(after.points.len(), before.points.len());
        assert!((after.volume() - before.volume()).abs() < 1e-4);
        // two separate outputs can't be collapsed
        let mut s = crate::examples::scattered_spheres();
        let two: Vec<NodeId> = ["mountain1", "sphere1"].iter().map(|n| s.find_by_name(n).unwrap().id).collect();
        assert!(s.collapse(&two, "x").is_err());
    }

    #[test]
    fn promoted_parameters_and_animation_inside_subnets() {
        let mut g = crate::examples::twisted_tower();
        let tw = g.find_by_name("twist1").unwrap().id;
        let sub = g.collapse(&[tw], "spin").unwrap();
        if let NodeKind::Subnet { graph: inner, params, .. } = &mut g.node_mut(sub).unwrap().kind {
            params.insert("amount".into(), 0.0);
            let t = inner.find_by_name("twist1").unwrap().id;
            inner.node_mut(t).unwrap().exprs.insert("angle".into(), "ch(\"../amount\")".into());
        }
        let mut c = Cooker::default();
        let flat = c.cook(&g, g.display.unwrap()).unwrap();
        if let NodeKind::Subnet { params, .. } = &mut g.node_mut(sub).unwrap().kind {
            params.insert("amount".into(), 90.0);
        }
        let turned = c.cook(&g, g.display.unwrap()).unwrap();
        assert_ne!(flat.points, turned.points, "the promoted parameter reaches inside");
        // animation inside a subnet makes the subnet recook per frame
        if let NodeKind::Subnet { graph: inner, .. } = &mut g.node_mut(sub).unwrap().kind {
            let t = inner.find_by_name("twist1").unwrap().id;
            inner.node_mut(t).unwrap().exprs.insert("angle".into(), "$F".into());
        }
        c.frame = 5.0;
        c.cook(&g, sub).unwrap();
        c.frame = 6.0;
        c.cook(&g, sub).unwrap();
        assert_eq!(c.last_cooked, 1);
        assert_eq!(crate::document::from_json(&crate::document::to_json(&g)).unwrap(), g, "subnets save and load");
    }

    #[test]
    fn names_stay_unique() {
        let mut g = Graph::default();
        let a = g.add(kind("Box"), [0.0, 0.0]);
        let b = g.add(kind("Box"), [0.0, 0.0]);
        assert_eq!(g.node(b).unwrap().name, "box2");
        g.rename(b, "box1");
        assert_ne!(g.node(b).unwrap().name, g.node(a).unwrap().name);
        g.rename(a, "OUT");
        assert_eq!(g.node(a).unwrap().name, "OUT");
    }
}
