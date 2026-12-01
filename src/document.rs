//! The `.procforge` network file: versioned JSON, saved atomically.

use crate::graph::{normalize_inputs, Graph};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FORMAT: &str = "procforge-network";
pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "procforge";

#[derive(Serialize, Deserialize)]
struct FileDoc {
    format: String,
    version: u32,
    graph: Graph,
}

pub fn to_json(graph: &Graph) -> String {
    let doc = FileDoc { format: FORMAT.into(), version: VERSION, graph: graph.clone() };
    serde_json::to_string_pretty(&doc).expect("graph serializes")
}

pub fn from_json(text: &str) -> Result<Graph, String> {
    let doc: FileDoc = serde_json::from_str(text).map_err(|e| format!("not a ProcForge network: {e}"))?;
    if doc.format != FORMAT {
        return Err(format!("unexpected file format '{}'", doc.format));
    }
    if doc.version > VERSION {
        return Err(format!("this file was saved by a newer ProcForge (format v{}); please update", doc.version));
    }
    let mut g = doc.graph;
    // repair anything a hand edit could break
    let ids: std::collections::HashSet<u64> = g.nodes.iter().map(|n| n.id).collect();
    for n in &mut g.nodes {
        for i in &mut n.inputs {
            if i.is_some_and(|id| !ids.contains(&id)) {
                *i = None;
            }
        }
        normalize_inputs(n);
    }
    if g.display.is_some_and(|d| !ids.contains(&d)) {
        g.display = g.nodes.last().map(|n| n.id);
    }
    g.next_id = g.next_id.max(g.nodes.iter().map(|n| n.id + 1).max().unwrap_or(0));
    Ok(g)
}

pub fn save(path: &Path, graph: &Graph) -> Result<(), String> {
    crate::io::write_atomic(path, to_json(graph).as_bytes()).map_err(|e| format!("could not save {}: {e}", path.display()))
}

pub fn load(path: &Path) -> Result<Graph, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
    from_json(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::examples;

    #[test]
    fn roundtrip_every_example() {
        for (name, make) in examples::EXAMPLES {
            let g = make();
            let back = from_json(&to_json(&g)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(back, g, "{name}");
        }
    }

    #[test]
    fn save_and_load_from_disk() {
        let dir = std::env::temp_dir().join(format!("procforge_doc_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("net.procforge");
        let g = examples::scattered_spheres();
        save(&p, &g).unwrap();
        assert_eq!(load(&p).unwrap(), g);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_foreign_and_future_files() {
        assert!(from_json("{}").is_err());
        let g = Graph::default();
        let newer = to_json(&g).replace("\"version\": 1", "\"version\": 99");
        assert!(from_json(&newer).unwrap_err().contains("newer"));
        let other = to_json(&g).replace(FORMAT, "something-else");
        assert!(from_json(&other).is_err());
    }

    #[test]
    fn repairs_dangling_wires() {
        let mut g = examples::twisted_tower();
        let id = g.nodes[0].id;
        g.nodes.remove(0);
        let text = to_json(&g);
        let back = from_json(&text).unwrap();
        assert!(back.nodes.iter().all(|n| !n.inputs.contains(&Some(id))));
    }
}
