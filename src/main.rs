#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assets;
mod autosave;
mod camera;
mod copilot;
mod csg;
mod document;
mod examples;
mod expr;
mod geo;
mod gltf;
mod graph;
mod io;
mod llm;
mod mcp;
mod mcp_http;
mod multiview;
mod nodes;
mod openrouter;
mod ops;
mod prims;
mod render;
mod settings;
mod shape_ops;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1500.0, 920.0])
        .with_min_inner_size([960.0, 600.0])
        .with_title("ProcForge");
    // Title bar / taskbar icon (the .exe icon itself is embedded by build.rs).
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/procforge-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        depth_buffer: 24,
        multisampling: 4,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // procforge [network.procforge] [--copilot "<prompt>"] [--copilot-model <model>] [--flipbook <dir>]
    //           [--export-obj-seq <dir>] [--export-glb <file.glb> [--frame <n>]]
    let mut path = None;
    let mut flipbook = None;
    let mut copilot_prompt = None;
    let mut copilot_model = None;
    // headless MCP server for agents that start ProcForge themselves
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = argv.iter().position(|a| a == "--mcp-stdio") {
        let file = argv.get(i + 1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from);
        if let Err(e) = mcp::run_stdio(file) {
            eprintln!("procforge --mcp-stdio: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // --export-obj-seq <dir> / --export-glb <file>: export without opening a window
    for (flag, run) in [("--export-obj-seq", export_obj_seq as fn(&[String], usize) -> Result<String, String>), ("--export-glb", export_glb)] {
        if let Some(i) = argv.iter().position(|a| a == flag) {
            let code = match run(&argv, i) {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("procforge {flag}: {e}");
                    1
                }
            };
            std::process::exit(code);
        }
    }
    let mut args = argv.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--copilot" => copilot_prompt = args.next(),
            "--copilot-model" => copilot_model = args.next(),
            "--flipbook" => flipbook = args.next().map(std::path::PathBuf::from),
            _ => path = Some(std::path::PathBuf::from(a)),
        }
    }
    eframe::run_native(
        "ProcForge",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, path, copilot_prompt, copilot_model, flipbook)))),
    )
}

/// `procforge network.procforge --export-obj-seq <dir>`: the display node over the frame range.
fn export_obj_seq(argv: &[String], i: usize) -> Result<String, String> {
    let dir = argv.get(i + 1).filter(|a| !a.starts_with("--")).ok_or("give a folder after --export-obj-seq")?;
    let file = argv.iter().enumerate().find(|(k, a)| *k != i && *k != i + 1 && !a.starts_with("--")).map(|(_, a)| std::path::PathBuf::from(a)).ok_or("give a .procforge file to export")?;
    let graph = document::load(&file)?;
    let id = graph.display.ok_or("the network has no display node")?;
    let (a, b) = graph.frame_range();
    let range = (a.round() as i32, b.round() as i32);
    let base = file.file_stem().and_then(|s| s.to_str()).unwrap_or("procforge").to_string();
    let mut cooker = graph::Cooker::default();
    let n = io::export_obj_sequence(&graph, &mut cooker, id, range, std::path::Path::new(dir), &base, |f| eprint!("\rframe {f}"))?;
    eprintln!();
    Ok(format!("wrote {n} frames to {dir}"))
}

/// `procforge network.procforge --export-glb <file.glb> [--frame <n>]`: the display node on
/// one frame (default: the first frame of the range) as glTF binary.
fn export_glb(argv: &[String], i: usize) -> Result<String, String> {
    let out = argv.get(i + 1).filter(|a| !a.starts_with("--")).ok_or("give a .glb path after --export-glb")?;
    let fi = argv.iter().position(|a| a == "--frame");
    let frame = match fi {
        Some(k) => Some(argv.get(k + 1).and_then(|f| f.parse::<f32>().ok()).ok_or("give a number after --frame")?),
        None => None,
    };
    let skip = |k: usize| k == i || k == i + 1 || fi.is_some_and(|f| k == f || k == f + 1);
    let file = argv.iter().enumerate().find(|(k, a)| !skip(*k) && !a.starts_with("--")).map(|(_, a)| std::path::PathBuf::from(a)).ok_or("give a .procforge file to export")?;
    let graph = document::load(&file)?;
    let id = graph.display.ok_or("the network has no display node")?;
    let mut cooker = graph::Cooker::default();
    cooker.frame = frame.unwrap_or(graph.frame_range().0);
    let geo = cooker.cook(&graph, id)?;
    let (bytes, s) = gltf::export_glb(&geo)?;
    io::write_atomic(std::path::Path::new(out), &bytes).map_err(|e| format!("could not write {out}: {e}"))?;
    Ok(format!("wrote {out}: frame {}, {} objects, {} materials, {} triangles", cooker.frame, s.nodes, s.materials, s.triangles))
}
