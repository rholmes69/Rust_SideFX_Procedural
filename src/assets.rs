//! Digital assets: subnets saved to a user library (`%APPDATA%\ProcForge\assets\*.pfasset`).
//! Instances remember the asset's name and are refreshed when the asset is saved again.

use crate::graph::Graph;
use crate::nodes::NodeKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "procforge-asset";
pub const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct AssetFile {
    format: String,
    version: u32,
    name: String,
    graph: Graph,
    params: BTreeMap<String, f32>,
}

pub fn default_dir() -> PathBuf {
    crate::settings::path().parent().map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir).join("assets")
}

/// A file-system-safe version of an asset name.
fn file_name(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    format!("{}.pfasset", if s.is_empty() { "asset".into() } else { s })
}

pub fn save(dir: &Path, name: &str, graph: &Graph, params: &BTreeMap<String, f32>) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("give the asset a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let mut g = graph.clone();
    g.parent_params.clear();
    let doc = AssetFile { format: FORMAT.into(), version: VERSION, name: name.into(), graph: g, params: params.clone() };
    let path = dir.join(file_name(name));
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    crate::io::write_atomic(&path, text.as_bytes()).map_err(|e| format!("could not save {}: {e}", path.display()))?;
    Ok(path)
}

/// Asset names in the library, sorted.
pub fn list(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "pfasset"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<AssetFile>(&t).ok())
        .filter(|a| a.format == FORMAT)
        .map(|a| a.name)
        .collect();
    out.sort_by_key(|n| n.to_ascii_lowercase());
    out
}

pub fn load(dir: &Path, name: &str) -> Result<(Graph, BTreeMap<String, f32>), String> {
    let path = dir.join(file_name(name));
    let text = std::fs::read_to_string(&path).map_err(|_| format!("no asset called '{name}' in the library"))?;
    let a: AssetFile = serde_json::from_str(&text).map_err(|e| format!("asset '{name}' is damaged: {e}"))?;
    if a.format != FORMAT || a.version > VERSION {
        return Err(format!("asset '{name}' was saved by a newer ProcForge"));
    }
    Ok((a.graph, a.params))
}

/// A new Subnet node that is an instance of the asset.
pub fn instance(dir: &Path, name: &str) -> Result<NodeKind, String> {
    let (graph, params) = load(dir, name)?;
    Ok(NodeKind::Subnet { asset: Some(name.to_string()), graph: Box::new(graph), params })
}

/// Replaces the network of every instance of `name` (also inside other subnets).
/// Instances keep their own values for parameters the asset still has.
pub fn refresh(g: &mut Graph, name: &str, asset: &Graph, defaults: &BTreeMap<String, f32>) -> usize {
    let mut n = 0;
    for node in &mut g.nodes {
        if let NodeKind::Subnet { asset: a, graph, params } = &mut node.kind {
            if a.as_deref() == Some(name) {
                **graph = asset.clone();
                let old = std::mem::take(params);
                *params = defaults.iter().map(|(k, v)| (k.clone(), *old.get(k).unwrap_or(v))).collect();
                n += 1;
            } else {
                n += refresh(graph, name, asset, defaults);
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_list_instance_and_refresh() {
        let dir = std::env::temp_dir().join(format!("procforge_assets_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut g = crate::examples::twisted_tower();
        let tw = g.find_by_name("twist1").unwrap().id;
        let sub = g.collapse(&[tw], "spinner").unwrap();
        let NodeKind::Subnet { graph, .. } = g.node(sub).unwrap().kind.clone() else { panic!() };
        let mut params = BTreeMap::new();
        params.insert("amount".to_string(), 45.0);
        save(&dir, "Spinner v1", &graph, &params).unwrap();
        assert_eq!(list(&dir), vec!["Spinner v1".to_string()]);
        // two instances, one with its own value
        let a = instance(&dir, "Spinner v1").unwrap();
        let mut host = Graph::default();
        let i1 = host.add(a.clone(), [0.0, 0.0]);
        let i2 = host.add(a, [200.0, 0.0]);
        if let NodeKind::Subnet { params, .. } = &mut host.node_mut(i2).unwrap().kind {
            params.insert("amount".into(), 10.0);
        }
        // the asset gains a parameter and a node
        let mut v2 = (*graph).clone();
        v2.add(NodeKind::Null, [0.0, 200.0]);
        let mut p2 = params.clone();
        p2.insert("height".into(), 2.0);
        save(&dir, "Spinner v1", &v2, &p2).unwrap();
        let (new_graph, defaults) = load(&dir, "Spinner v1").unwrap();
        assert_eq!(refresh(&mut host, "Spinner v1", &new_graph, &defaults), 2);
        for (id, amount) in [(i1, 45.0), (i2, 10.0)] {
            let NodeKind::Subnet { graph, params, .. } = &host.node(id).unwrap().kind else { panic!() };
            assert_eq!(graph.nodes.len(), v2.nodes.len());
            assert_eq!(params["amount"], amount, "instances keep their own values");
            assert_eq!(params["height"], 2.0, "new parameters get the default");
        }
        assert!(load(&dir, "nope").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
