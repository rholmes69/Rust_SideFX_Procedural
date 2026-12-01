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
