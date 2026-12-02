//! glTF 2.0 binary (.glb) export: one node per Voronoi piece (or one `procforge` node for
//! everything else), placed at the piece's centre, with one primitive per colour, flat
//! normals and a PBR material per colour. Polylines are skipped (glTF meshes here are
//! triangles only).

use crate::geo::Geo;
use glam::Vec3;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// What the exporter wrote, for the status line.
#[derive(Debug, PartialEq)]
pub struct GlbStats {
    pub nodes: usize,
    pub materials: usize,
    pub triangles: usize,
    pub skipped_lines: usize,
}

/// ProcForge colours are display (sRGB) values; glTF wants linear base colours.
fn linear(c: f32) -> f32 {
    c.clamp(0.0, 1.0).powf(2.2)
}

#[derive(Default)]
struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn align(&mut self) {
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
    }

    fn vec3s(&mut self, v: &[Vec3], with_bounds: bool) -> usize {
        self.align();
        let offset = self.data.len();
        for p in v {
            for c in [p.x, p.y, p.z] {
                self.data.extend_from_slice(&c.to_le_bytes());
            }
        }
        self.views.push(json!({"buffer": 0, "byteOffset": offset, "byteLength": v.len() * 12, "target": 34962}));
        let mut a = json!({"bufferView": self.views.len() - 1, "componentType": 5126, "count": v.len(), "type": "VEC3"});
        if with_bounds {
            let mn = v.iter().fold(Vec3::splat(f32::MAX), |a, b| a.min(*b));
            let mx = v.iter().fold(Vec3::splat(f32::MIN), |a, b| a.max(*b));
            a["min"] = json!([mn.x, mn.y, mn.z]);
            a["max"] = json!([mx.x, mx.y, mx.z]);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    fn indices(&mut self, idx: &[u32]) -> usize {
        self.align();
        let offset = self.data.len();
        for i in idx {
            self.data.extend_from_slice(&i.to_le_bytes());
        }
        self.views.push(json!({"buffer": 0, "byteOffset": offset, "byteLength": idx.len() * 4, "target": 34963}));
        self.accessors.push(json!({"bufferView": self.views.len() - 1, "componentType": 5125, "count": idx.len(), "type": "SCALAR"}));
        self.accessors.len() - 1
    }
}

/// The geometry as a .glb file. Fails when there are no polygons to export.
pub fn export_glb(g: &Geo) -> Result<(Vec<u8>, GlbStats), String> {
    let piece = g.attrs.get("piece");
    let group = |verts: &[u32]| -> i64 {
        match (piece, verts.first()) {
            (Some(a), Some(&v)) => (a.float(v as usize).round() as i64).max(-1),
            _ => -1,
        }
    };
    // colours in a fixed order -> material index
    let key = |c: [f32; 3]| crate::io::material_name(c);
    let mut colors: BTreeMap<String, [f32; 3]> = BTreeMap::new();
    // group -> material name -> polygon indices
    let mut groups: BTreeMap<i64, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    let mut skipped_lines = 0;
    for (i, p) in g.prims.iter().enumerate() {
        if !p.closed || p.verts.len() < 3 {
            skipped_lines += 1;
            continue;
        }
        let k = key(p.color);
        colors.entry(k.clone()).or_insert(p.color);
        groups.entry(group(&p.verts)).or_default().entry(k).or_default().push(i);
    }
    if groups.is_empty() {
        return Err("nothing to export: the geometry has no polygons".into());
    }
    let mat_index: BTreeMap<&String, usize> = colors.keys().enumerate().map(|(i, k)| (k, i)).collect();
    let materials: Vec<Value> = colors
        .iter()
        .map(|(name, c)| {
            json!({
                "name": name,
                "pbrMetallicRoughness": {"baseColorFactor": [linear(c[0]), linear(c[1]), linear(c[2]), 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.8},
                "doubleSided": true
            })
        })
        .collect();

    let mut bin = Bin::default();
    let (mut nodes, mut meshes) = (vec![], vec![]);
    let mut triangles = 0;
    for (grp, by_mat) in &groups {
        // the node sits at the centre of its points, so a piece rotates about itself
        let mut used: Vec<u32> = by_mat.values().flatten().flat_map(|&i| g.prims[i].verts.iter().copied()).collect();
        used.sort_unstable();
        used.dedup();
        let centre = used.iter().map(|&v| g.points[v as usize]).sum::<Vec3>() / used.len() as f32;
        let mut prims = vec![];
        for (mat, polys) in by_mat {
            // flat shading: every polygon gets its own corners with the polygon's normal
            let (mut pos, mut nrm, mut idx) = (vec![], vec![], vec![]);
            for &pi in polys {
                let p = &g.prims[pi];
                let n = g.newell(p).normalize_or(Vec3::Y);
                let base = pos.len() as u32;
                for &v in &p.verts {
                    pos.push(g.points[v as usize] - centre);
                    nrm.push(n);
                }
                for k in 1..p.verts.len() as u32 - 1 {
                    idx.extend_from_slice(&[base, base + k, base + k + 1]);
                }
            }
            triangles += idx.len() / 3;
            let a_pos = bin.vec3s(&pos, true);
            let a_nrm = bin.vec3s(&nrm, false);
            let a_idx = bin.indices(&idx);
            prims.push(json!({"attributes": {"POSITION": a_pos, "NORMAL": a_nrm}, "indices": a_idx, "material": mat_index[mat], "mode": 4}));
        }
        let name = if *grp >= 0 { format!("piece_{grp}") } else { "procforge".to_string() };
        meshes.push(json!({"name": name, "primitives": prims}));
        nodes.push(json!({"name": name, "mesh": meshes.len() - 1, "translation": [centre.x, centre.y, centre.z]}));
    }
    bin.align();
    let doc = json!({
        "asset": {"version": "2.0", "generator": "ProcForge"},
        "scene": 0,
        "scenes": [{"name": "ProcForge", "nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": bin.accessors,
        "bufferViews": bin.views,
        "buffers": [{"byteLength": bin.data.len()}],
    });
    let stats = GlbStats { nodes: groups.len(), materials: colors.len(), triangles, skipped_lines };
    Ok((pack(&doc, &bin.data), stats))
}

/// The GLB container: 12-byte header, a JSON chunk padded with spaces, a BIN chunk padded with zeros.
fn pack(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut js = serde_json::to_vec(doc).unwrap_or_default();
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    let total = 12 + 8 + js.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::AttrData;
    use crate::prims::make_box;

    /// Splits a .glb back into its JSON and binary chunk, checking the container.
    fn unpack(b: &[u8]) -> (Value, Vec<u8>) {
        let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        assert_eq!(&b[0..4], b"glTF");
        assert_eq!(u(4), 2);
        assert_eq!(u(8), b.len());
        let jl = u(12);
        assert_eq!(&b[16..20], b"JSON");
        assert_eq!(jl % 4, 0);
        let doc: Value = serde_json::from_slice(&b[20..20 + jl]).unwrap();
        let bo = 20 + jl;
        assert_eq!(&b[bo + 4..bo + 8], b"BIN\0");
        let bl = u(bo);
        assert_eq!(bo + 8 + bl, b.len());
        assert_eq!(doc["buffers"][0]["byteLength"].as_u64().unwrap() as usize, bl);
        (doc, b[bo + 8..].to_vec())
    }

    fn read_vec3s(doc: &Value, bin: &[u8], acc: usize) -> Vec<Vec3> {
        let a = &doc["accessors"][acc];
        let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let off = v["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(off % 4, 0);
        let f = |o: usize| f32::from_le_bytes(bin[o..o + 4].try_into().unwrap());
        (0..a["count"].as_u64().unwrap() as usize).map(|i| Vec3::new(f(off + i * 12), f(off + i * 12 + 4), f(off + i * 12 + 8))).collect()
    }

    #[test]
    fn pieces_become_nodes_with_materials_and_the_shape_survives() {
        let mut a = make_box(Vec3::ONE, Vec3::ZERO, 1);
        a.prims[0].color = [1.0, 0.0, 0.0];
        let mut b = make_box(Vec3::ONE, Vec3::new(3.0, 0.0, 0.0), 1);
        a.set_attr("piece", AttrData::Float(vec![0.0; a.points.len()])).unwrap();
        b.set_attr("piece", AttrData::Float(vec![1.0; b.points.len()])).unwrap();
        let mut g = a.clone();
        g.merge(&b);
        g.merge(&make_box(Vec3::ONE, Vec3::new(-3.0, 0.0, 0.0), 1));
        g.add_polyline(vec![0, 1]);
        let (bytes, stats) = export_glb(&g).unwrap();
        assert_eq!(stats, GlbStats { nodes: 3, materials: 2, triangles: 36, skipped_lines: 1 });
        let (doc, bin) = unpack(&bytes);
        let names: Vec<&str> = doc["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["procforge", "piece_0", "piece_1"]);
        assert_eq!(doc["scenes"][0]["nodes"].as_array().unwrap().len(), 3);
        // piece_0 has two colours -> two primitives; the red material is linear 1, 0, 0
        assert_eq!(doc["meshes"][1]["primitives"].as_array().unwrap().len(), 2);
        let mats = doc["materials"].as_array().unwrap();
        assert!(mats.iter().any(|m| m["pbrMetallicRoughness"]["baseColorFactor"] == json!([1.0, 0.0, 0.0, 1.0])));
        // node translation + local positions give back the world box; normals are unit length
        let t = &doc["nodes"][2]["translation"];
        let t = Vec3::new(t[0].as_f64().unwrap() as f32, t[1].as_f64().unwrap() as f32, t[2].as_f64().unwrap() as f32);
        assert!((t - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-5, "{t}");
        let prim = &doc["meshes"][2]["primitives"][0];
        let pos = read_vec3s(&doc, &bin, prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
        let (mn, mx) = pos.iter().fold((Vec3::splat(9.0), Vec3::splat(-9.0)), |(a, b), p| (a.min(*p + t), b.max(*p + t)));
        assert!((mn - Vec3::new(2.5, -0.5, -0.5)).length() < 1e-5 && (mx - Vec3::new(3.5, 0.5, 0.5)).length() < 1e-5, "{mn} {mx}");
        let acc = &doc["accessors"][prim["attributes"]["POSITION"].as_u64().unwrap() as usize];
        assert!(acc["min"].is_array() && acc["max"].is_array(), "POSITION needs min and max");
        let nrm = read_vec3s(&doc, &bin, prim["attributes"]["NORMAL"].as_u64().unwrap() as usize);
        assert!(nrm.iter().all(|n| (n.length() - 1.0).abs() < 1e-5));
    }

    #[test]
    fn plain_geometry_is_one_node_and_empty_is_an_error() {
        let (bytes, stats) = export_glb(&make_box(Vec3::ONE, Vec3::ZERO, 2)).unwrap();
        assert_eq!((stats.nodes, stats.triangles), (1, 48));
        let (doc, _) = unpack(&bytes);
        assert_eq!(doc["nodes"][0]["name"], "procforge");
        let mut lines = Geo::default();
        lines.add_point(Vec3::ZERO);
        lines.add_point(Vec3::X);
        lines.add_polyline(vec![0, 1]);
        assert!(export_glb(&lines).is_err());
    }
}
