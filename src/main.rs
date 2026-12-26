#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod core;
mod script;
mod ui;
mod world;

use eframe::egui;

fn icon() -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/tessera.png"))
        .expect("embedded Tessera icon")
        .into_rgba8();
    egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    }
}

fn main() -> eframe::Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--build")) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
            // Reuse the calling terminal for CLI output without opening a new window.
            // SAFETY: ATTACH_PARENT_PROCESS is a valid process selector, no pointers involved.
            unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
        if let Err(error) = build_file() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        depth_buffer: 24,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 860.0])
            .with_min_inner_size([800., 520.])
            .with_icon(icon())
            .with_title("Tessera"),
        ..Default::default()
    };
    eframe::run_native(
        "Tessera",
        options,
        Box::new(|cc| Ok(Box::new(ui::app::TesseraApp::new(cc)))),
    )
}

fn build_file() -> anyhow::Result<()> {
    use core::schem::{SchemFormat, export_schem};
    let args: Vec<_> = std::env::args_os().skip(2).collect();
    let usage = "Usage: tessera --build input.star output.schem [v2|v3]";
    let format = match args.as_slice() {
        [_, _] => SchemFormat::SpongeV3,
        [_, _, v] if v == "v3" => SchemFormat::SpongeV3,
        [_, _, v] if v == "v2" => SchemFormat::SpongeV2,
        _ => anyhow::bail!(usage),
    };
    let path = std::path::Path::new(&args[1]);
    anyhow::ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("schem")),
        "{usage}"
    );
    anyhow::ensure!(
        !path.try_exists()?,
        "Output already exists: {}",
        path.display()
    );
    let code = std::fs::read_to_string(&args[0])?;
    let out = script::dsl::eval_script(code.trim_start_matches('\u{feff}'), None)
        .map_err(anyhow::Error::msg)?;
    for line in out.logs {
        println!("{line}");
    }
    for issue in out.validation_errors {
        eprintln!("Warning: {issue}");
    }
    let stats = export_schem(&out.grid, path, crate::core::registry::DATA_VERSION, format)?;
    println!(
        "{}x{}x{}, {} blocks, {} states",
        stats.width, stats.height, stats.length, stats.non_air_blocks, stats.unique_block_states
    );
    Ok(())
}
