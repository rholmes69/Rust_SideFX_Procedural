//! Geometry file formats: OBJ (polygons kept) and STL (triangles, binary or ASCII).

use crate::geo::Geo;
use glam::Vec3;
use std::fmt::Write as _;
use std::path::Path;

/// OBJ text without materials (for copying as text); see [`export_obj_with_mtl`].
pub fn export_obj(g: &Geo) -> String {
    obj_text(g, None)
}

/// The material name for a colour, the same in every file and frame (`pf_rrggbb`).
pub fn material_name(c: [f32; 3]) -> String {
    let b = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("pf_{:02x}{:02x}{:02x}", b[0], b[1], b[2])
}

/// A `.mtl` library with one diffuse material per colour.
pub fn mtl_text(colors: &std::collections::BTreeSet<String>) -> String {
    let mut s = String::from("# Exported by ProcForge\n");
    for name in colors {
        let hex = &name[3..];
        let ch = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(204) as f32 / 255.0;
        let _ = writeln!(s, "\nnewmtl {name}\nKd {:.4} {:.4} {:.4}\nKa 0 0 0\nKs 0 0 0\nillum 1", ch(0), ch(2), ch(4));
    }
    s
}

/// The material names a geometry uses.
pub fn colors_used(g: &Geo) -> std::collections::BTreeSet<String> {
    g.prims.iter().map(|p| material_name(p.color)).collect()
}

/// OBJ text that references `mtl_file` (`mtllib`) and assigns each polygon its colour's
/// material, plus the matching `.mtl` text.
pub fn export_obj_with_mtl(g: &Geo, mtl_file: &str) -> (String, String) {
    (obj_text(g, Some(mtl_file)), mtl_text(&colors_used(g)))
}

/// Points once, then the primitives grouped into objects: one `o piece_N` per Voronoi
/// piece when the geometry has a `piece` attribute, otherwise one `o procforge`. With a
/// material library, each run of one colour gets a `usemtl`.
fn obj_text(g: &Geo, mtl_file: Option<&str>) -> String {
    let mut s = String::from("# Exported by ProcForge\n");
    if let Some(m) = mtl_file {
        let _ = writeln!(s, "mtllib {m}");
    }
    for p in &g.points {
        let _ = writeln!(s, "v {} {} {}", p.x, p.y, p.z);
    }
    let piece = g.attrs.get("piece");
    // -1 = not a piece (scenery merged with the fracture, or no piece attribute at all)
    let group = |i: usize| -> i64 {
        match (piece, g.prims[i].verts.first()) {
            (Some(a), Some(&v)) => (a.float(v as usize).round() as i64).max(-1),
            _ => -1,
        }
    };
    let mut order: Vec<usize> = (0..g.prims.len()).collect();
    order.sort_by_key(|&i| (group(i), material_name(g.prims[i].color)));
    let (mut cur_group, mut cur_mat) = (None, None);
    for i in order {
        let p = &g.prims[i];
        let grp = group(i);
        if cur_group != Some(grp) {
            if grp >= 0 {
                let _ = writeln!(s, "o piece_{grp}");
            } else {
                let _ = writeln!(s, "o procforge");
            }
            cur_group = Some(grp);
            cur_mat = None;
        }
        if mtl_file.is_some() {
            let m = material_name(p.color);
            if cur_mat.as_ref() != Some(&m) {
                let _ = writeln!(s, "usemtl {m}");
                cur_mat = Some(m);
            }
        }
        let tag = if p.closed { "f" } else { "l" };
        let idx: Vec<String> = p.verts.iter().map(|v| (v + 1).to_string()).collect();
        let _ = writeln!(s, "{tag} {}", idx.join(" "));
    }
    s
}

/// Writes `path` (.obj) and its material library next to it (same name, .mtl).
pub fn write_obj(path: &Path, g: &Geo) -> Result<(), String> {
    let mtl_path = path.with_extension("mtl");
    let mtl_file = mtl_path.file_name().and_then(|n| n.to_str()).unwrap_or("procforge.mtl").to_string();
    let (obj, mtl) = export_obj_with_mtl(g, &mtl_file);
    write_atomic(path, obj.as_bytes()).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    write_atomic(&mtl_path, mtl.as_bytes()).map_err(|e| format!("could not write {}: {e}", mtl_path.display()))
}

/// Exports a node for every frame from `start` to `end` as `<base>.<frame>.obj` (frame
/// padded to 4 digits) in `dir`, all sharing one `<base>.mtl`. Returns the number of
/// frames written. `progress` is called with each frame before it is cooked.
pub fn export_obj_sequence(
    graph: &crate::graph::Graph,
    cooker: &mut crate::graph::Cooker,
    node: crate::graph::NodeId,
    (start, end): (i32, i32),
    dir: &Path,
    base: &str,
    mut progress: impl FnMut(i32),
) -> Result<usize, String> {
    if end < start {
        return Err(format!("the frame range {start}-{end} is empty"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let base: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let base = if base.is_empty() { "procforge".to_string() } else { base };
    let mtl_file = format!("{base}.mtl");
    let old_frame = cooker.frame;
    let mut colors = std::collections::BTreeSet::new();
    let mut result = Ok(());
    for f in start..=end {
        progress(f);
        cooker.frame = f as f32;
        let geo = match cooker.cook(graph, node) {
            Ok(g) => g,
            Err(e) => {
                result = Err(format!("frame {f}: {e}"));
                break;
            }
        };
        colors.extend(colors_used(&geo));
        let path = dir.join(format!("{base}.{f:04}.obj"));
        if let Err(e) = write_atomic(&path, obj_text(&geo, Some(&mtl_file)).as_bytes()) {
            result = Err(format!("could not write {}: {e}", path.display()));
            break;
        }
    }
    cooker.frame = old_frame;
    result?;
    let mtl_path = dir.join(&mtl_file);
    write_atomic(&mtl_path, mtl_text(&colors).as_bytes()).map_err(|e| format!("could not write {}: {e}", mtl_path.display()))?;
    Ok((end - start + 1) as usize)
}

pub fn export_stl(g: &Geo) -> Vec<u8> {
    let tris = g.triangles();
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut header = [0u8; 80];
    let tag = b"ProcForge binary STL";
    header[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for (_, t) in &tris {
        let [a, b, c] = t.map(|i| g.points[i as usize]);
        let n = (b - a).cross(c - a).normalize_or_zero();
        for v in [n, a, b, c] {
            for f in [v.x, v.y, v.z] {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

pub fn import_obj(text: &str) -> Result<Geo, String> {
    let mut g = Geo::default();
    for (ln, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        let Some(tag) = it.next() else { continue };
        match tag {
            "v" => {
                let c: Vec<f32> = it.take(3).map(|x| x.parse::<f32>()).collect::<Result<_, _>>().map_err(|e| format!("line {}: {e}", ln + 1))?;
                if c.len() < 3 {
                    return Err(format!("line {}: a vertex needs 3 coordinates", ln + 1));
                }
                g.add_point(Vec3::new(c[0], c[1], c[2]));
            }
            "f" | "l" => {
                let n = g.points.len() as i64;
                let mut verts = Vec::new();
                for tok in it {
                    let first = tok.split('/').next().unwrap_or("");
                    let i: i64 = first.parse().map_err(|_| format!("line {}: bad index '{tok}'", ln + 1))?;
                    let i = if i < 0 { n + i } else { i - 1 };
                    if i < 0 || i >= n {
                        return Err(format!("line {}: index {} out of range", ln + 1, first));
                    }
                    verts.push(i as u32);
                }
                if tag == "f" && verts.len() >= 3 {
                    g.add_poly(verts);
                } else if tag == "l" && verts.len() >= 2 {
                    g.add_polyline(verts);
                }
            }
            _ => {}
        }
    }
    Ok(g)
}

pub fn import_stl(bytes: &[u8]) -> Result<Geo, String> {
    let mut g = Geo::default();
    let is_binary = bytes.len() >= 84 && {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        84 + n * 50 == bytes.len()
    };
    if is_binary {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        let f = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
        for t in 0..n {
            let base = 84 + t * 50 + 12;
            let tri: Vec<u32> = (0..3)
                .map(|k| {
                    let o = base + k * 12;
                    g.add_point(Vec3::new(f(o), f(o + 4), f(o + 8)))
                })
                .collect();
            g.add_poly(tri);
        }
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| "not a valid STL file".to_string())?;
        let mut cur = Vec::new();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("vertex") {
                let c: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
                if c.len() == 3 {
                    cur.push(g.add_point(Vec3::new(c[0], c[1], c[2])));
                }
                if cur.len() == 3 {
                    g.add_poly(std::mem::take(&mut cur));
                }
            }
        }
        if g.prims.is_empty() {
            return Err("no triangles found in STL".into());
        }
    }
    // STL stores triangle soup: weld shared corners back together
    let scale = g.bounds().map(|(a, b)| (b - a).length()).unwrap_or(1.0);
    g.fuse(scale * 1e-6);
    Ok(g)
}

pub fn load_geometry(path: &Path) -> Result<Geo, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    match ext.as_str() {
        "obj" => import_obj(&String::from_utf8_lossy(&bytes)),
        "stl" => import_stl(&bytes),
        _ => Err(format!("unsupported file type '.{ext}' (use .obj or .stl)")),
    }
}

/// Writes through a temp file and a rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims::make_box;

    #[test]
    fn obj_roundtrip_keeps_topology() {
        let b = make_box(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, 2);
        let back = import_obj(&export_obj(&b)).unwrap();
        assert_eq!(back.points.len(), b.points.len());
        assert_eq!(back.prims.len(), b.prims.len());
        assert!(back.is_closed_manifold());
        assert!((back.volume() - 6.0).abs() < 1e-4);
    }

    #[test]
    fn obj_has_materials_per_colour_and_objects_per_piece() {
        let mut a = make_box(Vec3::ONE, Vec3::ZERO, 1);
        for p in a.prims.iter_mut().take(2) {
            p.color = [1.0, 0.0, 0.0];
        }
        let mut b = make_box(Vec3::ONE, Vec3::new(3.0, 0.0, 0.0), 1);
        a.set_attr("piece", crate::geo::AttrData::Float(vec![0.0; a.points.len()])).unwrap();
        b.set_attr("piece", crate::geo::AttrData::Float(vec![1.0; b.points.len()])).unwrap();
        let mut g = a.clone();
        g.merge(&b);
        // scenery merged in without a piece attribute stays out of the pieces
        g.merge(&make_box(Vec3::ONE, Vec3::new(-3.0, 0.0, 0.0), 1));
        let (obj, mtl) = export_obj_with_mtl(&g, "scene.mtl");
        assert!(obj.starts_with("# Exported by ProcForge\nmtllib scene.mtl\n"));
        assert_eq!(obj.matches("\no piece_").count(), 2);
        assert!(obj.contains("\no procforge\n"), "{obj}");
        assert!(obj.contains("o piece_0\nusemtl pf_ccccd1") && obj.contains("o piece_1\nusemtl pf_ccccd1"), "{obj}");
        assert!(obj.contains("usemtl pf_ff0000"));
        assert!(mtl.contains("newmtl pf_ff0000\nKd 1.0000 0.0000 0.0000"));
        assert_eq!(mtl.matches("newmtl").count(), 2);
        // the materials and objects don't change the shape
        let back = import_obj(&obj).unwrap();
        assert_eq!(back.prims.len(), 18);
        assert!((back.volume() - 3.0).abs() < 1e-4);
        // without pieces: one object, and plain export has no materials
        let plain = export_obj(&make_box(Vec3::ONE, Vec3::ZERO, 1));
        assert!(plain.contains("o procforge") && !plain.contains("usemtl") && !plain.contains("mtllib"));
    }

    #[test]
    fn obj_sequence_writes_one_file_per_frame() {
        use crate::graph::{Cooker, Graph};
        use crate::nodes::NodeKind;
        let mut g = Graph::default();
        let bx = g.add(NodeKind::Box { size: [1.0, 1.0, 1.0], center: [0.0, 0.5, 0.0], divisions: 1 }, [0.0, 0.0]);
        let id = g.add(NodeKind::PointExpression { target: "P.y".into(), expr: "$TY + $F".into() }, [0.0, 1.0]);
        g.connect(bx, id, 0).unwrap();
        let dir = std::env::temp_dir().join(format!("procforge_seq_{}", std::process::id()));
        let mut cooker = Cooker::default();
        let mut seen = vec![];
        let n = export_obj_sequence(&g, &mut cooker, id, (3, 5), &dir, "my shot", |f| seen.push(f)).unwrap();
        assert_eq!((n, seen), (3, vec![3, 4, 5]));
        assert_eq!(cooker.frame, 1.0, "the cooker's frame is restored");
        for f in 3..=5 {
            let text = std::fs::read_to_string(dir.join(format!("my_shot.{f:04}.obj"))).unwrap();
            assert!(text.contains("mtllib my_shot.mtl"));
            let (mn, _) = import_obj(&text).unwrap().bounds().unwrap();
            assert!((mn.y - f as f32).abs() < 1e-5, "frame {f}: {}", mn.y);
        }
        assert!(std::fs::read_to_string(dir.join("my_shot.mtl")).unwrap().contains("newmtl pf_"));
        assert!(export_obj_sequence(&g, &mut cooker, id, (5, 3), &dir, "x", |_| {}).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stl_roundtrip_welds_into_closed_mesh() {
        let b = make_box(Vec3::ONE, Vec3::ZERO, 1);
        let bytes = export_stl(&b);
        assert_eq!(bytes.len(), 84 + 12 * 50);
        let back = import_stl(&bytes).unwrap();
        assert_eq!(back.points.len(), 8);
        assert!(back.is_closed_manifold());
        assert!((back.volume() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn ascii_stl_and_bad_input() {
        let s = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid";
        assert_eq!(import_stl(s.as_bytes()).unwrap().prims.len(), 1);
        assert!(import_obj("v 0 0\n").is_err());
        assert!(import_obj("v 0 0 0\nf 1 2 3\n").is_err());
    }

    #[test]
    fn atomic_write_replaces_existing() {
        let dir = std::env::temp_dir().join(format!("procforge_io_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(dir);
    }
}
