use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};

use crate::core::voxel::stair_to_solid;

const TILE_SIZE: usize = 32;

/// Thread-safe UV lookup table cloned into background compile workers.
#[derive(Clone)]
pub struct AtlasLookup {
    pub(crate) models: std::sync::Arc<HashMap<String, serde_json::Value>>,
    tiles: HashMap<String, [f32; 4]>,
    pub white_uv: [f32; 4],
    pub count: usize,
}

impl AtlasLookup {
    pub(crate) fn tile(&self, key: &str) -> Option<[f32; 4]> {
        self.tiles.get(key).copied()
    }
    pub fn empty() -> Self {
        Self {
            models: Default::default(),
            tiles: HashMap::new(),
            white_uv: [0.1, 0.1, 0.9, 0.9],
            count: 0,
        }
    }

    /// Resolves block ID + face direction (0=+Y, 1=-Y, 2..5=sides) to (UV rect, biome tint).
    pub fn lookup(&self, full_block: &str, face_dir: u8) -> Option<([f32; 4], Color32)> {
        if self.tiles.is_empty() {
            return None;
        }
        let is_lower = full_block.contains("half=lower");
        let base = full_block
            .split('[')
            .next()
            .unwrap_or(full_block)
            .strip_prefix("minecraft:")
            .unwrap_or(full_block);

        if crate::core::voxel::is_lantern(base)
            || base.ends_with("torch")
            || base.ends_with("_chain")
            || base.ends_with("campfire")
        {
            return None;
        }

        let end_face = if full_block.contains("axis=x") {
            matches!(face_dir, 2 | 3)
        } else if full_block.contains("axis=z") {
            matches!(face_dir, 4 | 5)
        } else {
            face_dir < 2
        };
        let direction =
            if base.ends_with("_log") || base.ends_with("_pillar") || base.ends_with("_stem") {
                if end_face { 0 } else { 2 }
            } else {
                face_dir
            };
        let candidates = resolve_texture_candidates(base, direction, is_lower);
        for key in &candidates {
            if let Some(&uv) = self.tiles.get(key.as_str()) {
                return Some((uv, biome_tint(base, key, face_dir)));
            }
        }

        let solid = stair_to_solid(full_block);
        let solid_base = solid.strip_prefix("minecraft:").unwrap_or(&solid);
        if solid_base != base {
            for key in resolve_texture_candidates(solid_base, face_dir, is_lower) {
                if let Some(&uv) = self.tiles.get(key.as_str()) {
                    return Some((uv, biome_tint(solid_base, &key, face_dir)));
                }
            }
        }
        None
    }
}

pub struct TextureAtlas {
    pub texture: TextureHandle,
    pub lookup: AtlasLookup,
}

impl TextureAtlas {
    pub fn fallback(ctx: &egui::Context) -> Self {
        let pixels = vec![255u8; TILE_SIZE * TILE_SIZE * 4];
        let img = ColorImage::from_rgba_unmultiplied([TILE_SIZE, TILE_SIZE], &pixels);
        let texture = ctx.load_texture("mc_atlas_fallback", img, TextureOptions::NEAREST);
        Self {
            texture,
            lookup: AtlasLookup::empty(),
        }
    }

    pub fn load_from_jar(ctx: &egui::Context, jar_path: &Path) -> Result<Self, String> {
        let file = File::open(jar_path).map_err(|e| format!("Cannot open jar: {e}"))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Invalid jar/zip: {e}"))?;
        let mut raw_tiles: Vec<(String, [u8; TILE_SIZE * TILE_SIZE * 4])> = Vec::new();

        let mut models = HashMap::new();
        const PREFIX: &str = "assets/minecraft/textures/block/";
        for i in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(i) else {
                continue;
            };
            let name = entry.name().to_string();
            if let Some(path) = name
                .strip_prefix("assets/minecraft/")
                .and_then(|n| n.strip_suffix(".json"))
            {
                if (path.starts_with("models/block/") || path.starts_with("blockstates/"))
                    && entry.size() <= 1_048_576
                {
                    if let Ok(model) = serde_json::from_reader(entry.take(1_048_576)) {
                        models.insert(path.to_owned(), model);
                    }
                }
                continue;
            }
            let Some(rest) = name.strip_prefix(PREFIX) else {
                continue;
            };
            if rest.contains('/') || !rest.ends_with(".png") {
                continue;
            }
            let stem = rest.trim_end_matches(".png").to_string();
            let mut bytes = Vec::new();
            if entry.read_to_end(&mut bytes).is_err() {
                continue;
            }
            if let Some(tile) = decode_tile(&bytes) {
                raw_tiles.push((stem, tile));
            }
        }

        if raw_tiles.is_empty() {
            return Err(
                "No block PNG textures found in assets/minecraft/textures/block/".to_string(),
            );
        }
        let mut atlas = build_atlas(ctx, raw_tiles);
        atlas.lookup.models = std::sync::Arc::new(models);
        Ok(atlas)
    }

    pub fn load_from_dir(ctx: &egui::Context, dir: &Path) -> Result<Self, String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("Cannot read folder: {e}"))?;
        let mut raw_tiles = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("png") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Ok(bytes) = fs::read(&path) {
                if let Some(tile) = decode_tile(&bytes) {
                    raw_tiles.push((stem.to_string(), tile));
                }
            }
        }
        if raw_tiles.is_empty() {
            return Err("No .png files found in selected folder".to_string());
        }
        Ok(build_atlas(ctx, raw_tiles))
    }
}

fn decode_tile(png_bytes: &[u8]) -> Option<[u8; TILE_SIZE * TILE_SIZE * 4]> {
    let img = image::load_from_memory_with_format(png_bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let side = img.width().min(img.height()).max(1) as usize;
    let mut tile = [0u8; TILE_SIZE * TILE_SIZE * 4];
    for ty in 0..TILE_SIZE {
        let sy = (ty * side) / TILE_SIZE;
        for tx in 0..TILE_SIZE {
            let sx = (tx * side) / TILE_SIZE;
            let px = img.get_pixel(sx as u32, sy as u32).0;
            let dst = (ty * TILE_SIZE + tx) * 4;
            tile[dst..dst + 4].copy_from_slice(&px);
        }
    }
    Some(tile)
}

fn build_atlas(
    ctx: &egui::Context,
    raw_tiles: Vec<(String, [u8; TILE_SIZE * TILE_SIZE * 4])>,
) -> TextureAtlas {
    let count = raw_tiles.len();
    let total_slots = count + 1;
    let cols = (total_slots as f32).sqrt().ceil() as usize;
    let rows = (total_slots + cols - 1) / cols;
    let atlas_w = cols * TILE_SIZE;
    let atlas_h = rows * TILE_SIZE;
    let mut rgba = vec![0u8; atlas_w * atlas_h * 4];

    for y in 0..TILE_SIZE {
        for x in 0..TILE_SIZE {
            let idx = (y * atlas_w + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    let slot_uv = |slot: usize| -> [f32; 4] {
        let col = slot % cols;
        let row = slot / cols;
        let eps_x = 0.25 / atlas_w as f32;
        let eps_y = 0.25 / atlas_h as f32;
        [
            (col * TILE_SIZE) as f32 / atlas_w as f32 + eps_x,
            (row * TILE_SIZE) as f32 / atlas_h as f32 + eps_y,
            ((col + 1) * TILE_SIZE) as f32 / atlas_w as f32 - eps_x,
            ((row + 1) * TILE_SIZE) as f32 / atlas_h as f32 - eps_y,
        ]
    };

    let mut tiles = HashMap::with_capacity(count);
    for (idx, (name, tile)) in raw_tiles.into_iter().enumerate() {
        let slot = idx + 1;
        let ox = (slot % cols) * TILE_SIZE;
        let oy = (slot / cols) * TILE_SIZE;
        for y in 0..TILE_SIZE {
            let dst = ((oy + y) * atlas_w + ox) * 4;
            let src = y * TILE_SIZE * 4;
            rgba[dst..dst + TILE_SIZE * 4].copy_from_slice(&tile[src..src + TILE_SIZE * 4]);
        }
        tiles.insert(name, slot_uv(slot));
    }

    let img = ColorImage::from_rgba_unmultiplied([atlas_w, atlas_h], &rgba);
    let texture = ctx.load_texture("mc_block_atlas", img, TextureOptions::NEAREST);

    TextureAtlas {
        texture,
        lookup: AtlasLookup {
            models: Default::default(),
            tiles,
            white_uv: slot_uv(0),
            count,
        },
    }
}

fn resolve_texture_candidates(base: &str, face_dir: u8, is_lower: bool) -> Vec<String> {
    let is_top = face_dir == 0;
    let is_bottom = face_dir == 1;
    let mut out = Vec::with_capacity(4);

    match base {
        "grass_block" => {
            if is_top {
                out.push("grass_block_top".into());
            } else if is_bottom {
                out.push("dirt".into());
            } else {
                out.push("grass_block_side".into());
            }
        }
        "podzol" => {
            if is_top {
                out.push("podzol_top".into());
            } else if is_bottom {
                out.push("dirt".into());
            } else {
                out.push("podzol_side".into());
            }
        }
        "dirt_path" => {
            if is_top {
                out.push("dirt_path_top".into());
            } else if is_bottom {
                out.push("dirt".into());
            } else {
                out.push("dirt_path_side".into());
            }
        }
        "crafting_table" => {
            if is_top {
                out.push("crafting_table_top".into());
            } else if is_bottom {
                out.push("oak_planks".into());
            } else {
                out.push("crafting_table_front".into());
                out.push("crafting_table_side".into());
            }
        }
        "furnace" | "blast_furnace" | "smoker" => {
            if is_top || is_bottom {
                out.push(format!("{base}_top"));
            } else if face_dir == 4 {
                out.push(format!("{base}_front"));
                out.push(format!("{base}_side"));
            } else {
                out.push(format!("{base}_side"));
            }
        }
        "quartz_block" => {
            if is_top {
                out.push("quartz_block_top".into());
            } else if is_bottom {
                out.push("quartz_block_bottom".into());
            } else {
                out.push("quartz_block_side".into());
            }
        }
        "bamboo_block" | "stripped_bamboo_block" => {
            if is_top || is_bottom {
                out.push(format!("{base}_top"));
            }
            out.push(base.into());
        }
        "water" => out.push("water_still".into()),
        "lava" => out.push("lava_still".into()),
        "snow_block" => out.push("snow".into()),
        "smooth_sandstone" => out.push("sandstone_top".into()),
        "smooth_quartz" => out.push("quartz_block_bottom".into()),
        "hay_block" => out.push(if is_top || is_bottom {
            "hay_block_top".into()
        } else {
            "hay_block_side".into()
        }),
        "barrel" => out.push(if is_top {
            "barrel_top".into()
        } else if is_bottom {
            "barrel_bottom".into()
        } else {
            "barrel_side".into()
        }),
        "bookshelf" => out.push(if is_top || is_bottom {
            "oak_planks".into()
        } else {
            "bookshelf".into()
        }),
        "pumpkin" | "carved_pumpkin" => out.push(if is_top || is_bottom {
            "pumpkin_top".into()
        } else {
            "pumpkin_side".into()
        }),
        "sandstone" | "red_sandstone" => {
            if is_top {
                out.push(format!("{base}_top"));
            } else if is_bottom {
                out.push(format!("{base}_bottom"));
            } else {
                out.push(base.into());
            }
        }
        _ => {}
    }

    if base.ends_with("_log")
        || base.ends_with("_pillar")
        || base.ends_with("_stem")
        || base == "deepslate"
        || base == "basalt"
    {
        if is_top || is_bottom {
            out.push(format!("{base}_top"));
        }
        out.push(base.into());
    } else if base.ends_with("_door") {
        if is_lower {
            out.push(format!("{base}_bottom"));
            out.push(format!("{base}_top"));
        } else {
            out.push(format!("{base}_top"));
            out.push(format!("{base}_bottom"));
        }
    } else {
        if is_top {
            out.push(format!("{base}_top"));
        }
        if !is_top && !is_bottom {
            out.push(format!("{base}_side"));
        }
        out.push(base.into());
    }

    out
}

fn biome_tint(base: &str, tex_key: &str, face_dir: u8) -> Color32 {
    if tex_key == "water_still" {
        return Color32::from_rgba_unmultiplied(64, 132, 214, 195);
    }
    if (base == "grass_block" && face_dir == 0)
        || tex_key == "grass_block_top"
        || base == "short_grass"
        || base == "fern"
    {
        return Color32::from_rgb(138, 196, 94);
    }
    if base == "spruce_leaves" {
        return Color32::from_rgb(94, 144, 94);
    }
    if base == "birch_leaves" {
        return Color32::from_rgb(134, 184, 98);
    }
    if base.ends_with("_leaves") && !base.contains("azalea") && !base.contains("cherry") {
        return Color32::from_rgb(112, 172, 82);
    }
    if base == "vine" {
        return Color32::from_rgb(102, 162, 78);
    }
    Color32::WHITE
}
