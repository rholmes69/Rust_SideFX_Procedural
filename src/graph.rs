//! The node network (pure data, saved to disk) and the cooker that evaluates
//! it with a per-node cache keyed by a hash of parameters and upstream results.

use crate::geo::Geo;
use crate::nodes::{self, Inputs, NodeKind};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// The node whose result is shown in the viewport (Houdini's display flag).
    pub display: Option<NodeId>,
    pub next_id: NodeId,
}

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

    pub fn add(&mut self, kind: NodeKind, pos: [f32; 2]) -> NodeId {
        self.next_id = self.next_id.max(self.nodes.iter().map(|n| n.id + 1).max().unwrap_or(0));
        let id = self.next_id;
        self.next_id += 1;
        let name = self.unique_name(&kind.type_name().to_ascii_lowercase());
        let mut node = Node { id, name, kind, pos, inputs: Vec::new(), bypass: false };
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
#[derive(Default)]
pub struct Cooker {
    cache: HashMap<NodeId, (u64, CookResult)>,
    /// Milliseconds spent actually cooking (not cache hits) in the last call.
    pub last_ms: f32,
    /// How many nodes really cooked in the last call.
    pub last_cooked: usize,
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
        serde_json::to_string(&node.kind).unwrap_or_default().hash(&mut h);
        node.kind.hash_external(&mut h);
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
        } else {
            nodes::cook(&node.kind, &inputs).map(Arc::new)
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
