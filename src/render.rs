//! Viewport rendering: CPU-side mesh building (testable) plus an OpenGL (glow)
//! renderer that runs inside an egui paint callback.

use crate::geo::Geo;
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static NEXT_MESH_ID: AtomicU64 = AtomicU64::new(1);

/// GPU-ready buffers for one piece of geometry.
pub struct RenderMesh {
    pub id: u64,
    /// pos(3) normal(3) color(3) per vertex, 3 vertices per triangle
    pub tris: Vec<f32>,
    /// pos(3) per vertex, 2 vertices per segment
    pub lines: Vec<f32>,
    /// pos(3) per point
    pub points: Vec<f32>,
}

/// Faces meeting at more than this angle get a hard edge.
const CUSP_COS: f32 = 0.5; // 60 degrees

impl RenderMesh {
    pub fn from_geo(g: &Geo) -> Self {
        let face_n: Vec<Vec3> = g.prims.iter().map(|p| if p.closed { g.poly_normal(p) } else { Vec3::ZERO }).collect();
        let mut point_faces: Vec<Vec<u32>> = vec![Vec::new(); g.points.len()];
        for (pi, p) in g.prims.iter().enumerate() {
            if p.closed && p.verts.len() >= 3 {
                for &v in &p.verts {
                    point_faces[v as usize].push(pi as u32);
                }
            }
        }
        let mut tris = Vec::new();
        let mut lines = Vec::new();
        let mut edges: HashSet<(u32, u32)> = HashSet::new();
        for (pi, p) in g.prims.iter().enumerate() {
            let k = p.verts.len();
            let seg_count = if p.closed { k } else { k.saturating_sub(1) };
            for i in 0..seg_count {
                let (a, b) = (p.verts[i], p.verts[(i + 1) % k]);
                if edges.insert((a.min(b), a.max(b))) {
                    for v in [a, b] {
                        lines.extend_from_slice(&g.points[v as usize].to_array());
                    }
                }
            }
            if !p.closed || k < 3 {
                continue;
            }
            let fnrm = face_n[pi];
            // smooth normal per corner, but only across gentle angles
            let corner_n: Vec<Vec3> = p
                .verts
                .iter()
                .map(|&v| {
                    let s: Vec3 = point_faces[v as usize]
                        .iter()
                        .map(|&f| face_n[f as usize])
                        .filter(|n| n.dot(fnrm) > CUSP_COS)
                        .sum();
                    s.normalize_or(fnrm)
                })
                .collect();
            for i in 1..k - 1 {
                for c in [0, i, i + 1] {
                    tris.extend_from_slice(&g.points[p.verts[c] as usize].to_array());
                    tris.extend_from_slice(&corner_n[c].to_array());
                    tris.extend_from_slice(&p.color);
                }
            }
        }
        let points = g.points.iter().flat_map(|p| p.to_array()).collect();
        RenderMesh { id: NEXT_MESH_ID.fetch_add(1, Ordering::Relaxed), tris, lines, points }
    }

    #[allow(dead_code)] // used by tests and the scripting / copilot layer
    pub fn tri_count(&self) -> usize {
        self.tris.len() / 27
    }
}

pub struct FrameData {
    pub vp: Mat4,
    pub eye: Vec3,
    pub mesh: Option<Arc<RenderMesh>>,
    pub show_wire: bool,
    pub show_points: bool,
    pub show_grid: bool,
    pub grid_half: f32,
}

struct Buf {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    count: i32,
}

struct GpuMesh {
    id: u64,
    tris: Buf,
    lines: Buf,
    points: Buf,
}

pub struct Renderer {
    mesh_prog: glow::Program,
    flat_prog: glow::Program,
    grid_prog: glow::Program,
    grid_vao: glow::VertexArray,
    _grid_vbo: glow::Buffer,
    gpu: Option<GpuMesh>,
}

const MESH_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec3 a_color;
uniform mat4 u_vp;
out vec3 v_normal;
out vec3 v_color;
out vec3 v_world;
void main() {
    v_world = a_pos;
    v_normal = a_normal;
    v_color = a_color;
    gl_Position = u_vp * vec4(a_pos, 1.0);
}
"#;

const MESH_FS: &str = r#"#version 330 core
in vec3 v_normal;
in vec3 v_color;
in vec3 v_world;
uniform vec3 u_eye;
out vec4 frag;
void main() {
    vec3 V = normalize(u_eye - v_world);
    vec3 n = normalize(v_normal);
    bool back = dot(n, V) < 0.0;
    if (back) n = -n;
    vec3 L = normalize(vec3(0.45, 0.85, 0.35));
    float diff = max(dot(n, L), 0.0);
    float headlight = max(dot(n, V), 0.0);
    float light = 0.22 + 0.55 * diff + 0.30 * headlight;
    vec3 H = normalize(L + V);
    float spec = pow(max(dot(n, H), 0.0), 48.0) * 0.20;
    vec3 c = v_color * light + vec3(spec);
    // back faces show through slightly blue, like Houdini's default
    if (back) c = mix(c, vec3(0.25, 0.35, 0.65), 0.45);
    frag = vec4(c, 1.0);
}
"#;

const FLAT_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
uniform mat4 u_vp;
uniform float u_psize;
void main() {
    gl_Position = u_vp * vec4(a_pos, 1.0);
    gl_PointSize = u_psize;
}
"#;

const FLAT_FS: &str = r#"#version 330 core
uniform vec4 u_color;
out vec4 frag;
void main() { frag = u_color; }
"#;

const GRID_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 a_pos;
uniform mat4 u_vp;
uniform float u_half;
out vec2 v_xz;
void main() {
    v_xz = a_pos * u_half;
    gl_Position = u_vp * vec4(v_xz.x, 0.0, v_xz.y, 1.0);
}
"#;

const GRID_FS: &str = r#"#version 330 core
in vec2 v_xz;
uniform float u_half;
out vec4 frag;
float grid(vec2 c, float s, float w) {
    vec2 q = c / s;
    vec2 fw = fwidth(q);
    vec2 g = abs(fract(q - 0.5) - 0.5) / fw;
    float l = 1.0 - min(min(g.x, g.y) / w, 1.0);
    float fade = 1.0 - smoothstep(0.15, 0.45, max(fw.x, fw.y));
    return l * fade;
}
void main() {
    float a = max(grid(v_xz, 1.0, 1.0) * 0.30, grid(v_xz, 5.0, 1.3) * 0.55);
    vec3 c = vec3(0.55, 0.57, 0.62);
    float ax = 1.0 - min(abs(v_xz.y) / fwidth(v_xz.y) / 1.5, 1.0);
    float az = 1.0 - min(abs(v_xz.x) / fwidth(v_xz.x) / 1.5, 1.0);
    if (ax > 0.01) { c = mix(c, vec3(0.85, 0.32, 0.32), ax); a = max(a, ax * 0.9); }
    if (az > 0.01) { c = mix(c, vec3(0.35, 0.50, 0.95), az); a = max(a, az * 0.9); }
    a *= 1.0 - smoothstep(u_half * 0.6, u_half, length(v_xz));
    if (a < 0.01) discard;
    frag = vec4(c, a);
}
"#;

unsafe fn compile(gl: &glow::Context, vs: &str, fs: &str) -> glow::Program {
    let program = gl.create_program().expect("create program");
    let mut shaders = Vec::new();
    for (ty, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
        let s = gl.create_shader(ty).expect("create shader");
        gl.shader_source(s, src);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            panic!("shader compile error: {}", gl.get_shader_info_log(s));
        }
        gl.attach_shader(program, s);
        shaders.push(s);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        panic!("program link error: {}", gl.get_program_info_log(program));
    }
    for s in shaders {
        gl.detach_shader(program, s);
        gl.delete_shader(s);
    }
    program
}

fn as_bytes(data: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding and any byte pattern is a valid u8.
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

unsafe fn upload(gl: &glow::Context, data: &[f32], layout: &[(u32, i32, i32)], stride: i32) -> Buf {
    let vao = gl.create_vertex_array().unwrap();
    gl.bind_vertex_array(Some(vao));
    let vbo = gl.create_buffer().unwrap();
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(data), glow::STATIC_DRAW);
    for &(loc, size, off) in layout {
        gl.enable_vertex_attrib_array(loc);
        gl.vertex_attrib_pointer_f32(loc, size, glow::FLOAT, false, stride, off);
    }
    gl.bind_vertex_array(None);
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    Buf { vao, vbo, count: data.len() as i32 * 4 / stride }
}

unsafe fn free(gl: &glow::Context, b: &Buf) {
    gl.delete_vertex_array(b.vao);
    gl.delete_buffer(b.vbo);
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Self {
        unsafe {
            let mesh_prog = compile(gl, MESH_VS, MESH_FS);
            let flat_prog = compile(gl, FLAT_VS, FLAT_FS);
            let grid_prog = compile(gl, GRID_VS, GRID_FS);
            let quad: [f32; 12] = [-1., -1., 1., -1., 1., 1., -1., -1., 1., 1., -1., 1.];
            let grid = upload(gl, &quad, &[(0, 2, 0)], 8);
            Self { mesh_prog, flat_prog, grid_prog, grid_vao: grid.vao, _grid_vbo: grid.vbo, gpu: None }
        }
    }

    pub fn paint(&mut self, gl: &glow::Context, f: &FrameData) {
        unsafe {
            // keep the single uploaded mesh in sync with what is displayed
            let want = f.mesh.as_ref().map(|m| m.id);
            if self.gpu.as_ref().map(|g| g.id) != want {
                if let Some(old) = self.gpu.take() {
                    free(gl, &old.tris);
                    free(gl, &old.lines);
                    free(gl, &old.points);
                }
                if let Some(m) = &f.mesh {
                    self.gpu = Some(GpuMesh {
                        id: m.id,
                        tris: upload(gl, &m.tris, &[(0, 3, 0), (1, 3, 12), (2, 3, 24)], 36),
                        lines: upload(gl, &m.lines, &[(0, 3, 0)], 12),
                        points: upload(gl, &m.points, &[(0, 3, 0)], 12),
                    });
                }
            }

            gl.clear_color(0.235, 0.245, 0.27, 1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.enable(glow::PROGRAM_POINT_SIZE);
            let vp = f.vp.to_cols_array();

            if let Some(m) = &self.gpu {
                if m.tris.count > 0 {
                    gl.enable(glow::POLYGON_OFFSET_FILL);
                    gl.polygon_offset(1.0, 1.0);
                    gl.use_program(Some(self.mesh_prog));
                    let loc = |n: &str| gl.get_uniform_location(self.mesh_prog, n);
                    gl.uniform_matrix_4_f32_slice(loc("u_vp").as_ref(), false, &vp);
                    gl.uniform_3_f32(loc("u_eye").as_ref(), f.eye.x, f.eye.y, f.eye.z);
                    gl.bind_vertex_array(Some(m.tris.vao));
                    gl.draw_arrays(glow::TRIANGLES, 0, m.tris.count);
                    gl.disable(glow::POLYGON_OFFSET_FILL);
                }
                gl.use_program(Some(self.flat_prog));
                let loc = |n: &str| gl.get_uniform_location(self.flat_prog, n);
                gl.uniform_matrix_4_f32_slice(loc("u_vp").as_ref(), false, &vp);
                // open polylines always draw; polygon edges only in wireframe mode
                let only_lines = m.tris.count == 0;
                if (f.show_wire || only_lines) && m.lines.count > 0 {
                    let a = if only_lines { 1.0 } else { 0.55 };
                    gl.uniform_4_f32(loc("u_color").as_ref(), 0.08, 0.09, 0.11, a);
                    if only_lines {
                        gl.uniform_4_f32(loc("u_color").as_ref(), 0.95, 0.85, 0.35, 1.0);
                    }
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                    gl.bind_vertex_array(Some(m.lines.vao));
                    gl.draw_arrays(glow::LINES, 0, m.lines.count);
                    gl.disable(glow::BLEND);
                }
                if (f.show_points || (only_lines && m.lines.count == 0)) && m.points.count > 0 {
                    gl.uniform_4_f32(loc("u_color").as_ref(), 0.98, 0.85, 0.25, 1.0);
                    gl.uniform_1_f32(loc("u_psize").as_ref(), 5.0);
                    gl.bind_vertex_array(Some(m.points.vao));
                    gl.draw_arrays(glow::POINTS, 0, m.points.count);
                }
            }

            if f.show_grid {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
                gl.use_program(Some(self.grid_prog));
                let loc = |n: &str| gl.get_uniform_location(self.grid_prog, n);
                gl.uniform_matrix_4_f32_slice(loc("u_vp").as_ref(), false, &vp);
                gl.uniform_1_f32(loc("u_half").as_ref(), f.grid_half);
                gl.bind_vertex_array(Some(self.grid_vao));
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
            }

            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::PROGRAM_POINT_SIZE);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims::{make_box, make_line, make_sphere};

    #[test]
    fn box_mesh_has_hard_edges_and_twelve_edges() {
        let b = make_box(Vec3::ONE, Vec3::ZERO, 1);
        let m = RenderMesh::from_geo(&b);
        assert_eq!(m.tri_count(), 12);
        assert_eq!(m.lines.len() / 6, 12);
        assert_eq!(m.points.len() / 3, 8);
        // every vertex normal equals its face normal on a box (90 degree edges)
        for v in m.tris.chunks(9) {
            let n = Vec3::new(v[3], v[4], v[5]);
            assert!((n.abs().max_element() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn sphere_mesh_is_smooth() {
        let s = make_sphere(1.0, Vec3::ZERO, 16, 24);
        let m = RenderMesh::from_geo(&s);
        for v in m.tris.chunks(9) {
            let p = Vec3::new(v[0], v[1], v[2]);
            let n = Vec3::new(v[3], v[4], v[5]);
            assert!(n.dot(p.normalize()) > 0.97);
        }
    }

    #[test]
    fn polylines_become_line_segments_only() {
        let m = RenderMesh::from_geo(&make_line(Vec3::ZERO, Vec3::Y, 1.0, 4));
        assert_eq!(m.tri_count(), 0);
        assert_eq!(m.lines.len() / 6, 3);
        assert_ne!(RenderMesh::from_geo(&Geo::default()).id, m.id);
    }
}
