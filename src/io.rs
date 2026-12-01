//! Geometry file formats: OBJ (polygons kept) and STL (triangles, binary or ASCII).

use crate::geo::Geo;
use glam::Vec3;
use std::fmt::Write as _;
use std::path::Path;

pub fn export_obj(g: &Geo) -> String {
    let mut s = String::from("# Exported by ProcForge\n");
    for p in &g.points {
        let _ = writeln!(s, "v {} {} {}", p.x, p.y, p.z);
    }
    for p in &g.prims {
        let tag = if p.closed { "f" } else { "l" };
        let idx: Vec<String> = p.verts.iter().map(|v| (v + 1).to_string()).collect();
        let _ = writeln!(s, "{tag} {}", idx.join(" "));
    }
    s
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
