// Release builds are GUI apps: no console window alongside them on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use planet_gen::app::PlanetGenApp;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetupCreateNew};

    // `--version` lets packaging smoke-test a bundled binary without a GPU.
    let argument = std::env::args_os().nth(1);
    if let Some(arg) = &argument {
        match arg.to_string_lossy().as_ref() {
            "--version" | "-V" => {
                println!("planet-gen {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "planet-gen {}\n{}\n\nUsage: planet-gen [PLANET.json | --version | --help]\n\nSet RUST_LOG=info for diagnostics.",
                    env!("CARGO_PKG_VERSION"),
                    env!("CARGO_PKG_DESCRIPTION"),
                );
                return Ok(());
            }
            _ => {}
        }
    }

    env_logger::init();

    let icon = image::load_from_memory(include_bytes!("../assets/planet-gen-icon.png"))
        .expect("failed to decode application icon");
    let (icon_width, icon_height) = (icon.width(), icon.height());
    let icon = icon.into_rgba8();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1460.0, 920.0])
            .with_min_inner_size([980.0, 640.0])
            .with_title("Planet Gen")
            .with_icon(eframe::egui::IconData {
                rgba: icon.into_raw(),
                width: icon_width,
                height: icon_height,
            }),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: WgpuConfiguration {
            wgpu_setup: planet_gen::gpu::with_pass_timing(WgpuSetupCreateNew::default()).into(),
            ..Default::default()
        },
        // Persistence only stores app settings (export folder); keep window
        // geometry behaving as before.
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "Planet Gen",
        options,
        Box::new(|cc| {
            let mut app = PlanetGenApp::new(cc)?;
            if let Some(path) = argument {
                app.open_planet_file(path.into());
            }
            Ok(Box::new(app))
        }),
    )
}

/// Browser entry point: `trunk build` turns this binary into the static site
/// published on GitHub Pages. Rendering and compute need WebGPU; without it
/// the page shows why instead of a blank canvas.
#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    planet_gen::web::install_panic_message();

    let web_options = eframe::WebOptions {
        wgpu_options: planet_gen::web::wgpu_configuration(),
        ..Default::default()
    };

    wasm_bindgen_futures::spawn_local(async {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            log::error!("no browser document to attach Planet Gen to");
            return;
        };
        let Some(canvas) = document
            .get_element_by_id("planet_gen_canvas")
            .and_then(|element| element.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        else {
            log::error!("index.html is missing the planet_gen_canvas element");
            return;
        };
        let started = eframe::WebRunner::new()
            .start(
                canvas,
                web_options,
                Box::new(|cc| {
                    let mut app = PlanetGenApp::new(cc)?;
                    app.open_linked_planet();
                    Ok(Box::new(app))
                }),
            )
            .await;
        planet_gen::web::finish_loading(&document, started.err().map(|error| format!("{error:?}")));
    });
}
