//! Primitive generators (the "Generate" nodes). All closed shapes come out
//! watertight and with outward-facing polygons.

use crate::geo::Geo;
use glam::Vec3;
use std::f32::consts::{PI, TAU};

/// Adds a `nu` x `nv` grid of quads spanning `origin + s*u + t*v` (s,t in 0..1).
/// The quads face along `u x v`.
fn grid_patch(g: &mut Geo, origin: Vec3, u: Vec3, v: Vec3, nu: u32, nv: u32) {
    let base = g.points.len() as u32;
    for i in 0..=nu {
        for j in 0..=nv {
            g.add_point(origin + u * (i as f32 / nu as f32) + v * (j as f32 / nv as f32));
        }
    }
    let idx = |i: u32, j: u32| base + i * (nv + 1) + j;
    for i in 0..nu {
        for j in 0..nv {
            g.add_poly(vec![idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1)]);
        }
    }
}

pub fn make_box(size: Vec3, center: Vec3, divisions: u32) -> Geo {
    let size = size.abs().max(Vec3::splat(1e-4));
    let div = divisions.clamp(1, 64);
    let h = size * 0.5;
    let mut g = Geo::default();
    // (outward normal, u, v) with u x v == normal
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    for (n, u, v) in faces {
        let origin = center + n * h - u * h - v * h;
        grid_patch(&mut g, origin, u * size, v * size, div, div);
    }
    g.fuse(size.min_element() * 1e-4);
    g
}

/// A flat grid in the XZ plane facing +Y.
pub fn make_grid(size_x: f32, size_z: f32, center: Vec3, rows: u32, cols: u32) -> Geo {
    let rows = rows.clamp(1, 1024);
    let cols = cols.clamp(1, 1024);
    let mut g = Geo::default();
    let origin = center - Vec3::new(size_x * 0.5, 0.0, size_z * 0.5);
    grid_patch(&mut g, origin, Vec3::Z * size_z, Vec3::X * size_x, rows, cols);
    g
}

pub fn make_sphere(radius: f32, center: Vec3, rows: u32, cols: u32) -> Geo {
    let rows = rows.clamp(2, 512);
    let cols = cols.clamp(3, 1024);
    let mut g = Geo::default();
    let top = g.add_point(center + Vec3::Y * radius);
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for k in 1..rows {
        let phi = PI * k as f32 / rows as f32;
        let (s, y) = (radius * phi.sin(), radius * phi.cos());
        rings.push(
            (0..cols)
                .map(|j| {
                    let t = TAU * j as f32 / cols as f32;
                    g.add_point(center + Vec3::new(s * t.cos(), y, s * t.sin()))
                })
                .collect(),
        );
    }
    let bottom = g.add_point(center - Vec3::Y * radius);
    let c = cols as usize;
    for j in 0..c {
        g.add_poly(vec![top, rings[0][(j + 1) % c], rings[0][j]]);
    }
    for k in 0..rings.len() - 1 {
        for j in 0..c {
            let (a, b) = (&rings[k], &rings[k + 1]);
            g.add_poly(vec![a[j], a[(j + 1) % c], b[(j + 1) % c], b[j]]);
        }
    }
    let last = rings.last().unwrap();
    for j in 0..c {
        g.add_poly(vec![bottom, last[j], last[(j + 1) % c]]);
    }
    g.orient_outward(|_| center);
    g
}

/// A tube / cylinder / cone along Y. With `caps` it is a closed solid.
pub fn make_tube(r_bottom: f32, r_top: f32, height: f32, center: Vec3, cols: u32, rows: u32, caps: bool) -> Geo {
    let cols = cols.clamp(3, 1024) as usize;
    let rows = rows.clamp(1, 512);
    let mut g = Geo::default();
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for k in 0..=rows {
        let t = k as f32 / rows as f32;
        let y = -height * 0.5 + height * t;
        let r = r_bottom + (r_top - r_bottom) * t;
        rings.push(
            (0..cols)
                .map(|j| {
                    let a = TAU * j as f32 / cols as f32;
                    g.add_point(center + Vec3::new(r * a.cos(), y, r * a.sin()))
                })
                .collect(),
        );
    }
    for k in 0..rows as usize {
        for j in 0..cols {
            let (a, b) = (&rings[k], &rings[k + 1]);
            g.add_poly(vec![a[j], a[(j + 1) % cols], b[(j + 1) % cols], b[j]]);
        }
    }
    if caps {
        g.add_poly(rings[0].clone());
        g.add_poly(rings[rows as usize].clone());
    }
    // the axis point at the polygon's height is "inside" for both sides and caps
    g.orient_outward(|c| {
        let mut inner = center;
        inner.y = c.y;
        if (c.x - center.x).abs() < 1e-5 && (c.z - center.z).abs() < 1e-5 {
            center // cap centroid: compare against the middle of the tube
        } else {
            inner
        }
    });
    // cones: collapse the zero-radius ring into an apex
    g.fuse(1e-6);
    g
}

pub fn make_torus(r_major: f32, r_minor: f32, center: Vec3, rows: u32, cols: u32) -> Geo {
    let rows = rows.clamp(3, 512) as usize; // around the tube
    let cols = cols.clamp(3, 1024) as usize; // around the ring
    let mut g = Geo::default();
    for i in 0..cols {
        let th = TAU * i as f32 / cols as f32;
        for j in 0..rows {
            let ph = TAU * j as f32 / rows as f32;
            let rr = r_major + r_minor * ph.cos();
            g.add_point(center + Vec3::new(rr * th.cos(), r_minor * ph.sin(), rr * th.sin()));
        }
    }
    let idx = |i: usize, j: usize| ((i % cols) * rows + (j % rows)) as u32;
    for i in 0..cols {
        for j in 0..rows {
            g.add_poly(vec![idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1)]);
        }
    }
    g.orient_outward(|c| {
        let d = Vec3::new(c.x - center.x, 0.0, c.z - center.z).normalize_or(Vec3::X);
        center + d * r_major
    });
    g
}

/// A filled circle (n-gon) in the XZ plane facing +Y.
pub fn make_circle(radius: f32, divisions: u32, center: Vec3) -> Geo {
    let n = divisions.clamp(3, 1024);
    let mut g = Geo::default();
    let verts = (0..n)
        .map(|j| {
            let a = TAU * j as f32 / n as f32;
            g.add_point(center + Vec3::new(radius * a.cos(), 0.0, radius * a.sin()))
        })
        .collect();
    g.add_poly(verts);
    if g.poly_normal(&g.prims[0]).y < 0.0 {
        g.reverse();
    }
    g
}

pub fn make_line(origin: Vec3, direction: Vec3, length: f32, points: u32) -> Geo {
    let n = points.clamp(2, 100_000);
    let d = direction.normalize_or(Vec3::Y);
    let mut g = Geo::default();
    let verts = (0..n).map(|i| g.add_point(origin + d * (length * i as f32 / (n - 1) as f32))).collect();
    g.add_polyline(verts);
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_is_closed_with_exact_volume() {
        for div in [1, 3] {
            let g = make_box(Vec3::new(2.0, 3.0, 4.0), Vec3::new(1.0, 0.0, 0.0), div);
            assert!(g.is_closed_manifold(), "div {div}");
            assert_eq!(g.prims.len() as u32, 6 * div * div);
            assert!((g.volume() - 24.0).abs() < 1e-3);
            let (mn, mx) = g.bounds().unwrap();
            assert!((mn - Vec3::new(0.0, -1.5, -2.0)).length() < 1e-5);
            assert!((mx - Vec3::new(2.0, 1.5, 2.0)).length() < 1e-5);
        }
    }

    #[test]
    fn sphere_is_closed_and_near_analytic_volume() {
        let g = make_sphere(1.0, Vec3::ZERO, 32, 64);
        assert!(g.is_closed_manifold());
        let v = 4.0 / 3.0 * PI;
        assert!((g.volume() - v).abs() / v < 0.02, "volume {}", g.volume());
    }

    #[test]
    fn tube_and_cone_are_closed() {
        let t = make_tube(1.0, 1.0, 2.0, Vec3::ZERO, 48, 2, true);
        assert!(t.is_closed_manifold());
        let v = PI * 2.0;
        assert!((t.volume() - v).abs() / v < 0.01);
        let cone = make_tube(1.0, 0.0, 1.0, Vec3::ZERO, 32, 1, true);
        assert!(cone.is_closed_manifold());
        assert!(cone.volume() > 0.0);
        assert!(!make_tube(1.0, 1.0, 1.0, Vec3::ZERO, 8, 1, false).is_closed_manifold());
    }

    #[test]
    fn torus_is_closed_with_positive_volume() {
        let g = make_torus(1.0, 0.25, Vec3::ZERO, 24, 48);
        assert!(g.is_closed_manifold());
        let v = 2.0 * PI * PI * 1.0 * 0.25 * 0.25;
        assert!((g.volume() - v).abs() / v < 0.03, "volume {}", g.volume());
    }

    #[test]
    fn grid_and_circle_face_up() {
        let g = make_grid(2.0, 4.0, Vec3::ZERO, 2, 3);
        assert_eq!(g.prims.len(), 6);
        assert!(g.prims.iter().all(|p| g.poly_normal(p).y > 0.99));
        assert!((g.area() - 8.0).abs() < 1e-5);
        let c = make_circle(1.0, 12, Vec3::ZERO);
        assert!(c.poly_normal(&c.prims[0]).y > 0.99);
    }

    #[test]
    fn line_is_an_open_polyline() {
        let g = make_line(Vec3::ZERO, Vec3::X, 2.0, 5);
        assert_eq!(g.points.len(), 5);
        assert!(!g.prims[0].closed);
        assert!((g.points[4] - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-6);
    }
}
