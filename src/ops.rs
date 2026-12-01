//! Geometry operators used by the "Modify" and "Copy" nodes.

use crate::geo::{AttrData, Geo, Prim, Rng};
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::collections::HashMap;

/// Hard ceiling so a runaway parameter can't freeze the app or exhaust RAM.
pub const MAX_POINTS: usize = 4_000_000;

pub fn srt(translate: Vec3, rotate_deg: Vec3, scale: Vec3) -> Mat4 {
    let r = Quat::from_euler(
        EulerRot::XYZ,
        rotate_deg.x.to_radians(),
        rotate_deg.y.to_radians(),
        rotate_deg.z.to_radians(),
    );
    Mat4::from_scale_rotation_translation(scale, r, translate)
}

/// One Catmull-Clark subdivision step. Boundary edges use the crease rules, so
/// open grids keep their outline; open polylines pass through unchanged.
pub fn subdivide(g: &Geo) -> Geo {
    let polys: Vec<&Prim> = g.prims.iter().filter(|p| p.closed && p.verts.len() >= 3).collect();
    let n = g.points.len();
    let fpts: Vec<Vec3> = polys.iter().map(|p| g.centroid(p)).collect();

    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut edge_index: HashMap<(u32, u32), usize> = HashMap::new();
    let mut edge_verts: Vec<(u32, u32)> = Vec::new();
    let mut edge_faces: Vec<Vec<usize>> = Vec::new();
    for (fi, p) in polys.iter().enumerate() {
        let k = p.verts.len();
        for i in 0..k {
            let e = key(p.verts[i], p.verts[(i + 1) % k]);
            let ei = *edge_index.entry(e).or_insert_with(|| {
                edge_verts.push(e);
                edge_faces.push(Vec::new());
                edge_verts.len() - 1
            });
            edge_faces[ei].push(fi);
        }
    }
    let pt = |i: u32| g.points[i as usize];
    let epts: Vec<Vec3> = edge_verts
        .iter()
        .zip(&edge_faces)
        .map(|(&(a, b), fs)| {
            if fs.len() == 2 {
                (pt(a) + pt(b) + fpts[fs[0]] + fpts[fs[1]]) * 0.25
            } else {
                (pt(a) + pt(b)) * 0.5
            }
        })
        .collect();

    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut v_edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (fi, p) in polys.iter().enumerate() {
        for &v in &p.verts {
            v_faces[v as usize].push(fi);
        }
    }
    for (ei, &(a, b)) in edge_verts.iter().enumerate() {
        v_edges[a as usize].push(ei);
        v_edges[b as usize].push(ei);
    }
    let vpts: Vec<Vec3> = (0..n)
        .map(|v| {
            let p = g.points[v];
            let es = &v_edges[v];
            if es.is_empty() {
                return p;
            }
            let boundary: Vec<usize> = es.iter().copied().filter(|&e| edge_faces[e].len() != 2).collect();
            if !boundary.is_empty() {
                if boundary.len() == 2 {
                    let other = |e: usize| {
                        let (a, b) = edge_verts[e];
                        pt(if a as usize == v { b } else { a })
                    };
                    return (other(boundary[0]) + other(boundary[1]) + p * 6.0) / 8.0;
                }
                return p; // corner or non-manifold vertex: pin it
            }
            let nf = v_faces[v].len() as f32;
            let f = v_faces[v].iter().map(|&fi| fpts[fi]).sum::<Vec3>() / nf;
            let ne = es.len() as f32;
            let r = es.iter().map(|&e| (pt(edge_verts[e].0) + pt(edge_verts[e].1)) * 0.5).sum::<Vec3>() / ne;
            (f + r * 2.0 + p * (ne - 3.0)) / ne
        })
        .collect();

    let ne = epts.len() as u32;
    // new topology: point attributes are not carried over
    let mut out = Geo { points: vpts, ..Default::default() };
    out.points.extend(epts);
    out.points.extend(fpts);
    for (fi, p) in polys.iter().enumerate() {
        let k = p.verts.len();
        let f = n as u32 + ne + fi as u32;
        for i in 0..k {
            let a = p.verts[i];
            let next = p.verts[(i + 1) % k];
            let prev = p.verts[(i + k - 1) % k];
            let en = n as u32 + edge_index[&key(a, next)] as u32;
            let ep = n as u32 + edge_index[&key(prev, a)] as u32;
            out.prims.push(Prim { verts: vec![a, en, f, ep], closed: true, color: p.color });
        }
    }
    for p in g.prims.iter().filter(|p| !p.closed) {
        out.prims.push(p.clone());
    }
    out
}

/// Extrudes every polygon on its own along its normal, with an optional inset
/// of the new top face. `output_back` keeps the original face (reversed) so a
/// single extruded polygon becomes a closed solid.
pub fn poly_extrude(g: &Geo, distance: f32, inset: f32, output_back: bool) -> Geo {
    let inset = inset.clamp(0.0, 0.99);
    let mut out = Geo { points: g.points.clone(), ..Default::default() };
    for p in &g.prims {
        if !p.closed || p.verts.len() < 3 {
            out.prims.push(p.clone());
            continue;
        }
        let n = g.poly_normal(p);
        let c = g.centroid(p);
        let top: Vec<u32> = p
            .verts
            .iter()
            .map(|&v| {
                let q = g.points[v as usize];
                out.add_point(q + (c - q) * inset + n * distance)
            })
            .collect();
        let k = p.verts.len();
        for i in 0..k {
            let (a, b) = (p.verts[i], p.verts[(i + 1) % k]);
            out.prims.push(Prim { verts: vec![a, b, top[(i + 1) % k], top[i]], closed: true, color: p.color });
        }
        out.prims.push(Prim { verts: top, closed: true, color: p.color });
        if output_back {
            let mut back = p.verts.clone();
            back.reverse();
            out.prims.push(Prim { verts: back, closed: true, color: p.color });
        }
    }
    out
}

fn hash3(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32 * 2.0 - 1.0
}

/// Smooth value noise in [-1, 1].
pub fn value_noise(p: Vec3, seed: u32) -> f32 {
    let f = p.floor();
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - t * 2.0);
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut c = [0.0f32; 8];
    for (i, v) in c.iter_mut().enumerate() {
        *v = hash3(x + (i & 1) as i32, y + ((i >> 1) & 1) as i32, z + ((i >> 2) & 1) as i32, seed);
    }
    let x0 = lerp(lerp(c[0], c[1], s.x), lerp(c[2], c[3], s.x), s.y);
    let x1 = lerp(lerp(c[4], c[5], s.x), lerp(c[6], c[7], s.x), s.y);
    lerp(x0, x1, s.z)
}

pub fn fbm(p: Vec3, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    for o in 0..octaves.clamp(1, 8) {
        sum += value_noise(p * freq, seed.wrapping_add(o * 1013)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// Displaces points along their normals by fractal noise.
pub fn mountain(g: &Geo, height: f32, frequency: f32, offset: Vec3, octaves: u32, seed: u32) -> Geo {
    let normals = g.point_normals();
    let mut out = g.clone();
    for (p, n) in out.points.iter_mut().zip(normals) {
        *p += n * height * fbm(*p * frequency + offset, seed, octaves);
    }
    out
}

/// Twists around the Y axis: 0 degrees at the bottom of the bounds, `angle` at the top.
pub fn twist(g: &Geo, angle_deg: f32) -> Geo {
    let mut out = g.clone();
    let Some((mn, mx)) = g.bounds() else { return out };
    let h = (mx.y - mn.y).max(1e-6);
    for p in &mut out.points {
        let a = angle_deg.to_radians() * (p.y - mn.y) / h;
        let (s, c) = a.sin_cos();
        *p = Vec3::new(p.x * c - p.z * s, p.y, p.x * s + p.z * c);
    }
    out
}

/// Random points on the surface, area weighted. Output is a point cloud with
/// `N` (the surface normal) and `pscale` (1) attributes.
pub fn scatter(g: &Geo, count: u32, seed: u32) -> Result<Geo, String> {
    let tris = g.triangles();
    let mut cum = Vec::with_capacity(tris.len());
    let mut total = 0.0f32;
    for (_, t) in &tris {
        let [a, b, c] = t.map(|i| g.points[i as usize]);
        total += (b - a).cross(c - a).length() * 0.5;
        cum.push(total);
    }
    if total <= 0.0 {
        return Err("Scatter needs polygons with some area".into());
    }
    let mut rng = Rng::new(seed as u64);
    let mut out = Geo::default();
    let mut normals = vec![];
    for _ in 0..count.min(MAX_POINTS as u32) {
        let r = rng.f32() * total;
        let i = cum.partition_point(|&c| c < r).min(tris.len() - 1);
        let [a, b, c] = tris[i].1.map(|k| g.points[k as usize]);
        let (u, v) = (rng.f32(), rng.f32());
        let su = u.sqrt();
        out.add_point(a * (1.0 - su) + b * (su * (1.0 - v)) + c * (su * v));
        normals.push((b - a).cross(c - a).normalize_or(Vec3::Y));
    }
    let n = out.points.len();
    out.set_attr("N", AttrData::Vec3(normals))?;
    out.set_attr("pscale", AttrData::Float(vec![1.0; n]))?;
    Ok(out)
}

fn check_attr_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("'{name}' is not a valid attribute name (letters, digits, _)"));
    }
    if n == "P" {
        return Err("P is the point position; move points with Transform instead".into());
    }
    Ok(n.to_string())
}

/// Sets a point attribute to a constant on every point.
pub fn attrib_create(g: &Geo, name: &str, vector: bool, value: Vec3) -> Result<Geo, String> {
    let name = check_attr_name(name)?;
    let mut out = g.clone();
    let n = out.points.len();
    let data = if vector { AttrData::Vec3(vec![value; n]) } else { AttrData::Float(vec![value.x; n]) };
    out.set_attr(&name, data)?;
    Ok(out)
}

/// Random values between min and max per point (deterministic for a seed).
pub fn attrib_randomize(g: &Geo, name: &str, vector: bool, min: Vec3, max: Vec3, seed: u32) -> Result<Geo, String> {
    let name = check_attr_name(name)?;
    let mut out = g.clone();
    let mut rng = Rng::new(seed as u64 ^ 0xA77);
    let n = out.points.len();
    let data = if vector {
        AttrData::Vec3((0..n).map(|_| Vec3::new(rng.f32(), rng.f32(), rng.f32()) * (max - min) + min).collect())
    } else {
        AttrData::Float((0..n).map(|_| min.x + rng.f32() * (max.x - min.x)).collect())
    };
    out.set_attr(&name, data)?;
    Ok(out)
}

/// Per-point variables for PointExpression.
struct PointCtx<'a> {
    g: &'a Geo,
    i: usize,
    frame: f32,
}

impl crate::expr::Ctx for PointCtx<'_> {
    fn var(&self, name: &str) -> Option<f32> {
        let p = self.g.points[self.i];
        Some(match name {
            "PT" => self.i as f32,
            "NPT" => self.g.points.len() as f32,
            "TX" => p.x,
            "TY" => p.y,
            "TZ" => p.z,
            "F" => self.frame,
            "T" => self.frame / crate::graph::FPS,
            _ => return None,
        })
    }

    fn attr(&self, name: &str, comp: Option<usize>) -> Option<f32> {
        if name == "P" {
            return Some(self.g.points[self.i][comp.unwrap_or(0)]);
        }
        let a = self.g.attrs.get(name)?;
        Some(match comp {
            Some(c) => a.vec3(self.i)[c],
            None => a.float(self.i),
        })
    }
}

/// Evaluates `expr` on every point and writes it to `target`: "P.y", "N.x", "pscale",
/// or a new float attribute.
pub fn point_expression(g: &Geo, target: &str, expr: &str, frame: f32) -> Result<Geo, String> {
    let ast = crate::expr::parse(expr)?;
    let (name, comp) = crate::graph::split_key(target.trim());
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("'{target}' is not a valid target (try P.y or pscale)"));
    }
    let mut vals = Vec::with_capacity(g.points.len());
    for i in 0..g.points.len() {
        let v = crate::expr::eval(&ast, &PointCtx { g, i, frame }).map_err(|e| format!("point {i}: {e}"))?;
        if !v.is_finite() {
            return Err(format!("point {i}: the expression gave {v}"));
        }
        vals.push(v);
    }
    let mut out = g.clone();
    if name == "P" {
        let c = comp.ok_or("for P pick a component: P.x, P.y or P.z")?;
        for (p, v) in out.points.iter_mut().zip(vals) {
            p[c] = v;
        }
        return Ok(out);
    }
    let n = out.points.len();
    match (out.attrs.get_mut(name), comp) {
        (Some(AttrData::Vec3(a)), Some(c)) => a.iter_mut().zip(vals).for_each(|(p, v)| p[c] = v),
        (Some(AttrData::Vec3(_)), None) => return Err(format!("{name} is a vector: pick a component like {name}.x")),
        (Some(AttrData::Float(a)), _) => *a = vals,
        (None, Some(c)) => {
            let mut a = vec![Vec3::ZERO; n];
            a.iter_mut().zip(vals).for_each(|(p, v)| p[c] = v);
            out.attrs.insert(name.to_string(), AttrData::Vec3(a));
        }
        (None, None) => {
            out.attrs.insert(name.to_string(), AttrData::Float(vals));
        }
    }
    Ok(out)
}

/// Point normals (area weighted) into the `N` attribute.
pub fn compute_normals(g: &Geo) -> Geo {
    let mut out = g.clone();
    let n = out.point_normals();
    out.attrs.insert("N".into(), AttrData::Vec3(n));
    out
}

/// One copy of `src` on every point of `targets`, scaled by the target's `pscale`
/// and, with `align`, turned so the copy's +Y follows the target's `N`.
pub fn copy_to_points(src: &Geo, targets: &Geo, scale: f32, jitter: f32, seed: u32, align: bool) -> Result<Geo, String> {
    if src.points.len().saturating_mul(targets.points.len()) > MAX_POINTS {
        return Err(format!("too many copies ({} points); lower the count", src.points.len() * targets.points.len()));
    }
    let mut rng = Rng::new(seed as u64);
    let pscale = targets.attrs.get("pscale");
    let normal = targets.attrs.get("N").filter(|_| align);
    let mut out = Geo::default();
    for (i, &t) in targets.points.iter().enumerate() {
        let s = scale * (1.0 + jitter * (rng.f32() * 2.0 - 1.0)) * pscale.map_or(1.0, |a| a.float(i));
        let rot = normal.map_or(Quat::IDENTITY, |n| Quat::from_rotation_arc(Vec3::Y, n.vec3(i).normalize_or(Vec3::Y)));
        let mut c = src.clone();
        c.transform(Mat4::from_scale_rotation_translation(Vec3::splat(s), rot, t));
        out.merge(&c);
    }
    Ok(out)
}

/// `copies` instances, each one transformed once more by the step transform.
pub fn copy_transform(src: &Geo, copies: u32, translate: Vec3, rotate: Vec3, scale: f32) -> Result<Geo, String> {
    if src.points.len().saturating_mul(copies as usize) > MAX_POINTS {
        return Err("too many copies; lower the count".into());
    }
    let step = srt(translate, rotate, Vec3::splat(scale));
    let mut cur = Mat4::IDENTITY;
    let mut out = Geo::default();
    for _ in 0..copies {
        let mut c = src.clone();
        c.transform(cur);
        out.merge(&c);
        cur = step * cur;
    }
    Ok(out)
}

pub fn mirror(g: &Geo, axis: u32, keep_original: bool) -> Geo {
    let mut s = Vec3::ONE;
    s[axis.min(2) as usize] = -1.0;
    let mut m = g.clone();
    m.transform(Mat4::from_scale(s));
    if keep_original {
        let mut out = g.clone();
        out.merge(&m);
        out
    } else {
        m
    }
}

pub fn random_colors(g: &mut Geo, seed: u32) {
    let mut rng = Rng::new(seed as u64 ^ 0xC0105);
    for p in &mut g.prims {
        p.color = [0.25 + 0.7 * rng.f32(), 0.25 + 0.7 * rng.f32(), 0.25 + 0.7 * rng.f32()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims::*;

    #[test]
    fn subdivided_box_stays_closed_and_shrinks() {
        let b = make_box(Vec3::splat(2.0), Vec3::ZERO, 1);
        let s1 = subdivide(&b);
        assert_eq!(s1.prims.len(), 24);
        assert!(s1.is_closed_manifold());
        let s2 = subdivide(&s1);
        assert_eq!(s2.prims.len(), 96);
        assert!(s2.is_closed_manifold());
        // Catmull-Clark pulls a cube towards a sphere-like blob: smaller volume
        // Catmull-Clark pulls a cube towards a round blob (~35% of the volume),
        // shrinking less with every level as it converges on the limit surface
        let s3 = subdivide(&s2);
        let (v0, v1, v2, v3) = (b.volume(), s1.volume(), s2.volume(), s3.volume());
        assert!(v0 > v1 && v1 > v2 && v2 > v3, "{v0} {v1} {v2} {v3}");
        assert!(v1 - v2 > v2 - v3, "converging");
        assert!(v3 / v0 > 0.3 && v3 / v0 < 0.4, "ratio {}", v3 / v0);
    }

    #[test]
    fn subdivided_grid_keeps_its_outline() {
        let g = make_grid(2.0, 2.0, Vec3::ZERO, 2, 2);
        let s = subdivide(&g);
        assert_eq!(s.prims.len(), 16);
        let (mn, mx) = s.bounds().unwrap();
        assert!((mn.x + 1.0).abs() < 1e-5 && (mx.x - 1.0).abs() < 1e-5);
    }

    #[test]
    fn extruding_a_quad_with_back_gives_a_closed_box() {
        let g = make_grid(1.0, 1.0, Vec3::ZERO, 1, 1);
        let e = poly_extrude(&g, 0.5, 0.0, true);
        assert!(e.is_closed_manifold());
        assert!((e.volume() - 0.5).abs() < 1e-5);
        // extruding every face of a box individually stays watertight
        let b = poly_extrude(&make_box(Vec3::ONE, Vec3::ZERO, 2), 0.1, 0.3, false);
        assert!(b.is_closed_manifold());
    }

    #[test]
    fn noise_is_bounded_and_deterministic() {
        for i in 0..200 {
            let p = Vec3::new(i as f32 * 0.37, i as f32 * 0.11, -(i as f32) * 0.23);
            let v = fbm(p, 3, 4);
            assert!((-1.0..=1.0).contains(&v));
            assert_eq!(v, fbm(p, 3, 4));
        }
    }

    #[test]
    fn twist_keeps_heights_and_radii() {
        let b = make_box(Vec3::new(1.0, 4.0, 1.0), Vec3::ZERO, 2);
        let t = twist(&b, 90.0);
        for (a, b) in b.points.iter().zip(&t.points) {
            assert!((a.y - b.y).abs() < 1e-6);
            let r = |p: &Vec3| (p.x * p.x + p.z * p.z).sqrt();
            assert!((r(a) - r(b)).abs() < 1e-5);
        }
        assert!(t.is_closed_manifold());
    }

    #[test]
    fn scatter_points_lie_on_the_surface() {
        let g = make_grid(2.0, 2.0, Vec3::ZERO, 3, 3);
        let s = scatter(&g, 500, 1).unwrap();
        assert_eq!(s.points.len(), 500);
        assert!(s.prims.is_empty());
        assert!(s.points.iter().all(|p| p.y.abs() < 1e-6 && p.x.abs() <= 1.0 + 1e-5 && p.z.abs() <= 1.0 + 1e-5));
        assert_eq!(s, scatter(&g, 500, 1).unwrap());
        assert!(scatter(&Geo::default(), 5, 1).is_err());
    }

    #[test]
    fn copies_multiply_points_and_prims() {
        let src = make_box(Vec3::ONE, Vec3::ZERO, 1);
        let pts = scatter(&make_grid(4.0, 4.0, Vec3::ZERO, 1, 1), 10, 2).unwrap();
        let c = copy_to_points(&src, &pts, 0.5, 0.0, 0, false);
        let c = c.unwrap();
        assert_eq!(c.points.len(), 8 * 10);
        assert_eq!(c.prims.len(), 6 * 10);
        assert!((c.volume() - 10.0 * 0.125).abs() < 1e-4);
        let t = copy_transform(&src, 5, Vec3::X * 2.0, Vec3::ZERO, 1.0).unwrap();
        assert_eq!(t.prims.len(), 30);
        assert!((t.bounds().unwrap().1.x - 8.5).abs() < 1e-5);
    }

    #[test]
    fn scatter_writes_normals_and_copies_use_pscale_and_n() {
        let g = make_grid(2.0, 2.0, Vec3::ZERO, 2, 2);
        let pts = scatter(&g, 10, 3).unwrap();
        assert!(pts.attrs_consistent());
        assert!((pts.attrs["N"].vec3(0) - Vec3::Y).length() < 1e-5);
        // double every pscale: each unit-box copy gets 8x the volume
        let pts2 = attrib_create(&pts, "pscale", false, Vec3::splat(2.0)).unwrap();
        let unit = make_box(Vec3::ONE, Vec3::ZERO, 1);
        let c = copy_to_points(&unit, &pts2, 1.0, 0.0, 0, true).unwrap();
        assert!((c.volume() - 10.0 * 8.0).abs() < 1e-3);
        // a tall box copied onto a point whose N is +X lies along X
        let mut one = Geo::default();
        one.add_point(Vec3::ZERO);
        one.set_attr("N", AttrData::Vec3(vec![Vec3::X])).unwrap();
        let tall = make_box(Vec3::new(0.2, 2.0, 0.2), Vec3::new(0.0, 1.0, 0.0), 1);
        let (mn, mx) = copy_to_points(&tall, &one, 1.0, 0.0, 0, true).unwrap().bounds().unwrap();
        assert!((mx.x - 2.0).abs() < 1e-4 && mn.x.abs() < 1e-4 && (mx.y - mn.y - 0.2).abs() < 1e-4);
        // without align it stays upright
        let (_, mx) = copy_to_points(&tall, &one, 1.0, 0.0, 0, false).unwrap().bounds().unwrap();
        assert!((mx.y - 2.0).abs() < 1e-4);
    }

    #[test]
    fn attribute_nodes() {
        let b = make_box(Vec3::ONE, Vec3::ZERO, 2);
        let r = attrib_randomize(&b, "pscale", false, Vec3::splat(0.5), Vec3::splat(1.5), 9).unwrap();
        let AttrData::Float(v) = &r.attrs["pscale"] else { panic!() };
        assert!(v.iter().all(|x| (0.5..=1.5).contains(x)));
        assert!(v.iter().any(|x| (x - v[0]).abs() > 1e-3), "values vary");
        assert_eq!(r, attrib_randomize(&b, "pscale", false, Vec3::splat(0.5), Vec3::splat(1.5), 9).unwrap());
        let c = attrib_create(&b, "up", true, Vec3::Y).unwrap();
        assert!(c.attrs["up"].is_vector());
        assert!(attrib_create(&b, "P", false, Vec3::ZERO).is_err());
        assert!(attrib_create(&b, "my attr", false, Vec3::ZERO).is_err());
        let n = compute_normals(&b);
        assert!(n.attrs_consistent() && n.attrs["N"].vec3(0).length() > 0.99);
        // topology-changing ops start without attributes, and stay consistent
        assert!(subdivide(&n).attrs.is_empty());
        assert!(poly_extrude(&n, 0.1, 0.0, false).attrs_consistent());
    }

    #[test]
    fn point_expressions() {
        let g = make_grid(2.0, 2.0, Vec3::ZERO, 4, 4);
        // a wave: y = sin(x * 3) * 0.5
        let w = point_expression(&g, "P.y", "sin($TX * 3) * 0.5", 1.0).unwrap();
        for p in &w.points {
            assert!((p.y - (p.x * 3.0).sin() * 0.5).abs() < 1e-5);
        }
        // a new attribute from the point number, then read back with @
        let a = point_expression(&g, "pscale", "$PT / $NPT", 1.0).unwrap();
        assert_eq!(a.attrs["pscale"].float(5), 5.0 / 25.0);
        let b = point_expression(&a, "pscale", "@pscale * 2 + $F", 3.0).unwrap();
        assert!((b.attrs["pscale"].float(5) - (0.4 + 3.0)).abs() < 1e-6);
        let v = point_expression(&g, "up.y", "1", 1.0).unwrap();
        assert!(v.attrs["up"].is_vector() && v.attrs["up"].vec3(0) == Vec3::Y);
        assert!(point_expression(&g, "P", "1", 1.0).unwrap_err().contains("component"));
        assert!(point_expression(&g, "P.y", "@nope", 1.0).unwrap_err().contains("@nope"));
        assert!(point_expression(&g, "P.y", "1 +", 1.0).is_err());
    }

    #[test]
    fn mirror_keeps_volume_positive() {
        let b = make_box(Vec3::ONE, Vec3::new(2.0, 0.0, 0.0), 1);
        let m = mirror(&b, 0, true);
        assert_eq!(m.prims.len(), 12);
        assert!((m.volume() - 2.0).abs() < 1e-5);
    }
}
