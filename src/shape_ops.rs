//! Shape-building operators: PolyBevel, Sweep, Revolve and the Curve generator.

use crate::geo::{Geo, Prim};
use glam::{Quat, Vec3};
use std::collections::HashMap;

// ------------------------------------------------------------------------------------
// Curve
// ------------------------------------------------------------------------------------

/// A Catmull-Rom curve through control points, `smooth` samples per segment. A closed
/// curve is a polyline that ends on its first point.
pub fn make_curve(points: &[[f32; 3]], closed: bool, smooth: u32) -> Result<Geo, String> {
    if points.len() < 2 {
        return Err("a curve needs at least 2 points".into());
    }
    let p: Vec<Vec3> = points.iter().map(|a| Vec3::from_array(*a)).collect();
    let n = p.len();
    let seg = smooth.clamp(1, 64) as usize;
    let at = |i: isize| -> Vec3 {
        if closed {
            p[i.rem_euclid(n as isize) as usize]
        } else {
            p[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let segments = if closed { n } else { n - 1 };
    let mut g = Geo::default();
    let mut verts = vec![];
    for s in 0..segments {
        let (p0, p1, p2, p3) = (at(s as isize - 1), at(s as isize), at(s as isize + 1), at(s as isize + 2));
        for k in 0..seg {
            let t = k as f32 / seg as f32;
            let (t2, t3) = (t * t, t * t * t);
            let q = 0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
            verts.push(g.add_point(q));
        }
    }
    if closed {
        verts.push(verts[0]);
    } else {
        verts.push(g.add_point(p[n - 1]));
    }
    g.add_polyline(verts);
    Ok(g)
}

// ------------------------------------------------------------------------------------
// PolyBevel
// ------------------------------------------------------------------------------------

/// Bevels every edge of a closed mesh: faces are inset, each edge becomes a strip
/// (flat with 1 segment, rounded with more) and each corner a patch.
pub fn poly_bevel(g: &Geo, distance: f32, segments: u32) -> Result<Geo, String> {
    if !g.is_closed_manifold() {
        return Err("PolyBevel needs a closed, consistently oriented mesh (try Fuse or Reverse first)".into());
    }
    if distance <= 0.0 {
        return Ok(g.clone());
    }
    let segs = segments.clamp(1, 12) as usize;
    let polys: Vec<&Prim> = g.prims.iter().collect();
    let pt = |i: u32| g.points[i as usize];
    // the bevel can't be wider than about half the shortest edge
    let min_edge = polys
        .iter()
        .flat_map(|p| (0..p.verts.len()).map(move |i| (p.verts[i], p.verts[(i + 1) % p.verts.len()])))
        .map(|(a, b)| pt(a).distance(pt(b)))
        .fold(f32::MAX, f32::min);
    let d = distance.min(min_edge * 0.45);
    let face_n: Vec<Vec3> = polys.iter().map(|p| g.poly_normal(p)).collect();

    let mut out = Geo::default();
    let mut inset: HashMap<(usize, u32), u32> = HashMap::new();
    for (fi, p) in polys.iter().enumerate() {
        let k = p.verts.len();
        let mut ring = vec![];
        for i in 0..k {
            let v = p.verts[i];
            let (prev, next) = (p.verts[(i + k - 1) % k], p.verts[(i + 1) % k]);
            let u1 = (pt(prev) - pt(v)).normalize_or_zero();
            let u2 = (pt(next) - pt(v)).normalize_or_zero();
            let half = u1.dot(u2).clamp(-1.0, 1.0).acos() * 0.5;
            let bis = (u1 + u2).normalize_or(g.centroid(p) - pt(v)).normalize_or_zero();
            let q = out.add_point(pt(v) + bis * d / half.sin().max(0.05));
            inset.insert((fi, v), q);
            ring.push(q);
        }
        out.prims.push(Prim { verts: ring, closed: true, color: p.color });
    }

    // which face owns each directed edge
    let mut owner: HashMap<(u32, u32), usize> = HashMap::new();
    for (fi, p) in polys.iter().enumerate() {
        let k = p.verts.len();
        for i in 0..k {
            owner.insert((p.verts[i], p.verts[(i + 1) % k]), fi);
        }
    }
    let orient = |out: &mut Geo, mut verts: Vec<u32>, outward: Vec3, color: [f32; 3]| {
        let prim = Prim { verts: verts.clone(), closed: true, color };
        if out.newell(&prim).dot(outward) < 0.0 {
            verts.reverse();
        }
        out.prims.push(Prim { verts, closed: true, color });
    };
    let bez = |a: Vec3, c: Vec3, b: Vec3, t: f32| a * (1.0 - t) * (1.0 - t) + c * 2.0 * (1.0 - t) * t + b * t * t;
    // corner chains: vertex -> (from face, to face, points from one inset corner to the other)
    let mut chains: HashMap<u32, Vec<(usize, usize, Vec<u32>)>> = HashMap::new();
    for (&(a, b), &f) in &owner {
        if a > b {
            continue; // each undirected edge once
        }
        let gf = owner[&(b, a)];
        let (fa, fb, ga, gb) = (inset[&(f, a)], inset[&(f, b)], inset[&(gf, a)], inset[&(gf, b)]);
        let profile = |out: &mut Geo, from: u32, corner: u32, to: u32| -> Vec<u32> {
            let mut v = vec![from];
            for s in 1..segs {
                let t = s as f32 / segs as f32;
                v.push(out.add_point(bez(out.points[from as usize], pt(corner), out.points[to as usize], t)));
            }
            v.push(to);
            v
        };
        let ra = profile(&mut out, fa, a, ga);
        let rb = profile(&mut out, fb, b, gb);
        let outward = face_n[f] + face_n[gf];
        let color = polys[f].color;
        for s in 0..segs {
            orient(&mut out, vec![rb[s], ra[s], ra[s + 1], rb[s + 1]], outward, color);
        }
        chains.entry(a).or_default().push((f, gf, ra));
        chains.entry(b).or_default().push((f, gf, rb));
    }
    // corners: walk the chains around each vertex into one ring
    for (v, list) in chains {
        let mut ring: Vec<u32> = vec![];
        let mut used = vec![false; list.len()];
        let (f0, mut cur, first) = (list[0].0, list[0].1, &list[0].2);
        ring.extend(first.iter().copied());
        used[0] = true;
        let mut guard = 0;
        while cur != f0 && guard < 64 {
            guard += 1;
            // the next chain starts or ends at face `cur`
            let Some(j) = (0..list.len()).find(|&j| !used[j] && (list[j].0 == cur || list[j].1 == cur)) else { break };
            used[j] = true;
            let (a, b, ch) = &list[j];
            if *a == cur {
                ring.extend(ch.iter().skip(1).copied());
                cur = *b;
            } else {
                ring.extend(ch.iter().rev().skip(1).copied());
                cur = *a;
            }
        }
        if ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() >= 3 {
            let nrm: Vec3 = list.iter().map(|(a, b, _)| face_n[*a] + face_n[*b]).sum();
            let color = polys[list[0].0].color;
            let _ = v;
            orient(&mut out, ring, nrm, color);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------
// Sweep
// ------------------------------------------------------------------------------------

/// The first primitive with at least 2 vertices: (points, is it a loop?).
fn first_curve(g: &Geo) -> Option<(Vec<Vec3>, bool)> {
    let p = g.prims.iter().find(|p| p.verts.len() >= 2)?;
    let mut idx: Vec<u32> = p.verts.clone();
    let mut looped = p.closed;
    if idx.len() > 2 && idx.first() == idx.last() {
        idx.pop();
        looped = true;
    }
    Some((idx.iter().map(|&i| g.points[i as usize]).collect(), looped))
}

/// Sweeps a profile (input, or a circle) along a path. The profile's XZ plane is
/// placed across the path, Y along it.
pub fn sweep(path: &Geo, profile: Option<&Geo>, radius: f32, divisions: u32, twist_deg: f32, end_scale: f32, caps: bool) -> Result<Geo, String> {
    let (pts, path_loop) = first_curve(path).ok_or("Sweep needs a path curve in input 1 (a Line, Curve or Circle)")?;
    if pts.len() < 2 {
        return Err("the path needs at least 2 points".into());
    }
    let (shape, shape_closed): (Vec<Vec3>, bool) = match profile.and_then(first_curve) {
        Some(s) => s,
        None => {
            let n = divisions.clamp(3, 256);
            ((0..n).map(|j| {
                let a = std::f32::consts::TAU * j as f32 / n as f32;
                Vec3::new(radius * a.cos(), 0.0, radius * a.sin())
            })
            .collect(), true)
        }
    };
    let n = pts.len();
    let tangent = |i: usize| -> Vec3 {
        let (a, b) = if path_loop {
            (pts[(i + n - 1) % n], pts[(i + 1) % n])
        } else {
            (pts[i.saturating_sub(1)], pts[(i + 1).min(n - 1)])
        };
        (b - a).normalize_or(Vec3::Y)
    };
    // rotation-minimising frames (parallel transport)
    let t0 = tangent(0);
    let helper = if t0.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
    let mut normal = t0.cross(helper).normalize();
    let mut g = Geo::default();
    let mut rings: Vec<Vec<u32>> = vec![];
    let mut prev_t = t0;
    let total = (n - 1).max(1) as f32;
    for i in 0..n {
        let t = tangent(i);
        normal = (Quat::from_rotation_arc(prev_t, t) * normal).normalize();
        prev_t = t;
        let bin = t.cross(normal).normalize();
        let f = i as f32 / total;
        let s = 1.0 + (end_scale - 1.0) * f;
        let (sn, cs) = (twist_deg.to_radians() * f).sin_cos();
        rings.push(
            shape
                .iter()
                .map(|q| {
                    let (x, z) = (q.x * cs - q.z * sn, q.x * sn + q.z * cs);
                    g.add_point(pts[i] + (normal * x + bin * z) * s + t * q.y)
                })
                .collect(),
        );
    }
    let m = shape.len();
    let seg_count = if shape_closed { m } else { m - 1 };
    let ring_pairs = if path_loop { n } else { n - 1 };
    for i in 0..ring_pairs {
        let (r0, r1) = (&rings[i], &rings[(i + 1) % n]);
        for j in 0..seg_count {
            let k = (j + 1) % m;
            g.add_poly(vec![r0[j], r0[k], r1[k], r1[j]]);
        }
    }
    if caps && shape_closed && !path_loop && m >= 3 {
        // the start cap runs against the side quads' first ring
        g.add_poly(rings[0].iter().rev().copied().collect());
        g.add_poly(rings[n - 1].clone());
    }
    // face outwards: away from the path for the sides, along -T / +T for the caps
    let side_count = ring_pairs * seg_count;
    for (pi, p) in g.prims.clone().iter().enumerate() {
        let nrm = g.newell(p);
        let c = g.centroid(p);
        let want = if pi < side_count {
            let i = pi / seg_count;
            c - (pts[i] + pts[(i + 1) % n]) * 0.5
        } else if pi == side_count {
            -tangent(0)
        } else {
            tangent(n - 1)
        };
        if nrm.dot(want) < 0.0 {
            g.prims[pi].verts.reverse();
        }
    }
    Ok(g)
}

// ------------------------------------------------------------------------------------
// Revolve
// ------------------------------------------------------------------------------------

/// Spins a profile curve around the X, Y or Z axis (through the origin).
pub fn revolve(profile: &Geo, axis: u32, angle_deg: f32, divisions: u32, caps: bool) -> Result<Geo, String> {
    let (shape, shape_closed) = first_curve(profile).ok_or("Revolve needs a profile curve (a Line, Curve or polygon)")?;
    let ax = [Vec3::X, Vec3::Y, Vec3::Z][axis.min(2) as usize];
    let full = angle_deg.abs() >= 359.999;
    let steps = divisions.clamp(3, 512) as usize;
    let ring_count = if full { steps } else { steps + 1 };
    let mut g = Geo::default();
    let rings: Vec<Vec<u32>> = (0..ring_count)
        .map(|k| {
            let q = Quat::from_axis_angle(ax, angle_deg.to_radians() * k as f32 / steps as f32);
            shape.iter().map(|p| g.add_point(q * *p)).collect()
        })
        .collect();
    let m = shape.len();
    let seg_count = if shape_closed { m } else { m - 1 };
    for k in 0..steps {
        let (r0, r1) = (&rings[k], &rings[(k + 1) % ring_count]);
        for j in 0..seg_count {
            let i = (j + 1) % m;
            g.add_poly(vec![r0[j], r0[i], r1[i], r1[j]]);
        }
    }
    if caps && !full && shape_closed && m >= 3 {
        g.add_poly(rings[0].iter().rev().copied().collect());
        g.add_poly(rings[ring_count - 1].clone());
    }
    // points on the axis collapse into poles
    let diag = g.bounds().map(|(a, b)| (b - a).length()).unwrap_or(1.0);
    g.fuse(diag * 1e-5);
    // outward: a closed result should have positive volume
    if g.is_closed_manifold() && g.volume() < 0.0 {
        g.reverse();
    } else if !g.is_closed_manifold() {
        // open surfaces: face away from the axis
        for i in 0..g.prims.len() {
            let c = g.centroid(&g.prims[i]);
            let away = c - ax * c.dot(ax);
            if g.newell(&g.prims[i]).dot(away) < 0.0 {
                g.prims[i].verts.reverse();
            }
        }
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims::{make_box, make_line};
    use std::f32::consts::PI;

    #[test]
    fn curves_pass_through_their_points() {
        let pts = [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]];
        let g = make_curve(&pts, false, 8).unwrap();
        assert_eq!(g.points.len(), 2 * 8 + 1);
        assert!(g.points.iter().any(|p| (*p - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5));
        assert_eq!(*g.points.last().unwrap(), Vec3::new(2.0, 0.0, 0.0));
        let c = make_curve(&pts, true, 4).unwrap();
        let v = &c.prims[0].verts;
        assert_eq!(v.first(), v.last(), "a closed curve ends where it starts");
        assert!(make_curve(&pts[..1], false, 4).is_err());
    }

    #[test]
    fn bevelled_cube_is_closed_and_slightly_smaller() {
        let cube = make_box(Vec3::splat(2.0), Vec3::ZERO, 1);
        let chamfer = poly_bevel(&cube, 0.2, 1).unwrap();
        assert!(chamfer.is_closed_manifold());
        assert_eq!(chamfer.prims.len(), 6 + 12 + 8, "faces, edge strips, corner triangles");
        let v = chamfer.volume();
        assert!(v > 7.3 && v < 7.95, "{v}");
        let round = poly_bevel(&cube, 0.2, 4).unwrap();
        assert!(round.is_closed_manifold());
        assert!(round.volume() > v && round.volume() < 8.0, "rounding keeps more than a chamfer");
        assert!(poly_bevel(&crate::prims::make_grid(1.0, 1.0, Vec3::ZERO, 1, 1), 0.1, 1).is_err());
    }

    #[test]
    fn sweeping_a_circle_makes_a_capped_tube() {
        let path = make_line(Vec3::ZERO, Vec3::Y, 2.0, 5);
        let t = sweep(&path, None, 0.1, 32, 0.0, 1.0, true).unwrap();
        assert!(t.is_closed_manifold());
        let ideal = PI * 0.01 * 2.0;
        assert!((t.volume() - ideal).abs() / ideal < 0.02, "{}", t.volume());
        // tapering to nothing halves... a cone has a third of the cylinder's volume
        let cone = sweep(&path, None, 0.1, 32, 0.0, 0.0, true).unwrap();
        assert!((cone.volume() / t.volume() - 1.0 / 3.0).abs() < 0.05, "{}", cone.volume() / t.volume());
        // a bent path keeps every ring the same size (no pinching at the bend)
        let bent = make_curve(&[[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]], false, 8).unwrap();
        let s = sweep(&bent, None, 0.05, 16, 90.0, 1.0, true).unwrap();
        assert!(s.is_closed_manifold() && s.volume() > 0.0);
        // a looped path makes a closed ring without caps
        let ring = crate::prims::make_circle(1.0, 24, Vec3::ZERO);
        let torus = sweep(&ring, None, 0.2, 12, 0.0, 1.0, true).unwrap();
        assert!(torus.is_closed_manifold());
        assert!(sweep(&Geo::default(), None, 0.1, 8, 0.0, 1.0, true).is_err());
    }

    #[test]
    fn revolving_a_profile() {
        // a square outline from the axis out and back: a cylinder of radius 1, height 1
        let mut prof = Geo::default();
        let v = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[x, y]| prof.add_point(Vec3::new(x, y, 0.0)));
        prof.add_polyline(v.to_vec());
        let cyl = revolve(&prof, 1, 360.0, 64, false).unwrap();
        assert!(cyl.is_closed_manifold(), "the profile's axis points weld into poles");
        assert!((cyl.volume() - PI).abs() / PI < 0.01, "{}", cyl.volume());
        // half a turn of a closed profile with caps is a closed half ring
        let sq = crate::prims::make_circle(0.2, 12, Vec3::new(1.0, 0.0, 0.0));
        let mut sq = sq;
        for p in &mut sq.points {
            *p = Vec3::new(p.x, p.z, 0.0); // stand it in the XY plane
        }
        let half = revolve(&sq, 1, 180.0, 24, true).unwrap();
        assert!(half.is_closed_manifold() && half.volume() > 0.0);
    }
}
