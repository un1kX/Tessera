mod gpu;
mod models;
pub use gpu::GpuPreview;
use std::sync::Arc;
const DIRS: [([i32; 3], [f32; 3], [[f32; 3]; 4], f32, [i32; 3], [i32; 3]); 6] = [
    (
        [0, 1, 0],
        [0.0, 1.0, 0.0],
        [
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        1.00,
        [1, 0, 0],
        [0, 0, 1],
    ),
    (
        [0, -1, 0],
        [0.0, -1.0, 0.0],
        [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ],
        0.56,
        [1, 0, 0],
        [0, 0, 1],
    ),
    (
        [1, 0, 0],
        [1.0, 0.0, 0.0],
        [
            [1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
        ],
        0.88,
        [0, 1, 0],
        [0, 0, 1],
    ),
    (
        [-1, 0, 0],
        [-1.0, 0.0, 0.0],
        [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 1.0, 0.0],
        ],
        0.79,
        [0, 1, 0],
        [0, 0, 1],
    ),
    (
        [0, 0, 1],
        [0.0, 0.0, 1.0],
        [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ],
        0.75,
        [1, 0, 0],
        [0, 1, 0],
    ),
    (
        [0, 0, -1],
        [0.0, 0.0, -1.0],
        [
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        0.68,
        [1, 0, 0],
        [0, 1, 0],
    ),
];

use crate::core::voxel::VoxelGrid;
use crate::ui::atlas::{AtlasLookup, TextureAtlas};
use eframe::egui::epaint::{Mesh, Vertex};
use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui};

#[derive(Clone, Copy)]
struct SubBox {
    min: [f32; 3],
    max: [f32; 3],
    crop_uv: bool,
    override_color: Option<Color32>,
}

impl SubBox {
    fn textured(min: [f32; 3], max: [f32; 3], crop_uv: bool) -> Self {
        Self {
            min,
            max,
            crop_uv,
            override_color: None,
        }
    }
    fn colored(min: [f32; 3], max: [f32; 3], color: Color32) -> Self {
        Self {
            min,
            max,
            crop_uv: false,
            override_color: Some(color),
        }
    }
}

#[derive(Clone, Copy)]
struct FaceQuad {
    corners: [[f32; 3]; 4],
    normal: [f32; 3],
    center: [f32; 3],
    uv: [[f32; 2]; 4],
    color: Color32,
}

pub struct PreviewMesh {
    faces: Arc<Vec<FaceQuad>>,
    radius: f32,
    grid_y: f32,
    grid_extent: i32,
}

impl PreviewMesh {
    pub fn empty() -> Self {
        Self {
            faces: Arc::default(),
            radius: 12.0,
            grid_y: 0.0,
            grid_extent: 8,
        }
    }

    pub fn from_grid(grid: &VoxelGrid, lookup: &AtlasLookup, use_textures: bool) -> Self {
        let Some(bounds) = grid.bounds() else {
            return Self::empty();
        };
        let cx = (bounds.min_x + bounds.max_x + 1) as f32 * 0.5;
        let cy = (bounds.min_y + bounds.max_y + 1) as f32 * 0.5;
        let cz = (bounds.min_z + bounds.max_z + 1) as f32 * 0.5;
        let rx = bounds.width() as f32 * 0.5;
        let ry = bounds.height() as f32 * 0.5;
        let rz = bounds.depth() as f32 * 0.5;
        let radius = (rx * rx + ry * ry + rz * rz).sqrt().max(3.0);

        // A state has the same boxes, UVs and material on every voxel.
        // Resolve once per palette entry, including the occlusion flags used by AO.
        let materials: Vec<_> = grid
            .palette_slice()
            .iter()
            .map(|name| {
                let (boxes, full) = block_boxes(name);
                let faces: [(_, _); 6] = std::array::from_fn(|i| {
                    let texture = if use_textures {
                        lookup.lookup(name, i as u8)
                    } else {
                        None
                    };
                    texture.unwrap_or_else(|| (lookup.white_uv, block_color(name, i == 0)))
                });
                let water = crate::core::voxel::base_block_id(name) == "minecraft:water";
                let base = crate::core::voxel::base_block_id(name);
                let detail = if use_textures
                    && (!full
                        || base.ends_with("_sign")
                        || base.ends_with("_shelf")
                        || base.ends_with("_sapling")
                        || base.ends_with("_mushroom")
                        || base == "minecraft:pointed_dripstone"
                        || base == "minecraft:sulfur_spike"
                        || base.ends_with("_bush"))
                {
                    models::bake(name, lookup).or_else(|| models::crossed_sprite(name, lookup))
                } else {
                    None
                };
                (boxes, full, water, faces, detail)
            })
            .collect();
        let opaque: Vec<_> = grid
            .palette_slice()
            .iter()
            .map(|name| is_full_opaque_occluder(name))
            .collect();
        let mut faces = Vec::with_capacity(grid.cells.len().min(65536));
        for (&(x, y, z), &id) in &grid.cells {
            let (ref boxes, is_full_cube, water, ref face_materials, ref detail) =
                materials[id as usize];
            if let Some(model) = detail {
                let shift = [x as f32 - cx, y as f32 - cy, z as f32 - cz];
                let translate = |p: [f32; 3]| std::array::from_fn(|i| p[i] + shift[i]);
                faces.extend(model.iter().map(|f| FaceQuad {
                    corners: f.corners.map(translate),
                    center: translate(f.center),
                    ..*f
                }));
                continue;
            }
            for (dir_idx, &(off, normal, quad, shade, tu, tv)) in DIRS.iter().enumerate() {
                if is_full_cube {
                    let (nx, ny, nz) = (x + off[0], y + off[1], z + off[2]);
                    let neighbor_id = grid.get_id(nx, ny, nz);
                    if neighbor_id != 0 {
                        if (water && materials[neighbor_id as usize].2)
                            || opaque[neighbor_id as usize]
                        {
                            continue;
                        }
                    }
                }
                let mut occ = 0u8;
                if is_full_cube && !water {
                    let (nx, ny, nz) = (x + off[0], y + off[1], z + off[2]);
                    for &(su, sv) in &[(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        let ox = nx + tu[0] * su + tv[0] * sv;
                        let oy = ny + tu[1] * su + tv[1] * sv;
                        let oz = nz + tu[2] * su + tv[2] * sv;
                        let oid = grid.get_id(ox, oy, oz);
                        if oid != 0 && opaque[oid as usize] {
                            occ += 1;
                        }
                    }
                }
                let light = shade * (1.0 - (occ as f32) * 0.068);
                let (base_uv, base_col) = face_materials[dir_idx];
                for sb in boxes {
                    let (uv, color) = if let Some(ov) = sb.override_color {
                        (lookup.white_uv, shade_color(ov, shade))
                    } else {
                        let uv_final = if sb.crop_uv {
                            crop_face_uv(base_uv, sb.min, sb.max, dir_idx)
                        } else {
                            base_uv
                        };
                        (uv_final, shade_color(base_col, light))
                    };
                    let mut corners = [[0.0; 3]; 4];
                    for i in 0..4 {
                        let lx = sb.min[0] + quad[i][0] * (sb.max[0] - sb.min[0]);
                        let ly = sb.min[1] + quad[i][1] * (sb.max[1] - sb.min[1]);
                        let lz = sb.min[2] + quad[i][2] * (sb.max[2] - sb.min[2]);
                        corners[i] = [x as f32 + lx - cx, y as f32 + ly - cy, z as f32 + lz - cz];
                    }
                    let center = [
                        (corners[0][0] + corners[1][0] + corners[2][0] + corners[3][0]) * 0.25,
                        (corners[0][1] + corners[1][1] + corners[2][1] + corners[3][1]) * 0.25,
                        (corners[0][2] + corners[1][2] + corners[2][2] + corners[3][2]) * 0.25,
                    ];
                    faces.push(FaceQuad {
                        corners,
                        normal,
                        center,
                        uv: [
                            [uv[0], uv[3]],
                            [uv[2], uv[3]],
                            [uv[2], uv[1]],
                            [uv[0], uv[1]],
                        ],
                        color,
                    });
                }
            }
        }
        let grid_extent = bounds.width().max(bounds.depth()).max(12) / 2 + 4;
        Self {
            faces: Arc::new(faces),
            radius,
            grid_y: bounds.min_y as f32 - cy,
            grid_extent,
        }
    }
}

fn crop_face_uv(uv: [f32; 4], bmin: [f32; 3], bmax: [f32; 3], dir_idx: usize) -> [f32; 4] {
    let [u0, v0, u1, v1] = uv;
    let du = u1 - u0;
    let dv = v1 - v0;
    let (su0, su1, sv0, sv1) = match dir_idx {
        0 => (bmin[0], bmax[0], bmin[2], bmax[2]),
        1 => (bmin[0], bmax[0], 1. - bmax[2], 1. - bmin[2]),
        2 => (1. - bmax[2], 1. - bmin[2], 1. - bmax[1], 1. - bmin[1]),
        5 => (1. - bmax[0], 1. - bmin[0], 1. - bmax[1], 1. - bmin[1]),
        3 => (bmin[2], bmax[2], 1.0 - bmax[1], 1.0 - bmin[1]),
        _ => (bmin[0], bmax[0], 1.0 - bmax[1], 1.0 - bmin[1]),
    };
    [u0 + du * su0, v0 + dv * sv0, u0 + du * su1, v0 + dv * sv1]
}

fn block_boxes(full_name: &str) -> (Vec<SubBox>, bool) {
    let mut parts = full_name.split('[');
    let base = parts.next().unwrap_or(full_name);
    let props = parts.next().unwrap_or("").trim_end_matches(']');
    if base.ends_with("_wall_sign") || base.ends_with("_shelf") {
        let shelf = base.ends_with("_shelf");
        let (y0, y1, d) = if shelf {
            (0., 1., 0.19)
        } else {
            (0.27, 0.77, 0.1)
        };
        let board = |lo, hi, depth| {
            let (min, max) = if props.contains("facing=south") {
                ([0., lo, 0.], [1., hi, depth])
            } else if props.contains("facing=east") {
                ([0., lo, 0.], [depth, hi, 1.])
            } else if props.contains("facing=west") {
                ([1. - depth, lo, 0.], [1., hi, 1.])
            } else {
                ([0., lo, 1. - depth], [1., hi, 1.])
            };
            SubBox::colored(min, max, block_color(base, false))
        };
        let mut boxes = vec![board(y0, y1, d)];
        if shelf {
            boxes.push(board(0., 0.1, 0.5));
            boxes.push(board(0.9, 1., 0.5));
        }
        return (boxes, false);
    }
    if base == "minecraft:snow" {
        let n = props
            .split(',')
            .find_map(|p| p.strip_prefix("layers=")?.parse::<u8>().ok())
            .unwrap_or(1)
            .clamp(1, 8);
        return (
            vec![SubBox::textured([0.0; 3], [1.0, n as f32 / 8.0, 1.0], true)],
            n == 8,
        );
    }
    if matches!(base, "minecraft:ice_crystal" | "minecraft:icicle") {
        let crystal = base == "minecraft:ice_crystal";
        let dir = props
            .split(',')
            .find_map(|p| {
                p.strip_prefix("facing=")
                    .or_else(|| p.strip_prefix("vertical_direction="))
            })
            .unwrap_or("up");
        let (axis, reverse) = match dir {
            "north" => (2, true),
            "south" => (2, false),
            "west" => (0, true),
            "east" => (0, false),
            "down" => (1, true),
            _ => (1, false),
        };
        let (start, end) = if crystal {
            (0.38, 0.10)
        } else if props.contains("thickness=base") {
            (0.44, 0.32)
        } else if props.contains("thickness=middle") {
            (0.32, 0.32)
        } else if props.contains("thickness=frustum") {
            (0.32, 0.18)
        } else {
            (0.18, 0.04)
        };
        let mut boxes = Vec::new();
        for i in 0..4 {
            let t = i as f32 / 4.0;
            let radius = start + (end - start) * t;
            let mut min = [0.5 - radius; 3];
            let mut max = [0.5 + radius; 3];
            min[axis] = if reverse { 0.75 - t } else { t };
            max[axis] = min[axis] + 0.25;
            let color = if crystal {
                Color32::from_rgb(126 + i * 28, 225 + i * 9, 250)
            } else {
                Color32::from_rgb(151, 203, 241)
            };
            boxes.push(SubBox::colored(min, max, color));
        }
        return (boxes, false);
    }
    if base == "minecraft:vine" {
        let mut boxes = Vec::new();
        if props.contains("north=true") {
            boxes.push(SubBox::textured([0.0, 0.0, 0.0], [1.0, 1.0, 0.06], false));
        }
        if props.contains("south=true") {
            boxes.push(SubBox::textured([0.0, 0.0, 0.94], [1.0, 1.0, 1.0], false));
        }
        if props.contains("west=true") {
            boxes.push(SubBox::textured([0.0, 0.0, 0.0], [0.06, 1.0, 1.0], false));
        }
        if props.contains("east=true") {
            boxes.push(SubBox::textured([0.94, 0.0, 0.0], [1.0, 1.0, 1.0], false));
        }
        if props.contains("up=true") {
            boxes.push(SubBox::textured([0.0, 0.94, 0.0], [1.0, 1.0, 1.0], false));
        }
        if boxes.is_empty() {
            boxes.push(SubBox::textured([0.0, 0.0, 0.94], [1.0, 1.0, 1.0], false));
        }
        return (boxes, false);
    }
    if crate::core::voxel::is_lantern(base) {
        let glow = if base.contains("soul") {
            Color32::from_rgb(108, 198, 210)
        } else {
            Color32::from_rgb(232, 186, 86)
        };
        let iron = if base.contains("oxidized") {
            Color32::from_rgb(64, 157, 138)
        } else if base.contains("copper") {
            Color32::from_rgb(185, 99, 64)
        } else {
            Color32::from_rgb(56, 60, 68)
        };
        let y_off = if props.contains("hanging=true") {
            0.14
        } else {
            0.0
        };
        let mut boxes = vec![
            SubBox::colored([0.30, y_off, 0.30], [0.70, y_off + 0.08, 0.70], iron),
            SubBox::colored([0.32, y_off + 0.08, 0.32], [0.68, y_off + 0.44, 0.68], glow),
            SubBox::colored([0.34, y_off + 0.44, 0.34], [0.66, y_off + 0.54, 0.66], iron),
        ];
        if props.contains("hanging=true") {
            boxes.push(SubBox::colored(
                [0.45, y_off + 0.54, 0.45],
                [0.55, 1.0, 0.55],
                iron,
            ));
        }
        return (boxes, false);
    }
    if base.ends_with("_chain") {
        let axis = if props.contains("axis=x") {
            0
        } else if props.contains("axis=z") {
            2
        } else {
            1
        };
        let mut low = [0.44; 3];
        let mut high = [0.56; 3];
        low[axis] = 0.0;
        high[axis] = 1.0;
        let color = if base.contains("copper") {
            block_color(base, false)
        } else {
            Color32::from_rgb(72, 76, 84)
        };
        return (vec![SubBox::colored(low, high, color)], false);
    }
    if base.ends_with("torch") {
        let flame = if base.contains("soul") {
            Color32::from_rgb(108, 204, 214)
        } else {
            Color32::from_rgb(238, 188, 78)
        };
        return (
            vec![
                SubBox::colored(
                    [0.44, 0.0, 0.44],
                    [0.56, 0.52, 0.56],
                    Color32::from_rgb(132, 96, 58),
                ),
                SubBox::colored([0.43, 0.52, 0.43], [0.57, 0.66, 0.57], flame),
            ],
            false,
        );
    }
    if base.ends_with("_bed") {
        let bed_col = block_color(base, true);
        let legs = Color32::from_rgb(112, 82, 50);
        let mut boxes = vec![
            SubBox::colored([0.0, 0.0, 0.0], [1.0, 0.19, 1.0], legs),
            SubBox::colored([0.0, 0.19, 0.0], [1.0, 0.56, 1.0], bed_col),
        ];
        if props.contains("part=head") {
            boxes.push(SubBox::colored(
                [0.08, 0.56, 0.08],
                [0.92, 0.62, 0.92],
                Color32::from_rgb(228, 224, 216),
            ));
        }
        return (boxes, false);
    }
    if base == "minecraft:flower_pot" || base.starts_with("minecraft:potted_") {
        let mut boxes = vec![SubBox::colored(
            [0.31, 0.0, 0.31],
            [0.69, 0.38, 0.69],
            Color32::from_rgb(148, 92, 68),
        )];
        if base.starts_with("minecraft:potted_") {
            boxes.push(SubBox::colored(
                [0.36, 0.38, 0.36],
                [0.64, 0.72, 0.64],
                block_color(base, true),
            ));
        }
        return (boxes, false);
    }
    if base == "minecraft:decorated_pot" {
        return (
            vec![
                SubBox::colored(
                    [0.14, 0.0, 0.14],
                    [0.86, 0.88, 0.86],
                    Color32::from_rgb(154, 96, 72),
                ),
                SubBox::colored(
                    [0.26, 0.88, 0.26],
                    [0.74, 1.0, 0.74],
                    Color32::from_rgb(138, 84, 62),
                ),
            ],
            false,
        );
    }
    if base == "minecraft:candle" || base.ends_with("_candle") {
        return (
            vec![
                SubBox::colored(
                    [0.40, 0.0, 0.40],
                    [0.60, 0.42, 0.60],
                    Color32::from_rgb(222, 206, 174),
                ),
                SubBox::colored(
                    [0.46, 0.42, 0.46],
                    [0.54, 0.56, 0.54],
                    Color32::from_rgb(238, 188, 78),
                ),
            ],
            false,
        );
    }
    if matches!(
        base,
        "minecraft:pointed_dripstone" | "minecraft:sulfur_spike"
    ) {
        let down = props.contains("vertical_direction=down");
        let (r0, r1) = if props.contains("thickness=base") {
            (0.48, 0.36)
        } else if props.contains("thickness=middle") {
            (0.36, 0.36)
        } else if props.contains("thickness=frustum") {
            (0.36, 0.18)
        } else {
            (0.18, 0.035)
        };
        let mut boxes = Vec::new();
        for i in 0..4 {
            let t = i as f32 / 4.;
            let r = r0 + (r1 - r0) * t;
            let y = if down { 0.75 - t } else { t };
            boxes.push(SubBox::textured(
                [0.5 - r, y, 0.5 - r],
                [0.5 + r, y + 0.25, 0.5 + r],
                true,
            ));
        }
        return (boxes, false);
    }
    if is_small_plant(base) {
        let green = Color32::from_rgb(84, 141, 68);
        let mut boxes = vec![
            SubBox::colored([0.46, 0., 0.46], [0.54, 0.64, 0.54], green),
            SubBox::colored([0.24, 0.22, 0.45], [0.5, 0.31, 0.56], green),
            SubBox::colored([0.48, 0.36, 0.46], [0.75, 0.46, 0.58], green),
        ];
        let blossom = if base.contains("poppy") || base.contains("rose") {
            Color32::from_rgb(208, 54, 46)
        } else if base.contains("dandelion") || base.contains("wildflowers") {
            Color32::from_rgb(241, 194, 61)
        } else if base.contains("cornflower") {
            Color32::from_rgb(89, 122, 203)
        } else if base.contains("daisy") {
            Color32::from_rgb(245, 239, 223)
        } else {
            block_color(base, true)
        };
        boxes.push(SubBox::colored(
            [0.33, 0.56, 0.33],
            [0.67, 0.74, 0.67],
            blossom,
        ));
        return (boxes, false);
    }
    if base.ends_with("_carpet")
        || base == "minecraft:lily_pad"
        || base.ends_with("_pressure_plate")
    {
        return (
            vec![SubBox::textured([0.0, 0.0, 0.0], [1.0, 0.07, 1.0], true)],
            false,
        );
    }
    if base.ends_with("campfire") {
        return (
            vec![
                SubBox::colored(
                    [0.05, 0.0, 0.05],
                    [0.95, 0.28, 0.95],
                    Color32::from_rgb(112, 78, 46),
                ),
                SubBox::colored(
                    [0.28, 0.28, 0.28],
                    [0.72, 0.64, 0.72],
                    Color32::from_rgb(230, 146, 52),
                ),
            ],
            false,
        );
    }
    if base.ends_with("_slab") {
        if props.contains("type=double") {
            return (
                vec![SubBox::textured([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], false)],
                true,
            );
        }
        if props.contains("type=top") {
            return (
                vec![SubBox::textured([0.0, 0.5, 0.0], [1.0, 1.0, 1.0], true)],
                false,
            );
        }
        return (
            vec![SubBox::textured([0.0, 0.0, 0.0], [1.0, 0.5, 1.0], true)],
            false,
        );
    }
    if base.ends_with("_stairs") {
        let top = props.contains("half=top");
        let slab = if top {
            SubBox::textured([0.0, 0.5, 0.0], [1.0, 1.0, 1.0], true)
        } else {
            SubBox::textured([0.0, 0.0, 0.0], [1.0, 0.5, 1.0], true)
        };
        let (sy0, sy1) = if top { (0.0, 0.5) } else { (0.5, 1.0) };
        let step = if props.contains("facing=north") {
            SubBox::textured([0.0, sy0, 0.0], [1.0, sy1, 0.5], true)
        } else if props.contains("facing=south") {
            SubBox::textured([0.0, sy0, 0.5], [1.0, sy1, 1.0], true)
        } else if props.contains("facing=west") {
            SubBox::textured([0.0, sy0, 0.0], [0.5, sy1, 1.0], true)
        } else {
            SubBox::textured([0.5, sy0, 0.0], [1.0, sy1, 1.0], true)
        };
        return (vec![slab, step], false);
    }
    if base.ends_with("_pane") || base.ends_with("_bars") {
        let mut boxes = vec![SubBox::textured([0.44, 0.0, 0.44], [0.56, 1.0, 0.56], true)];
        if props.contains("north=true") {
            boxes.push(SubBox::textured([0.44, 0.0, 0.0], [0.56, 1.0, 0.44], true));
        }
        if props.contains("south=true") {
            boxes.push(SubBox::textured([0.44, 0.0, 0.56], [0.56, 1.0, 1.0], true));
        }
        if props.contains("west=true") {
            boxes.push(SubBox::textured([0.0, 0.0, 0.44], [0.44, 1.0, 0.56], true));
        }
        if props.contains("east=true") {
            boxes.push(SubBox::textured([0.56, 0.0, 0.44], [1.0, 1.0, 0.56], true));
        }
        return (boxes, false);
    }
    if base.ends_with("_fence") {
        let mut boxes = vec![SubBox::textured([0.38, 0.0, 0.38], [0.62, 1.0, 0.62], true)];
        if props.contains("north=true") {
            boxes.push(SubBox::textured(
                [0.44, 0.36, 0.0],
                [0.56, 0.88, 0.38],
                true,
            ));
        }
        if props.contains("south=true") {
            boxes.push(SubBox::textured(
                [0.44, 0.36, 0.62],
                [0.56, 0.88, 1.0],
                true,
            ));
        }
        if props.contains("west=true") {
            boxes.push(SubBox::textured(
                [0.0, 0.36, 0.44],
                [0.38, 0.88, 0.56],
                true,
            ));
        }
        if props.contains("east=true") {
            boxes.push(SubBox::textured(
                [0.62, 0.36, 0.44],
                [1.0, 0.88, 0.56],
                true,
            ));
        }
        return (boxes, false);
    }
    if base.ends_with("_wall") {
        let mut boxes = vec![SubBox::textured([0.26, 0.0, 0.26], [0.74, 1.0, 0.74], true)];
        if props.contains("north=low") || props.contains("north=tall") {
            boxes.push(SubBox::textured([0.32, 0.0, 0.0], [0.68, 0.85, 0.26], true));
        }
        if props.contains("south=low") || props.contains("south=tall") {
            boxes.push(SubBox::textured([0.32, 0.0, 0.74], [0.68, 0.85, 1.0], true));
        }
        if props.contains("west=low") || props.contains("west=tall") {
            boxes.push(SubBox::textured([0.0, 0.0, 0.32], [0.26, 0.85, 0.68], true));
        }
        if props.contains("east=low") || props.contains("east=tall") {
            boxes.push(SubBox::textured([0.74, 0.0, 0.32], [1.0, 0.85, 0.68], true));
        }
        return (boxes, false);
    }
    if base.ends_with("_door") {
        let (bmin, bmax) = if props.contains("facing=north") {
            ([0.0, 0.0, 0.82], [1.0, 1.0, 1.0])
        } else if props.contains("facing=south") {
            ([0.0, 0.0, 0.0], [1.0, 1.0, 0.18])
        } else if props.contains("facing=west") {
            ([0.82, 0.0, 0.0], [1.0, 1.0, 1.0])
        } else {
            ([0.0, 0.0, 0.0], [0.18, 1.0, 1.0])
        };
        return (vec![SubBox::textured(bmin, bmax, true)], false);
    }
    if base.ends_with("_trapdoor") {
        let (bmin, bmax) = if props.contains("open=true") {
            if props.contains("facing=north") {
                ([0.0, 0.0, 0.82], [1.0, 1.0, 1.0])
            } else if props.contains("facing=south") {
                ([0.0, 0.0, 0.0], [1.0, 1.0, 0.18])
            } else if props.contains("facing=west") {
                ([0.82, 0.0, 0.0], [1.0, 1.0, 1.0])
            } else {
                ([0.0, 0.0, 0.0], [0.18, 1.0, 1.0])
            }
        } else if props.contains("half=top") {
            ([0.0, 0.82, 0.0], [1.0, 1.0, 1.0])
        } else {
            ([0.0, 0.0, 0.0], [1.0, 0.18, 1.0])
        };
        return (vec![SubBox::textured(bmin, bmax, true)], false);
    }
    (
        vec![SubBox::textured([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], false)],
        true,
    )
}

fn is_small_plant(base: &str) -> bool {
    if base.ends_with("_block") || base.ends_with("_leaves") || base == "minecraft:mushroom_stem" {
        return false;
    }

    (base.contains("grass") && !base.contains("grass_block"))
        || base.contains("fern")
        || base.contains("poppy")
        || base.contains("dandelion")
        || base.contains("daisy")
        || base.contains("cornflower")
        || base.contains("tulip")
        || base.contains("bluet")
        || base.contains("allium")
        || base.contains("orchid")
        || base.contains("lily_of_the_valley")
        || base.contains("flower")
        || base.contains("sapling")
        || base.contains("mushroom")
        || base.contains("petals")
        || base.contains("seagrass")
        || base.contains("kelp")
        || base == "minecraft:sugar_cane"
        || base == "minecraft:dead_bush"
        || base == "minecraft:bush"
        || base == "minecraft:firefly_bush"
        || base == "minecraft:leaf_litter"
        || base == "minecraft:glow_lichen"
        || base == "minecraft:pointed_dripstone"
        || base == "minecraft:sulfur_spike"
        || (base.contains("azalea") && !base.contains("leaves"))
}

fn is_full_opaque_occluder(full_name: &str) -> bool {
    let base = full_name.split('[').next().unwrap_or(full_name);
    if base == "minecraft:air"
        || base == "minecraft:water"
        || base == "minecraft:vine"
        || matches!(base, "minecraft:ice_crystal" | "minecraft:icicle")
        || base.ends_with("_sign")
        || base.ends_with("_shelf")
        || base.ends_with("_chain")
        || base == "minecraft:lily_pad"
        || base == "minecraft:snow"
        || base == "minecraft:flower_pot"
        || base == "minecraft:decorated_pot"
        || base == "minecraft:chest"
        || base == "minecraft:trapped_chest"
        || base == "minecraft:ender_chest"
        || base == "minecraft:lectern"
        || base == "minecraft:grindstone"
        || base == "minecraft:stonecutter"
        || base == "minecraft:brewing_stand"
        || base == "minecraft:cauldron"
        || base == "minecraft:water_cauldron"
        || base == "minecraft:anvil"
        || base == "minecraft:chipped_anvil"
        || base == "minecraft:damaged_anvil"
        || base.starts_with("minecraft:potted_")
        || is_small_plant(base)
        || base.contains("glass")
        || base.contains("leaves")
        || crate::core::voxel::is_lantern(base)
        || base.ends_with("torch")
        || base.ends_with("_bed")
        || base.ends_with("_candle")
        || base.ends_with("_stairs")
        || base.ends_with("_slab")
        || base.ends_with("_pane")
        || base.ends_with("_bars")
        || base.ends_with("_fence")
        || base.ends_with("_wall")
        || base.ends_with("_door")
        || base.ends_with("_trapdoor")
        || base.ends_with("_carpet")
        || base.ends_with("_pressure_plate")
        || base.ends_with("campfire")
    {
        return false;
    }
    true
}

pub struct PreviewCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub show_grid: bool,
    pub show_edges: bool,
    pub use_textures: bool,
}

impl Default for PreviewCamera {
    fn default() -> Self {
        Self {
            yaw: 0.65,
            pitch: 0.44,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            show_grid: true,
            show_edges: false,
            use_textures: true,
        }
    }
}

pub fn draw_preview(
    ui: &mut Ui,
    mesh: &PreviewMesh,
    gpu: Option<&GpuPreview>,
    atlas: &TextureAtlas,
    cam: &mut PreviewCamera,
    fade_alpha: f32,
    is_compiling: bool,
    progress: f32,
) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    if response.double_clicked() {
        let keep_tex = cam.use_textures;
        let keep_grid = cam.show_grid;
        let keep_edges = cam.show_edges;
        *cam = PreviewCamera::default();
        cam.use_textures = keep_tex;
        cam.show_grid = keep_grid;
        cam.show_edges = keep_edges;
    }
    if response.dragged_by(egui::PointerButton::Primary) {
        let delta = response.drag_delta();
        cam.yaw -= delta.x * 0.01;
        cam.pitch = (cam.pitch + delta.y * 0.01).clamp(-1.45, 1.45);
    }
    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let delta = response.drag_delta();
        cam.pan_x += delta.x;
        cam.pan_y += delta.y;
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.01 {
            cam.zoom = (cam.zoom * (1.0 + scroll * 0.002)).clamp(0.2, 8.0);
        }
    }

    // Calm warm-graphite backdrop.
    let painter = ui.painter_at(rect);
    let mut bg = Mesh::default();
    let top_col = Color32::from_rgb(24, 27, 33);
    let bot_col = Color32::from_rgb(33, 37, 45);
    bg.vertices.push(Vertex {
        pos: rect.left_top(),
        uv: Pos2::ZERO,
        color: top_col,
    });
    bg.vertices.push(Vertex {
        pos: rect.right_top(),
        uv: Pos2::ZERO,
        color: top_col,
    });
    bg.vertices.push(Vertex {
        pos: rect.right_bottom(),
        uv: Pos2::ZERO,
        color: bot_col,
    });
    bg.vertices.push(Vertex {
        pos: rect.left_bottom(),
        uv: Pos2::ZERO,
        color: bot_col,
    });
    bg.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(bg));

    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();
    let view_dir = [sy * cp, sp, cy * cp];
    let right = [cy, 0.0, -sy];
    let up = [-sy * sp, cp, -cy * sp];
    let scale = (rect.width().min(rect.height()) * 0.44 / mesh.radius) * cam.zoom;
    let screen_cx = rect.center().x + cam.pan_x;
    let screen_cy = rect.center().y + cam.pan_y;
    let project = |p: [f32; 3]| -> Pos2 {
        let sx = p[0] * right[0] + p[1] * right[1] + p[2] * right[2];
        let sy_p = p[0] * up[0] + p[1] * up[1] + p[2] * up[2];
        Pos2::new(screen_cx + sx * scale, screen_cy - sy_p * scale)
    };

    if cam.show_grid && !mesh.faces.is_empty() {
        let step = if mesh.grid_extent > 24 { 4 } else { 2 };
        let ext = (mesh.grid_extent / step) * step;
        let gy = mesh.grid_y;
        let grid_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(150, 160, 178, 22));
        let mut g = -ext;
        while g <= ext {
            let f = g as f32;
            let e = ext as f32;
            painter.line_segment([project([-e, gy, f]), project([e, gy, f])], grid_stroke);
            painter.line_segment([project([f, gy, -e]), project([f, gy, e])], grid_stroke);
            g += step;
        }
    }

    if mesh.faces.is_empty() && !is_compiling {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Press Ctrl+Enter to build a schematic",
            FontId::monospace(13.5),
            Color32::from_rgb(128, 134, 146),
        );
    } else if !mesh.faces.is_empty() {
        let dim = if is_compiling {
            0.58
        } else {
            fade_alpha.clamp(0.2, 1.0)
        };
        let count = if let Some(gpu) = gpu {
            gpu.paint(
                &painter,
                rect,
                atlas.texture.id(),
                mesh,
                cam,
                right,
                up,
                view_dir,
                scale,
                dim,
            );
            mesh.faces.len()
        } else {
            let mut projected = Vec::with_capacity(mesh.faces.len() / 2);
            for f in mesh.faces.iter() {
                let dot = f.normal[0] * view_dir[0]
                    + f.normal[1] * view_dir[1]
                    + f.normal[2] * view_dir[2];
                if dot <= -0.02 {
                    continue;
                }
                let depth = f.center[0] * view_dir[0]
                    + f.center[1] * view_dir[1]
                    + f.center[2] * view_dir[2];
                let pts = [
                    project(f.corners[0]),
                    project(f.corners[1]),
                    project(f.corners[2]),
                    project(f.corners[3]),
                ];
                let col = if dim < 0.99 {
                    Color32::from_rgba_unmultiplied(
                        f.color.r(),
                        f.color.g(),
                        f.color.b(),
                        (f.color.a() as f32 * dim) as u8,
                    )
                } else {
                    f.color
                };
                projected.push((depth, pts, f.uv, col));
            }
            projected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut gpu_mesh = Mesh::with_texture(atlas.texture.id());
            gpu_mesh.vertices.reserve(projected.len() * 4);
            gpu_mesh.indices.reserve(projected.len() * 6);
            for &(_, pts, uv, color) in &projected {
                let base = gpu_mesh.vertices.len() as u32;
                let uvs = uv.map(|[u, v]| Pos2::new(u, v));
                for i in 0..4 {
                    gpu_mesh.vertices.push(Vertex {
                        pos: pts[i],
                        uv: uvs[i],
                        color,
                    });
                }
                gpu_mesh.indices.extend_from_slice(&[
                    base,
                    base + 1,
                    base + 2,
                    base,
                    base + 2,
                    base + 3,
                ]);
            }
            painter.add(Shape::mesh(gpu_mesh));
            if cam.show_edges {
                let edge_stroke =
                    Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 32));
                for &(_, pts, _, _) in &projected {
                    painter.add(Shape::closed_line(pts.to_vec(), edge_stroke));
                }
            }
            projected.len()
        };
        let tex_tag = if atlas.lookup.count > 0 && cam.use_textures {
            format!("Textures ({})", atlas.lookup.count)
        } else {
            "Solid colors".to_string()
        };
        let hud = format!(
            "Left drag to orbit   ·   Right drag to pan   ·   Scroll to zoom   ·   {}   ·   {} faces",
            tex_tag, count
        );
        painter.text(
            rect.left_bottom() + egui::vec2(12.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            if rect.width() > 610. {
                hud
            } else {
                "Left drag to orbit   ·   Right drag to pan".into()
            },
            FontId::monospace(11.0),
            Color32::from_rgb(134, 140, 152),
        );
    }

    draw_compass(
        &painter,
        rect.right_top() + egui::vec2(-44.0, 44.0),
        right,
        up,
    );

    if is_compiling {
        let pill_w = 196.0;
        let pill_h = 30.0;
        let pill = Rect::from_min_size(
            rect.left_top() + egui::vec2(12.0, 12.0),
            egui::vec2(pill_w, pill_h),
        );
        painter.rect_filled(
            pill,
            CornerRadius::same(6),
            Color32::from_rgba_unmultiplied(28, 31, 38, 232),
        );
        painter.rect_stroke(
            pill,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, Color32::from_rgb(66, 74, 88)),
            egui::StrokeKind::Inside,
        );

        let bar_margin = 10.0;
        let bar_rect = Rect::from_min_size(
            pill.left_top() + egui::vec2(bar_margin, pill_h - 8.0),
            egui::vec2(pill_w - bar_margin * 2.0, 3.0),
        );
        painter.rect_filled(
            bar_rect,
            CornerRadius::same(2),
            Color32::from_rgb(44, 49, 58),
        );

        let pct = progress.clamp(0.0, 1.0);
        let fill_w = bar_rect.width() * pct;
        if fill_w > 0.5 {
            let fill_rect =
                Rect::from_min_size(bar_rect.left_top(), egui::vec2(fill_w, bar_rect.height()));
            painter.rect_filled(
                fill_rect,
                CornerRadius::same(2),
                Color32::from_rgb(92, 142, 196),
            );
        }

        let pct_text = format!("Building {}%", (pct * 100.0) as i32);
        painter.text(
            Pos2::new(pill.center().x, pill.center().y - 3.0),
            egui::Align2::CENTER_CENTER,
            pct_text,
            FontId::monospace(11.5),
            Color32::from_rgb(214, 219, 228),
        );
    }
}

fn draw_compass(painter: &egui::Painter, origin: Pos2, right: [f32; 3], up: [f32; 3]) {
    let axes: [([f32; 3], &str, Color32); 5] = [
        ([1.0, 0.0, 0.0], "E", Color32::from_rgb(198, 108, 108)),
        ([-1.0, 0.0, 0.0], "W", Color32::from_rgb(138, 96, 98)),
        ([0.0, 0.0, 1.0], "S", Color32::from_rgb(112, 154, 202)),
        ([0.0, 0.0, -1.0], "N", Color32::from_rgb(154, 188, 222)),
        ([0.0, 1.0, 0.0], "Y", Color32::from_rgb(122, 178, 128)),
    ];
    let len = 20.0_f32;
    painter.circle_filled(
        origin,
        30.0,
        Color32::from_rgba_unmultiplied(24, 27, 33, 205),
    );
    painter.circle_stroke(
        origin,
        30.0,
        Stroke::new(1.0_f32, Color32::from_rgb(50, 56, 66)),
    );
    for (dir, label, col) in axes {
        let sx = dir[0] * right[0] + dir[1] * right[1] + dir[2] * right[2];
        let sy = dir[0] * up[0] + dir[1] * up[1] + dir[2] * up[2];
        let tip = Pos2::new(origin.x + sx * len, origin.y - sy * len);
        painter.line_segment([origin, tip], Stroke::new(1.3_f32, col));
        painter.text(
            Pos2::new(origin.x + sx * (len + 7.0), origin.y - sy * (len + 7.0)),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::monospace(10.0),
            col,
        );
    }
}

fn shade_color(c: Color32, factor: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.g() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.b() as f32 * factor).clamp(0.0, 255.0) as u8,
        c.a(),
    )
}

fn block_color(name: &str, is_top_face: bool) -> Color32 {
    let name = crate::core::voxel::base_block_id(name);
    if name.contains("packed_ice") {
        return Color32::from_rgb(125, 178, 232);
    }
    if name.contains("brittle_ice") {
        return Color32::from_rgb(154, 209, 224);
    }
    if name.contains("polished_calcite") {
        return Color32::from_rgb(207, 204, 198);
    }
    if name.contains("poplar") {
        return if name.contains("log") {
            Color32::from_rgb(105, 78, 60)
        } else if name.contains("red_poplar") {
            Color32::from_rgb(167, 63, 42)
        } else if name.contains("orange_poplar") {
            Color32::from_rgb(216, 113, 42)
        } else {
            Color32::from_rgb(213, 168, 92)
        };
    }
    if name == "minecraft:water" {
        return Color32::from_rgba_unmultiplied(64, 122, 192, 180);
    }
    if name.contains("glass") {
        return Color32::from_rgba_unmultiplied(172, 202, 218, 160);
    }
    if name.contains("sea_lantern") {
        return Color32::from_rgb(176, 214, 208);
    }
    if name.contains("grass_block") {
        return if is_top_face {
            Color32::from_rgb(106, 152, 78)
        } else {
            Color32::from_rgb(124, 92, 66)
        };
    }
    if name.contains("cherry_leaves") {
        return Color32::from_rgb(222, 168, 186);
    }
    if name.contains("cherry") {
        return Color32::from_rgb(206, 156, 152);
    }
    if name.contains("mangrove") {
        return Color32::from_rgb(118, 56, 52);
    }
    if name.contains("crimson") {
        return Color32::from_rgb(116, 52, 72);
    }
    if name.contains("warped") {
        return Color32::from_rgb(56, 124, 118);
    }
    if name.contains("pale_oak") {
        return Color32::from_rgb(204, 198, 190);
    }
    if name.contains("bamboo") {
        return Color32::from_rgb(186, 166, 92);
    }
    if name.contains("poppy")
        || name.contains("red_wool")
        || name.contains("red_carpet")
        || name.contains("red_bed")
    {
        return Color32::from_rgb(188, 68, 62);
    }
    if name.contains("blue_wool")
        || name.contains("blue_carpet")
        || name.contains("blue_bed")
        || name.contains("cornflower")
    {
        return Color32::from_rgb(76, 112, 184);
    }
    if name.contains("dandelion") {
        return Color32::from_rgb(224, 196, 72);
    }
    if name.contains("daisy") || name.contains("lily_of_the_valley") {
        return Color32::from_rgb(228, 230, 224);
    }
    if name.contains("spruce_leaves") {
        return Color32::from_rgb(66, 98, 66);
    }
    if name.contains("vine")
        || name.contains("leaves")
        || name.contains("moss_block")
        || name.contains("grass")
        || name.contains("fern")
        || name.contains("sugar_cane")
        || name.contains("seagrass")
        || name.contains("kelp")
    {
        return Color32::from_rgb(82, 128, 64);
    }
    if name.contains("white_terracotta") {
        return Color32::from_rgb(204, 174, 158);
    }
    if name.contains("terracotta") {
        return Color32::from_rgb(156, 102, 82);
    }
    if name.contains("mossy") {
        return Color32::from_rgb(108, 126, 98);
    }
    if name.contains("deepslate") || name.contains("blackstone") || name.contains("basalt") {
        return Color32::from_rgb(70, 74, 82);
    }
    if name.contains("dark_oak") {
        return Color32::from_rgb(68, 48, 28);
    }
    if name.contains("spruce") {
        return Color32::from_rgb(116, 86, 56);
    }
    if name.contains("birch") {
        return Color32::from_rgb(202, 188, 144);
    }
    if name.contains("oak") || name.contains("barrel") {
        return Color32::from_rgb(152, 122, 80);
    }
    if name.contains("calcite")
        || name.contains("white_")
        || name.contains("quartz")
        || name.contains("diorite")
        || name.contains("snow")
    {
        return Color32::from_rgb(218, 216, 210);
    }
    if name.contains("brick")
        && !name.contains("stone")
        && !name.contains("deepslate")
        && !name.contains("mud")
    {
        return Color32::from_rgb(150, 92, 74);
    }
    if name.contains("mud_brick") {
        return Color32::from_rgb(142, 114, 90);
    }
    if name.contains("prismarine") {
        return Color32::from_rgb(88, 142, 134);
    }
    if name.contains("copper") && name.contains("oxidized") {
        return Color32::from_rgb(86, 152, 128);
    }
    if name.contains("copper") {
        return Color32::from_rgb(174, 108, 80);
    }
    if name.contains("lantern")
        || name.contains("glowstone")
        || name.contains("gold")
        || name.contains("hay")
        || name.contains("torch")
    {
        return Color32::from_rgb(220, 184, 82);
    }
    if name.contains("red_sand") {
        return Color32::from_rgb(184, 118, 72);
    }
    if name.contains("sand") {
        return Color32::from_rgb(210, 198, 154);
    }
    if name.contains("gravel") {
        return Color32::from_rgb(136, 132, 130);
    }
    if name.contains("dirt") || name.contains("mud") {
        return Color32::from_rgb(120, 88, 64);
    }
    if name.contains("stone")
        || name.contains("cobble")
        || name.contains("andesite")
        || name.contains("tuff")
    {
        return Color32::from_rgb(134, 136, 140);
    }
    Color32::from_rgb(156, 148, 142)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_uses_release_geometry() {
        assert_eq!(block_boxes("minecraft:snow[layers=5]").0[0].max[1], 0.625);
        assert_eq!(block_boxes("minecraft:iron_chain[axis=x]").0[0].max[0], 1.0);
        assert!(block_boxes("minecraft:sea_lantern").1);
        assert_eq!(
            block_boxes("minecraft:ice_crystal[facing=down]").0[0].max[1],
            1.0
        );
        assert_eq!(
            block_color("minecraft:calcite_stairs[waterlogged=false]", false),
            block_color("minecraft:calcite_stairs", false)
        );
        let out =
            crate::script::dsl::eval_script(crate::script::prompt::DEFAULT_SCRIPT, None).unwrap();
        let mesh = PreviewMesh::from_grid(&out.grid, &AtlasLookup::empty(), false);
        assert!(!mesh.faces.is_empty());
    }
}
