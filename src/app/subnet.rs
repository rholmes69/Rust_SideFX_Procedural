//! Diving into subnets and climbing out, the root network for saving, promoted
//! parameters, and saving subnets as library assets.

use super::App;
use crate::document;
use crate::graph::{Cooker, Graph, NodeId};
use crate::nodes::NodeKind;
use super::NetView;

/// One level up: the network that contains the subnet being edited.
pub struct Level {
    pub graph: Graph,
    pub subnet: NodeId,
    undo: Vec<String>,
    redo: Vec<String>,
    snapshot: String,
    selected: Option<NodeId>,
    net: NetView,
    cooker: Cooker,
}

/// What the subnet's parameter panel asked for.
#[derive(Clone, Copy, PartialEq)]
pub enum SubnetAction {
    Dive,
    SaveAsset,
    Detach,
}

impl App {
    /// Names from the root down to the network being edited.
    pub(super) fn path_names(&self) -> Vec<String> {
        let mut v = vec!["root".to_string()];
        for l in &self.levels {
            v.push(l.graph.node(l.subnet).map(|n| n.name.clone()).unwrap_or_default());
        }
        v
    }

    /// The whole document: the current network folded back into the subnets above it.
    pub(super) fn root_graph(&self) -> Graph {
        let mut inner = self.graph.clone();
        inner.parent_params.clear();
        for l in self.levels.iter().rev() {
            let mut parent = l.graph.clone();
            if let Some(NodeKind::Subnet { graph, .. }) = parent.node_mut(l.subnet).map(|n| &mut n.kind) {
                **graph = inner;
            }
            inner = parent;
        }
        inner
    }

    pub(super) fn dive(&mut self, id: NodeId) {
        let Some(NodeKind::Subnet { graph, params, .. }) = self.graph.node(id).map(|n| n.kind.clone()) else { return };
        let mut inner = *graph;
        inner.parent_params = params;
        let frame = self.cooker.frame;
        let parent = std::mem::replace(&mut self.graph, inner);
        self.levels.push(Level {
            graph: parent,
            subnet: id,
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            snapshot: std::mem::take(&mut self.snapshot),
            selected: self.selected,
            net: std::mem::take(&mut self.net),
            cooker: std::mem::take(&mut self.cooker),
        });
        self.cooker.frame = frame;
        self.snapshot = document::to_json(&self.graph);
        self.selected = self.graph.display;
        self.wire_from = None;
        self.tab_menu = None;
        self.refresh_subnet_context();
        self.status = format!("Inside {} (U or the path bar goes back up)", self.path_names().join(" / "));
    }

    pub(super) fn climb(&mut self) {
        let Some(level) = self.levels.pop() else { return };
        let frame = self.cooker.frame;
        let mut inner = std::mem::replace(&mut self.graph, level.graph);
        inner.parent_params.clear();
        if let Some(NodeKind::Subnet { graph, .. }) = self.graph.node_mut(level.subnet).map(|n| &mut n.kind) {
            **graph = inner;
        }
        // the parent's undo history comes back; the subnet edit becomes one new step
        self.undo = level.undo;
        self.redo = level.redo;
        self.snapshot = level.snapshot;
        self.selected = Some(level.subnet).or(level.selected);
        self.net = level.net;
        self.cooker = level.cooker;
        self.cooker.frame = frame;
        self.wire_from = None;
        self.tab_menu = None;
        self.refresh_subnet_context();
    }

    pub(super) fn climb_to(&mut self, depth: usize) {
        while self.levels.len() > depth {
            self.climb();
        }
    }

    /// While inside a subnet: its promoted parameters and the geometry arriving at its inputs.
    pub(super) fn refresh_subnet_context(&mut self) {
        let frame = self.cooker.frame;
        let Some(level) = self.levels.last_mut() else {
            self.cooker.subnet_inputs.clear();
            self.graph.parent_params.clear();
            return;
        };
        let Some(node) = level.graph.node(level.subnet).cloned() else { return };
        if let NodeKind::Subnet { params, .. } = &node.kind {
            if &self.graph.parent_params != params {
                self.graph.parent_params = params.clone();
            }
        }
        level.cooker.frame = frame;
        let inputs: Vec<_> = node.inputs.iter().map(|i| i.and_then(|u| level.cooker.cook(&level.graph, u).ok())).collect();
        self.cooker.subnet_inputs = inputs;
    }

    /// The promoted parameters of the subnet being edited (for "Promote to subnet").
    pub(super) fn promote_target(levels: &mut [Level]) -> Option<&mut std::collections::BTreeMap<String, f32>> {
        let l = levels.last_mut()?;
        match &mut l.graph.node_mut(l.subnet)?.kind {
            NodeKind::Subnet { params, .. } => Some(params),
            _ => None,
        }
    }

    pub(super) fn collapse_selection(&mut self) {
        let ids = self.selection();
        match self.graph.collapse(&ids, "subnet") {
            Ok(id) => {
                self.select_only(id);
                self.cooker.prune(&self.graph);
                self.status = format!("Collapsed {} node(s) into a subnet; press I to go inside", ids.len());
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn subnet_action(&mut self, id: NodeId, action: SubnetAction) {
        match action {
            SubnetAction::Dive => self.dive(id),
            SubnetAction::Detach => {
                if let Some(NodeKind::Subnet { asset, .. }) = self.graph.node_mut(id).map(|n| &mut n.kind) {
                    *asset = None;
                    self.status = "Detached from the asset; this subnet now changes on its own".into();
                }
            }
            SubnetAction::SaveAsset => {
                let Some(node) = self.graph.node(id).cloned() else { return };
                let NodeKind::Subnet { asset, graph, params } = node.kind else { return };
                let name = asset.unwrap_or_else(|| node.name.clone());
                let dir = crate::assets::default_dir();
                match crate::assets::save(&dir, &name, &graph, &params) {
                    Ok(path) => {
                        if let Some(NodeKind::Subnet { asset, .. }) = self.graph.node_mut(id).map(|n| &mut n.kind) {
                            *asset = Some(name.clone());
                        }
                        // every instance, here and in the networks above, picks up the change
                        let mut count = crate::assets::refresh(&mut self.graph, &name, &graph, &params);
                        for l in &mut self.levels {
                            count += crate::assets::refresh(&mut l.graph, &name, &graph, &params);
                        }
                        self.status = format!("Saved asset '{name}' to {} ({count} instance(s) up to date)", path.display());
                    }
                    Err(e) => self.status = e,
                }
            }
        }
    }
}
