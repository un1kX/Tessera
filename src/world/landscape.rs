use std::collections::BTreeMap;

use crate::core::noise::{fbm2, fbm3, hash3_f64};
use crate::core::palette::Palette;
use crate::core::voxel::{
    Facing, Region, VoxelGrid, WATER_ID, base_block_id, orient_stair, stair_to_slab,
    stair_to_solid, with_props,
};
use crate::world::architecture::{normalize_color, normalize_wood_prefix};

#[allow(clippy::too_many_arguments)]
pub fn terrain(
    grid: &mut VoxelGrid,
    x0: i32,
    z0: i32,
    w: i32,
    d: i32,
    base_y: i32,
    amp: f64,
    scale: f64,
    seed: u32,
    water_level: Option<i32>,
    surface: &Palette,
    sub: &Palette,
    stone: &Palette,
    beach: Option<&Palette>,
) -> Region {
    let floor_y = base_y - (amp.ceil() as i32) - 5;
    let mut max_y = base_y;

    for dz in 0..d.max(1) {
        for dx in 0..w.max(1) {
            let (x, z) = (x0 + dx, z0 + dz);
            let n = fbm2(x as f64 * scale, z as f64 * scale, seed);
            let h = base_y + ((n - 0.5) * 2.0 * amp).round() as i32;
            max_y = max_y.max(h);

            for y in floor_y..=h {
                let block = if y == h {
                    if let (Some(wl), Some(bpal)) = (water_level, beach) {
                        if h <= wl + 1 {
                            bpal.sample(x, y, z, floor_y, h)
                        } else {
                            surface.sample(x, y, z, floor_y, h)
                        }
                    } else {
                        surface.sample(x, y, z, floor_y, h)
                    }
                } else if y >= h - 3 {
                    sub.sample(x, y, z, floor_y, h)
                } else {
                    stone.sample(x, y, z, floor_y, h)
                };
                grid.set(x, y, z, block);
            }
            grid.record_terrain_height(x, z, h);

            if let Some(wl) = water_level {
                max_y = max_y.max(wl);
                if h < wl {
                    for y in (h + 1)..=wl {
                        grid.set_id(x, y, z, WATER_ID);
                    }
                    decorate_water_column(grid, x, h, z, wl, seed);
                }
            }
        }
    }

    Region {
        min_x: x0,
        max_x: x0 + w.max(1) - 1,
        min_y: floor_y,
        max_y,
        min_z: z0,
        max_z: z0 + d.max(1) - 1,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn flatten_pad(
    grid: &mut VoxelGrid,
    x0: i32,
    z0: i32,
    w: i32,
    d: i32,
    target_y: Option<i32>,
    margin: i32,
    surface: &Palette,
    sub: &Palette,
    stone: &Palette,
) -> Region {
    let x1 = x0 + w.max(1) - 1;
    let z1 = z0 + d.max(1) - 1;
    let m = margin.max(2);

    let mut max_nearby_water: Option<i32> = None;
    for z in (z0 - m)..=(z1 + m) {
        for x in (x0 - m)..=(x1 + m) {
            if let Some(wy) = grid.water_level_at(x, z) {
                max_nearby_water = Some(max_nearby_water.map_or(wy, |cur| cur.max(wy)));
            }
        }
    }

    let ty = target_y.unwrap_or_else(|| {
        let mut samples = [
            grid.height_at(x0, z0),
            grid.height_at(x1, z0),
            grid.height_at(x0, z1),
            grid.height_at(x1, z1),
            grid.height_at((x0 + x1) / 2, (z0 + z1) / 2),
        ];
        samples.sort_unstable();
        let median = samples[2];
        if let Some(wy) = max_nearby_water {
            median.max(wy + 2)
        } else {
            median
        }
    });

    let bx0 = x0 - m;
    let bz0 = z0 - m;
    let bw = (x1 - x0 + 1 + m * 2) as usize;
    let bd = (z1 - z0 + 1 + m * 2) as usize;
    let mut orig_h = vec![ty; bw * bd];
    let mut desired = vec![ty as f64; bw * bd];

    for iz in 0..bd {
        for ix in 0..bw {
            let (x, z) = (bx0 + ix as i32, bz0 + iz as i32);
            let cur_h = grid.height_at(x, z);
            orig_h[iz * bw + ix] = cur_h;

            let dx = if x < x0 {
                x0 - x
            } else if x > x1 {
                x - x1
            } else {
                0
            };
            let dz = if z < z0 {
                z0 - z
            } else if z > z1 {
                z - z1
            } else {
                0
            };
            let dist = ((dx * dx + dz * dz) as f64).sqrt();
            let t = (dist / m as f64).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            desired[iz * bw + ix] = ty as f64 * (1.0 - smooth) + cur_h as f64 * smooth;
        }
    }

    let mut smoothed = desired;
    for _ in 0..2 {
        let prev = smoothed.clone();
        for iz in 1..(bd - 1) {
            for ix in 1..(bw - 1) {
                let (x, z) = (bx0 + ix as i32, bz0 + iz as i32);
                if x >= x0 && x <= x1 && z >= z0 && z <= z1 {
                    continue;
                }
                let mut sum = 0.0;
                for oz in -1i32..=1 {
                    for ox in -1i32..=1 {
                        sum += prev[(iz as i32 + oz) as usize * bw + (ix as i32 + ox) as usize];
                    }
                }
                smoothed[iz * bw + ix] = sum / 9.0;
            }
        }
    }

    for iz in 0..bd {
        for ix in 0..bw {
            let (x, z) = (bx0 + ix as i32, bz0 + iz as i32);
            let dx = if x < x0 {
                x0 - x
            } else if x > x1 {
                x - x1
            } else {
                0
            };
            let dz = if z < z0 {
                z0 - z
            } else if z > z1 {
                z - z1
            } else {
                0
            };
            let in_core = dx == 0 && dz == 0;
            if ((dx * dx + dz * dz) as f64).sqrt() > m as f64 {
                continue;
            }
            if !in_core && (grid.water_level_at(x, z).is_some() || grid.is_building_col(x, z)) {
                continue;
            }

            let cur_h = orig_h[iz * bw + ix];
            let target = smoothed[iz * bw + ix].round() as i32;

            let clear_top = cur_h.max(target) + 8;
            for y in (target + 1)..=clear_top {
                grid.clear(x, y, z);
            }
            let fill_bot = cur_h.min(target - 5);
            for y in fill_bot..=target {
                let b = if y == target {
                    surface.sample(x, y, z, fill_bot, target)
                } else if y >= target - 2 {
                    sub.sample(x, y, z, fill_bot, target)
                } else {
                    stone.sample(x, y, z, fill_bot, target)
                };
                grid.set(x, y, z, b);
            }
            grid.record_terrain_height(x, z, target);
        }
    }

    Region {
        min_x: x0,
        max_x: x1,
        min_y: ty,
        max_y: ty,
        min_z: z0,
        max_z: z1,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn plaza(
    grid: &mut VoxelGrid,
    cx: i32,
    cz: i32,
    radius: f64,
    target_y: Option<i32>,
    margin: i32,
    mat: &Palette,
    border: Option<&Palette>,
) -> Region {
    let rad = radius.max(3.0);
    let m = margin.max(2);
    let r_core = rad.ceil() as i32;
    let r_tot = (rad + m as f64).ceil() as i32;

    let mut max_nearby_water: Option<i32> = None;
    for dz in -r_tot..=r_tot {
        for dx in -r_tot..=r_tot {
            if let Some(wy) = grid.water_level_at(cx + dx, cz + dz) {
                max_nearby_water = Some(max_nearby_water.map_or(wy, |cur| cur.max(wy)));
            }
        }
    }

    let ty = target_y.unwrap_or_else(|| {
        let mut samples = [
            grid.height_at(cx, cz),
            grid.height_at(cx + r_core / 2, cz),
            grid.height_at(cx - r_core / 2, cz),
            grid.height_at(cx, cz + r_core / 2),
            grid.height_at(cx, cz - r_core / 2),
        ];
        samples.sort_unstable();
        let median = samples[2];
        if let Some(wy) = max_nearby_water {
            median.max(wy + 1)
        } else {
            median
        }
    });

    let dirt_id = grid.intern("minecraft:dirt");
    let stone_id = grid.intern("minecraft:stone");
    let grass_id = grid.intern("minecraft:grass_block");
    let coarse_id = grid.intern("minecraft:coarse_dirt");
    let path_id = grid.intern("minecraft:dirt_path");

    for dz in -r_tot..=r_tot {
        for dx in -r_tot..=r_tot {
            let dist = ((dx * dx + dz * dz) as f64).sqrt();
            if dist > rad + m as f64 {
                continue;
            }
            let (x, z) = (cx + dx, cz + dz);
            if grid.water_level_at(x, z).is_some() || grid.is_building_col(x, z) {
                continue;
            }
            let cur_h = grid.height_at(x, z);
            let target = if dist <= rad {
                ty
            } else {
                let t = ((dist - rad) / m as f64).clamp(0.0, 1.0);
                let smooth = t * t * (3.0 - 2.0 * t);
                (ty as f64 * (1.0 - smooth) + cur_h as f64 * smooth).round() as i32
            };

            let clear_top = cur_h.max(target) + 6;
            for y in (target + 1)..=clear_top {
                grid.clear(x, y, z);
            }
            let fill_bot = cur_h.min(target - 4);
            for y in fill_bot..target {
                grid.set_id(x, y, z, if y >= target - 2 { dirt_id } else { stone_id });
            }

            if dist <= rad {
                if let Some(bpal) = border {
                    if dist >= rad - 1.15 {
                        let b = bpal.sample(x, target, z, target, target);
                        grid.set(x, target, z, b);
                    } else {
                        let b = mat.sample(x, target, z, target, target);
                        grid.set(x, target, z, b);
                    }
                } else {
                    let b = mat.sample(x, target, z, target, target);
                    grid.set(x, target, z, b);
                }
            } else if dist <= rad + 1.35 {
                let h = hash3_f64(x, target, z, 67);
                let id = if h < 0.3 {
                    path_id
                } else if h < 0.55 {
                    coarse_id
                } else {
                    grass_id
                };
                grid.set_id(x, target, z, id);
            } else {
                grid.set_id(x, target, z, grass_id);
            }
            grid.record_terrain_height(x, z, target);
        }
    }

    Region {
        min_x: cx - r_core,
        max_x: cx + r_core,
        min_y: ty,
        max_y: ty,
        min_z: cz - r_core,
        max_z: cz + r_core,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn river(
    grid: &mut VoxelGrid,
    points: &[(i32, i32)],
    width: f64,
    depth: i32,
    water_y: i32,
    bed: &Palette,
    bank: &Palette,
    seed: u32,
) {
    if points.len() < 2 {
        return;
    }

    let half_w = (width * 0.5).max(2.0);
    let bank_w = half_w + 4.0;
    let r_i = (bank_w + 2.0).ceil() as i32;
    let d_max = depth.max(2) as f64;

    let spline = sample_catmull_rom(points, 1.8);
    let mut dist_map: BTreeMap<(i32, i32), f64> = BTreeMap::new();

    for &(cx, cz) in &spline {
        let icx = cx.round() as i32;
        let icz = cz.round() as i32;
        for dz in -r_i..=r_i {
            for dx in -r_i..=r_i {
                let (x, z) = (icx + dx, icz + dz);
                let d2 = (x as f64 - cx).powi(2) + (z as f64 - cz).powi(2);
                dist_map
                    .entry((x, z))
                    .and_modify(|cur| {
                        if d2 < *cur {
                            *cur = d2;
                        }
                    })
                    .or_insert(d2);
            }
        }
    }

    let stone_id = grid.intern("minecraft:stone");
    let dirt_id = grid.intern("minecraft:dirt");
    let clay_id = grid.intern("minecraft:clay");
    let moss_id = grid.intern("minecraft:moss_block");
    let grass_id = grid.intern("minecraft:grass_block");
    let cane_id = grid.intern("minecraft:sugar_cane");

    let mut water_cols: Vec<(i32, i32, i32)> = Vec::new();
    let mut cane_candidates: Vec<(i32, i32)> = Vec::new();

    for ((x, z), d2) in dist_map {
        if grid.is_building_col(x, z) {
            continue;
        }
        let dist = d2.sqrt();
        let wobble = (fbm2(x as f64 * 0.11, z as f64 * 0.11, seed) - 0.5) * 1.6;
        let eff_d = (dist + wobble).max(0.0);
        // Carve only existing columns. The end caps can extend beyond the map.
        let Some(cur_h) = grid.height_at_opt(x, z) else {
            continue;
        };
        let clear_top = cur_h.max(water_y) + 6;

        if eff_d <= half_w {
            let norm = (eff_d / half_w).clamp(0.0, 1.0);
            let bed_y = water_y - ((1.0 - norm * norm) * d_max).ceil().max(1.0) as i32;

            for y in (water_y + 1)..=clear_top {
                grid.clear(x, y, z);
            }
            for y in (bed_y + 1)..=water_y {
                grid.set_id(x, y, z, WATER_ID);
            }
            if hash3_f64(x, bed_y, z, seed.wrapping_add(5)) < 0.22 {
                grid.set_id(x, bed_y, z, clay_id);
            } else {
                let b = bed.sample(x, bed_y, z, bed_y - 2, water_y);
                grid.set(x, bed_y, z, b);
            }
            grid.set_id(x, bed_y - 1, z, stone_id);
            grid.set_id(x, bed_y - 2, z, stone_id);
            grid.record_terrain_height(x, z, bed_y);
            water_cols.push((x, bed_y, z));
        } else if eff_d <= bank_w {
            let t = ((eff_d - half_w) / (bank_w - half_w)).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            let outer_h = cur_h.max(water_y);
            let target = (water_y as f64 * (1.0 - smooth) + outer_h as f64 * smooth).round() as i32;

            for y in (target + 1)..=clear_top {
                grid.clear(x, y, z);
            }
            let fill_bot = cur_h.min(target - 3);
            for y in fill_bot..target {
                grid.set_id(x, y, z, dirt_id);
            }
            let cane_soil = if eff_d <= half_w + 1.6 {
                if hash3_f64(x, target, z, seed.wrapping_add(17)) < 0.35 {
                    grid.set_id(x, target, z, moss_id);
                    true
                } else {
                    let b = bank.sample(x, target, z, water_y, target);
                    let base = base_block_id(b);
                    let valid = is_soil_block(base)
                        || base == "minecraft:sand"
                        || base == "minecraft:red_sand"
                        || base == "sand"
                        || base == "red_sand";
                    grid.set(x, target, z, b);
                    valid
                }
            } else {
                grid.set_id(x, target, z, grass_id);
                true
            };
            grid.record_terrain_height(x, z, target);

            if target == water_y && cane_soil && eff_d <= half_w + 1.35 {
                cane_candidates.push((x, z));
            }
        }
    }

    for (x, bed_y, z) in water_cols {
        decorate_water_column(grid, x, bed_y, z, water_y, seed);
    }

    for (x, z) in cane_candidates {
        if hash3_f64(x, water_y + 1, z, seed.wrapping_add(31)) >= 0.14 {
            continue;
        }
        let has_adj_water = grid.get_id(x + 1, water_y, z) == WATER_ID
            || grid.get_id(x - 1, water_y, z) == WATER_ID
            || grid.get_id(x, water_y, z + 1) == WATER_ID
            || grid.get_id(x, water_y, z - 1) == WATER_ID;
        if has_adj_water && grid.is_air(x, water_y + 1, z) && grid.is_air(x, water_y + 2, z) {
            grid.set_id(x, water_y + 1, z, cane_id);
            grid.set_id(x, water_y + 2, z, cane_id);
        }
    }
}

fn decorate_water_column(
    grid: &mut VoxelGrid,
    x: i32,
    bed_y: i32,
    z: i32,
    water_y: i32,
    seed: u32,
) {
    let depth = water_y - bed_y;
    if depth <= 0 {
        return;
    }
    let h = hash3_f64(x, bed_y, z, seed.wrapping_add(503));
    if depth >= 3 && h < 0.14 {
        let kelp_h = (depth - 1).min(3);
        for dy in 1..kelp_h {
            grid.set(x, bed_y + dy, z, "minecraft:kelp_plant");
        }
        grid.set(x, bed_y + kelp_h, z, "minecraft:kelp");
    } else if h < 0.42 {
        grid.set(x, bed_y + 1, z, "minecraft:seagrass");
    }
    if hash3_f64(x, water_y + 1, z, seed.wrapping_add(811)) < 0.045
        && grid.is_air(x, water_y + 1, z)
    {
        grid.set(x, water_y + 1, z, "minecraft:lily_pad");
    }
}

#[allow(clippy::too_many_arguments)]
pub fn mountain(
    grid: &mut VoxelGrid,
    cx: i32,
    cz: i32,
    radius: f64,
    base_y: i32,
    peak_h: f64,
    stone: &Palette,
    surface: Option<&Palette>,
    snow_y: Option<i32>,
    seed: u32,
) -> Region {
    let radius = radius.max(1.0);
    let r_i = radius.ceil() as i32;
    let size = (r_i * 2 + 1) as usize;
    let mut heights = vec![base_y; size * size];
    let mut max_y = base_y;

    for dz in -r_i..=r_i {
        for dx in -r_i..=r_i {
            let (x, z) = (cx + dx, cz + dz);
            let wx = (fbm2(x as f64 * 0.055, z as f64 * 0.055, seed) - 0.5) * radius * 0.48;
            let wz = (fbm2(x as f64 * 0.055, z as f64 * 0.055, seed.wrapping_add(73)) - 0.5)
                * radius
                * 0.48;
            let dist =
                (((dx as f64 + wx).powi(2) + (dz as f64 + wz).powi(2)).sqrt() / radius).min(1.0);
            if dist >= 1.0 {
                continue;
            }
            let envelope = (1.0 - dist * dist).powf(2.1);
            let n = fbm2(x as f64 * 0.065, z as f64 * 0.065, seed.wrapping_add(211));
            let ridge = 1.0 - (n * 2.0 - 1.0).abs();
            let dh = (envelope * peak_h * (0.45 + 0.65 * ridge)).round() as i32;
            let idx = ((dz + r_i) as usize) * size + (dx + r_i) as usize;
            heights[idx] = base_y + dh;
            max_y = max_y.max(base_y + dh);
        }
    }

    for dz in -r_i..=r_i {
        for dx in -r_i..=r_i {
            let idx = ((dz + r_i) as usize) * size + (dx + r_i) as usize;
            let top_y = heights[idx];
            if top_y <= base_y {
                continue;
            }
            let (x, z) = (cx + dx, cz + dz);
            if grid.is_building_col(x, z) {
                continue;
            }
            let h_l = if dx > -r_i { heights[idx - 1] } else { base_y };
            let h_r = if dx < r_i { heights[idx + 1] } else { base_y };
            let h_u = if dz > -r_i {
                heights[idx - size]
            } else {
                base_y
            };
            let h_d = if dz < r_i {
                heights[idx + size]
            } else {
                base_y
            };
            let slope = (h_r - h_l).abs().max((h_d - h_u).abs());

            let fill_bot = grid
                .terrain_height_at(x, z)
                .map_or(base_y, |ty| ty.min(base_y));

            for y in fill_bot..=top_y {
                let b = if y == top_y {
                    if let Some(sy) = snow_y {
                        if y >= sy && slope <= 3 {
                            "minecraft:snow_block"
                        } else if slope <= 2 {
                            surface.map_or_else(
                                || stone.sample(x, y, z, base_y, top_y),
                                |sp| sp.sample(x, y, z, base_y, top_y),
                            )
                        } else {
                            stone.sample(x, y, z, base_y, top_y)
                        }
                    } else if slope <= 2 {
                        surface.map_or_else(
                            || stone.sample(x, y, z, base_y, top_y),
                            |sp| sp.sample(x, y, z, base_y, top_y),
                        )
                    } else {
                        stone.sample(x, y, z, base_y, top_y)
                    }
                } else {
                    stone.sample(x, y, z, base_y, top_y)
                };
                grid.set(x, y, z, b);
            }
            let prev_h = grid.terrain_height_at(x, z).unwrap_or(i32::MIN);
            if top_y >= prev_h {
                grid.record_terrain_height(x, z, top_y);
            }
        }
    }

    Region {
        min_x: cx - r_i,
        max_x: cx + r_i,
        min_y: base_y,
        max_y,
        min_z: cz - r_i,
        max_z: cz + r_i,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn cave(
    grid: &mut VoxelGrid,
    x1: i32,
    y1: i32,
    z1: i32,
    x2: i32,
    y2: i32,
    z2: i32,
    radius: f64,
    flat_floor: bool,
    seed: u32,
    shell: Option<&Palette>,
    decorate: bool,
) {
    let rad = radius.clamp(2.0, 18.0);
    let shell_thick = 2.4_f64;
    let shell_norm = 1.0 + shell_thick / rad;
    let margin = (rad * 1.35 + shell_thick + 2.0).ceil() as i32;

    let dx = (x2 - x1) as f64;
    let dy = (y2 - y1) as f64;
    let dz = (z2 - z1) as f64;
    let len2 = dx * dx + dy * dy + dz * dz;
    let len = len2.sqrt().max(1.0);

    let min_x = x1.min(x2) - margin;
    let max_x = x1.max(x2) + margin;
    let min_y = y1.min(y2) - margin;
    let max_y = y1.max(y2) + margin;
    let min_z = z1.min(z2) - margin;
    let max_z = z1.max(z2) + margin;

    let default_shell = Palette::Mix {
        entries: vec![
            ("stone".to_string(), 45),
            ("andesite".to_string(), 25),
            ("tuff".to_string(), 20),
            ("cobblestone".to_string(), 10),
        ],
        scale: 0.22,
        seed,
    };
    let shell_pal = shell.unwrap_or(&default_shell);

    let mut carved_cols: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();

    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let apx = (x - x1) as f64;
                let apy = (y - y1) as f64;
                let apz = (z - z1) as f64;

                let raw_t = if len2 < 1e-6 {
                    0.0
                } else {
                    (apx * dx + apy * dy + apz * dz) / len2
                };
                let t = raw_t.clamp(0.0, 1.0);

                let cx = x1 as f64 + dx * t;
                let cy = y1 as f64 + dy * t;
                let cz = z1 as f64 + dz * t;

                let ox = x as f64 - cx;
                let oy = y as f64 - cy;
                let oz = z as f64 - cz;

                let dist = (ox * ox + oz * oz + (oy * 1.15).powi(2)).sqrt() / rad;
                if dist > shell_norm + 0.35 {
                    continue;
                }

                let n =
                    (fbm3(x as f64 * 0.14, y as f64 * 0.14, z as f64 * 0.14, seed) - 0.5) * 0.55;
                let eff = dist + n;
                let floor_y = (cy - rad * 0.45).round() as i32;

                if eff <= 1.0 && (!flat_floor || y >= floor_y) {
                    grid.clear(x, y, z);
                    carved_cols
                        .entry((x, z))
                        .and_modify(|(lo, hi)| {
                            *lo = (*lo).min(y);
                            *hi = (*hi).max(y);
                        })
                        .or_insert((y, y));
                } else if eff <= shell_norm {
                    let in_mouth = len2 >= 1.0 && raw_t <= 0.06 && dist <= 1.15;
                    if in_mouth || grid.is_building_col(x, z) {
                        continue;
                    }
                    let id = grid.get_id(x, y, z);
                    if id == 0 || id == WATER_ID {
                        let b = shell_pal.sample(x, y, z, min_y, max_y);
                        grid.set(x, y, z, b);
                    }
                }
            }
        }
    }

    for (&(x, z), &(carve_min, carve_max)) in &carved_cols {
        let floor_y = carve_min - 1;
        for fy in (floor_y - 1)..=floor_y {
            let id = grid.get_id(x, fy, z);
            if id == 0 || id == WATER_ID {
                let b = shell_pal.sample(x, fy, z, min_y, max_y);
                grid.set(x, fy, z, b);
            }
        }
        grid.record_cave_floor(x, z, floor_y);

        if !decorate {
            continue;
        }

        let h_floor = hash3_f64(x, floor_y, z, seed.wrapping_add(101));
        if h_floor < 0.12 {
            grid.set(x, floor_y, z, "minecraft:moss_block");
            if hash3_f64(x, floor_y + 1, z, seed.wrapping_add(107)) < 0.35
                && grid.is_air(x, floor_y + 1, z)
            {
                grid.set(x, floor_y + 1, z, "minecraft:moss_carpet");
            }
        } else if h_floor < 0.22 {
            grid.set(x, floor_y, z, "minecraft:gravel");
        } else if h_floor < 0.30 && carve_max - carve_min <= 3 && grid.is_air(x, floor_y + 1, z) {
            let sl = if h_floor < 0.26 {
                "minecraft:andesite_slab[type=bottom]"
            } else {
                "minecraft:tuff_slab[type=bottom]"
            };
            grid.set(x, floor_y + 1, z, sl);
        }

        let span_h = carve_max - carve_min + 1;
        let ceil_y = carve_max + 1;
        if span_h >= 4 && !grid.is_air(x, ceil_y, z) {
            let h_ceil = hash3_f64(x, ceil_y, z, seed.wrapping_add(211));
            if h_ceil < 0.06 {
                let drop = if span_h >= 6 && h_ceil < 0.025 { 2 } else { 1 };
                for d in 0..drop {
                    let sy = carve_max - d;
                    if grid.is_air(x, sy, z) {
                        let part = if d == drop - 1 {
                            "minecraft:pointed_dripstone[thickness=tip,vertical_direction=down]"
                        } else {
                            "minecraft:pointed_dripstone[thickness=frustum,vertical_direction=down]"
                        };
                        grid.set(x, sy, z, part);
                    }
                }
            } else if h_ceil < 0.095 {
                grid.set(x, ceil_y, z, "minecraft:moss_block");
            }
        }
    }

    if decorate {
        let light_step = 8.0_f64;
        let count = (len / light_step).floor().max(1.0) as i32;
        for i in 1..=count {
            let t = ((i as f64) * light_step / len).min(0.92);
            let lx = (x1 as f64 + dx * t).round() as i32;
            let lz = (z1 as f64 + dz * t).round() as i32;
            if let Some(&(carve_min, carve_max)) = carved_cols.get(&(lx, lz)) {
                let ceil_y = carve_max + 1;
                if carve_max - carve_min >= 3 && !grid.is_air(lx, ceil_y, lz) {
                    if carve_max - carve_min >= 5 && grid.is_air(lx, carve_max - 1, lz) {
                        grid.set(lx, carve_max, lz, "minecraft:iron_chain[axis=y]");
                        grid.set(lx, carve_max - 1, lz, "minecraft:lantern[hanging=true]");
                    } else if grid.is_air(lx, carve_max, lz) {
                        grid.set(lx, carve_max, lz, "minecraft:lantern[hanging=true]");
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn rock(
    grid: &mut VoxelGrid,
    cx: i32,
    cy: i32,
    cz: i32,
    rx: f64,
    ry: f64,
    rz: f64,
    pal: &Palette,
    seed: u32,
) -> Region {
    let (irx, iry, irz) = (
        (rx * 1.4).ceil() as i32,
        (ry * 1.4).ceil() as i32,
        (rz * 1.4).ceil() as i32,
    );
    let (min_y, max_y) = (cy - iry, cy + iry);

    for dy in -iry..=iry {
        for dz in -irz..=irz {
            for dx in -irx..=irx {
                let nx = dx as f64 / rx.max(0.5);
                let ny = dy as f64 / ry.max(0.5);
                let nz = dz as f64 / rz.max(0.5);
                let d2 = nx * nx + ny * ny + nz * nz;
                let (x, y, z) = (cx + dx, cy + dy, cz + dz);
                let disp =
                    (fbm3(x as f64 * 0.22, y as f64 * 0.22, z as f64 * 0.22, seed) - 0.5) * 0.85;
                if d2 + disp <= 1.0 {
                    let b = pal.sample(x, y, z, min_y, max_y);
                    grid.set(x, y, z, b);
                }
            }
        }
    }

    Region {
        min_x: cx - irx,
        max_x: cx + irx,
        min_y,
        max_y,
        min_z: cz - irz,
        max_z: cz + irz,
    }
}

pub fn path(grid: &mut VoxelGrid, points: &[(i32, i32)], width: f64, pal: &Palette, seed: u32) {
    if points.len() < 2 {
        return;
    }
    let half_w = (width * 0.5).max(1.0);
    let core_r = half_w * 0.62;
    let fringe_r = half_w + 1.45;
    let r_i = (fringe_r + 1.5).ceil() as i32;

    let spline = sample_catmull_rom(points, 1.8);
    let mut dist_map: BTreeMap<(i32, i32), f64> = BTreeMap::new();

    for &(cx, cz) in &spline {
        let icx = cx.round() as i32;
        let icz = cz.round() as i32;
        for dz in -r_i..=r_i {
            for dx in -r_i..=r_i {
                let (x, z) = (icx + dx, icz + dz);
                let d2 = (x as f64 - cx).powi(2) + (z as f64 - cz).powi(2);
                dist_map
                    .entry((x, z))
                    .and_modify(|cur| {
                        if d2 < *cur {
                            *cur = d2;
                        }
                    })
                    .or_insert(d2);
            }
        }
    }

    let dirt_id = grid.intern("minecraft:dirt");
    let path_id = grid.intern("minecraft:dirt_path");
    let coarse_id = grid.intern("minecraft:coarse_dirt");
    let rooted_id = grid.intern("minecraft:rooted_dirt");
    let gravel_id = grid.intern("minecraft:gravel");
    let moss_id = grid.intern("minecraft:moss_block");

    let mut core_cols: BTreeMap<(i32, i32), (i32, String)> = BTreeMap::new();

    for ((x, z), d2) in dist_map {
        if grid.water_level_at(x, z).is_some() {
            continue;
        }
        let Some(y) = grid.terrain_height_at(x, z) else {
            continue;
        };
        if grid.is_building_col(x, z) && !grid.is_near_door(x, y + 1, z, 2) {
            continue;
        }

        let d = d2.sqrt();
        let wobble = (fbm2(x as f64 * 0.16, z as f64 * 0.16, seed) - 0.5) * 1.15;
        let eff_d = (d + wobble).max(0.0);
        if eff_d > fringe_r {
            continue;
        }

        let r_val = hash3_f64(x, y, z, seed.wrapping_add(19));
        let mut placed_mat: Option<String> = None;

        if eff_d <= core_r {
            let b = pal.sample(x, y, z, y, y).to_string();
            grid.set(x, y, z, &b);
            placed_mat = Some(b);
        } else if eff_d <= half_w {
            let t = ((eff_d - core_r) / (half_w - core_r).max(0.1)).clamp(0.0, 1.0);
            if r_val > t * 0.65 {
                let b = pal.sample(x, y, z, y, y).to_string();
                grid.set(x, y, z, &b);
                placed_mat = Some(b);
            } else {
                let blend_id = if r_val < 0.22 {
                    gravel_id
                } else if r_val < 0.45 {
                    path_id
                } else {
                    coarse_id
                };
                grid.set_id(x, y, z, blend_id);
            }
        } else {
            let t = ((eff_d - half_w) / (fringe_r - half_w).max(0.1)).clamp(0.0, 1.0);
            let prob = (1.0 - t) * 0.58;
            if r_val >= prob {
                continue;
            }
            let near_water = grid.water_level_at(x + 2, z).is_some()
                || grid.water_level_at(x - 2, z).is_some()
                || grid.water_level_at(x, z + 2).is_some()
                || grid.water_level_at(x, z - 2).is_some();
            let fringe_id = if near_water && r_val < prob * 0.45 {
                moss_id
            } else if r_val < prob * 0.45 {
                path_id
            } else if r_val < prob * 0.78 {
                coarse_id
            } else {
                rooted_id
            };
            grid.set_id(x, y, z, fringe_id);
        }

        if grid.is_air(x, y - 1, z) {
            grid.set_id(x, y - 1, z, dirt_id);
        }
        for head in 1..=2 {
            let above = grid.block_name(grid.get_id(x, y + head, z));
            if is_plant_block(above) || base_block_id(above) == "minecraft:snow" {
                grid.clear(x, y + head, z);
            }
        }

        grid.record_terrain_height(x, z, y);
        if let Some(mat_name) = placed_mat {
            core_cols.insert((x, z), (y, mat_name));
        }
    }

    for (&(x, z), (y, mat_name)) in &core_cols {
        if !grid.is_air(x, *y + 1, z)
            || !grid.is_air(x, *y + 2, z)
            || grid.is_near_door(x, *y + 1, z, 1)
        {
            continue;
        }
        let mut has_step_up = false;
        let mut has_same_or_lower = false;
        for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
            if let Some(&(ny, _)) = core_cols.get(&(nx, nz)) {
                if ny == *y + 1 {
                    has_step_up = true;
                } else if ny <= *y {
                    has_same_or_lower = true;
                }
            }
        }
        if has_step_up && has_same_or_lower {
            let slab = stair_to_slab(mat_name);
            if base_block_id(&slab).ends_with("_slab") {
                grid.set(x, *y + 1, z, &with_props(&slab, "type=bottom"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn bridge(
    grid: &mut VoxelGrid,
    x1: i32,
    y1_opt: Option<i32>,
    z1: i32,
    x2: i32,
    y2_opt: Option<i32>,
    z2: i32,
    width: i32,
    arch_h: f64,
    deck_pal: &Palette,
    rail_block: Option<&str>,
    pillar_pal: Option<&Palette>,
) -> Region {
    let dx = (x2 - x1) as f64;
    let dz = (z2 - z1) as f64;
    let horiz = (dx * dx + dz * dz).sqrt().max(1.0);
    let steps = (horiz * 2.0).ceil().max(4.0) as i32;

    let mut max_water: Option<i32> = None;
    for s in 0..=steps {
        let t = s as f64 / steps as f64;
        let sx = (x1 as f64 + dx * t).round() as i32;
        let sz = (z1 as f64 + dz * t).round() as i32;
        if let Some(wy) = grid.water_level_at(sx, sz) {
            max_water = Some(max_water.map_or(wy, |cur| cur.max(wy)));
        }
    }

    let snap_end = |ex: i32, ez: i32| -> i32 {
        let mut h = grid
            .terrain_height_at(ex, ez)
            .unwrap_or_else(|| grid.height_at(ex, ez));
        if let Some(wy) = max_water {
            h = h.max(wy + 1);
        }
        h
    };
    let y1 = y1_opt.unwrap_or_else(|| snap_end(x1, z1));
    let y2 = y2_opt.unwrap_or_else(|| snap_end(x2, z2));

    let (px, pz) = (-dz / horiz, dx / horiz);
    let w = width.max(3);
    let start_w = -(w / 2);
    let sub_steps = (w - 1) * 2;

    let mut cols: BTreeMap<(i32, i32), (f64, bool, bool, bool, bool)> = BTreeMap::new();

    for s in 0..=steps {
        let t = s as f64 / steps as f64;
        let cx = x1 as f64 + dx * t;
        let cz = z1 as f64 + dz * t;
        let cy = y1 as f64 + (y2 - y1) as f64 * t + 4.0 * arch_h * t * (1.0 - t);
        let is_end = s == 0 || s == steps;
        let is_pier = is_end || s == steps / 4 || s == (steps * 3) / 4;
        let is_mid_lamp = horiz >= 12.0 && s == steps / 2;

        for si in 0..=sub_steps {
            let wt = start_w as f64 + (si as f64) * 0.5;
            let x = (cx + px * wt).round() as i32;
            let z = (cz + pz * wt).round() as i32;
            let is_edge = si == 0 || si == sub_steps;
            cols.entry((x, z))
                .and_modify(|e| {
                    e.0 = e.0.max(cy);
                    e.1 |= is_edge;
                    e.2 |= is_end;
                    e.3 |= is_pier;
                    e.4 |= is_mid_lamp;
                })
                .or_insert((cy, is_edge, is_end, is_pier, is_mid_lamp));
        }
    }

    let (mut min_x, mut max_x) = (x1.min(x2), x1.max(x2));
    let (mut min_y, mut max_y) = (y1.min(y2), y1.max(y2));
    let (mut min_z, mut max_z) = (z1.min(z2), z1.max(z2));

    for (&(x, z), &(cy, _, _, _, _)) in &cols {
        let y = cy.floor() as i32;
        for head in 1..=5 {
            grid.clear(x, y + head, z);
        }
    }

    let min_span_y = y1.min(y2);
    let max_span_y = y1.max(y2) + arch_h.ceil() as i32;

    for (&(x, z), &(cy, is_edge, is_end, is_pier, is_mid_lamp)) in &cols {
        let y = cy.floor() as i32;
        let frac = cy - cy.floor();
        let raw = deck_pal.sample(x, y, z, min_span_y, max_span_y);
        let solid_under = pillar_pal
            .map(|p| {
                p.sample(x, y - 1, z, min_span_y - 2, max_span_y)
                    .to_string()
            })
            .unwrap_or_else(|| stair_to_solid(raw));

        let mut lowest_nbr = y;
        for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
            if let Some(&(ncy, _, _, _, _)) = cols.get(&(nx, nz)) {
                lowest_nbr = lowest_nbr.min(ncy.floor() as i32);
            }
        }
        for uy in lowest_nbr..y {
            grid.set(x, uy, z, &solid_under);
        }

        if is_end {
            if let Some(ground) = grid.floor_at_opt(x, z, y - 1) {
                for py in (ground - 1)..y {
                    grid.set(x, py, z, &solid_under);
                }
            }
        }

        grid.set(x, y, z, raw);
        if is_edge {
            let curb_y = if frac >= 0.5 { y + 1 } else { y };
            if curb_y > y {
                grid.set(x, curb_y, z, raw);
            }
            if let Some(rail) = rail_block {
                grid.set(x, curb_y + 1, z, rail);
                if is_end || is_mid_lamp {
                    grid.set(x, curb_y + 2, z, "minecraft:lantern[hanging=false]");
                }
            }
            if is_pier {
                if let Some(ppal) = pillar_pal {
                    let ground_y = grid.floor_at_opt(x, z, y - 1).unwrap_or(y - 4).min(y - 1);
                    for py in (ground_y - 1)..y {
                        let pb = ppal.sample(x, py, z, ground_y - 1, y);
                        grid.set(x, py, z, pb);
                    }
                }
            }
        } else if frac >= 0.45 {
            let slab = stair_to_slab(raw);
            if base_block_id(&slab).ends_with("_slab") {
                grid.set(x, y + 1, z, &with_props(&slab, "type=bottom"));
            }
        }

        grid.mark_building_col(x, z);
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y + 3);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }

    Region {
        min_x,
        max_x,
        min_y,
        max_y,
        min_z,
        max_z,
    }
}

pub fn vines(grid: &mut VoxelGrid, r: Region, density: f64, max_len: i32, seed: u32) {
    let mut to_place = Vec::new();
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                if grid.is_air(x, y, z) {
                    continue;
                }
                let base = base_block_id(grid.block_name(grid.get_id(x, y, z)));
                if base == "minecraft:water" || is_plant_block(base) || base.ends_with("_door") {
                    continue;
                }
                for dir in Facing::ALL {
                    let (nx, nz) = dir.normal();
                    let (vx, vz) = (x + nx, z + nz);
                    if !grid.is_air(vx, y, vz) {
                        continue;
                    }
                    if hash3_f64(vx, y, vz, seed) < density * 0.25 {
                        let len = 1
                            + (hash3_f64(vx, y + 7, vz, seed + 13) * max_len.max(1) as f64) as i32;
                        let vine = format!("minecraft:vine[{}=true]", dir.opposite().as_str());
                        for dy in 0..len {
                            let vy = y - dy;
                            if vy >= r.min_y && grid.is_air(vx, vy, vz) {
                                to_place.push((vx, vy, vz, vine.clone()));
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    for (x, y, z, b) in to_place {
        grid.set(x, y, z, &b);
    }
}

pub fn scatter(
    grid: &mut VoxelGrid,
    r: Region,
    pal: &Palette,
    density: f64,
    require_floor: bool,
    seed: u32,
) {
    let mut to_place = Vec::new();
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                if !grid.is_air(x, y, z) {
                    continue;
                }
                let block = pal.sample(x, y, z, r.min_y, r.max_y);
                if require_floor {
                    let below_id = grid.get_id(x, y - 1, z);
                    if below_id == 0 {
                        continue;
                    }
                    let below = grid.block_name(below_id);
                    if below.contains("water") || below.contains("leaves") || below.contains("vine")
                    {
                        continue;
                    }
                    if (is_plant_block(block) || block.contains("leaves")) && !is_soil_block(below)
                    {
                        continue;
                    }
                }
                if hash3_f64(x, y, z, seed) < density {
                    to_place.push((x, y, z, block.to_string()));
                }
            }
        }
    }
    for (x, y, z, b) in to_place {
        grid.set(x, y, z, &b);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn tree(
    grid: &mut VoxelGrid,
    x: i32,
    base_y_opt: Option<i32>,
    z: i32,
    height: i32,
    trunk: &str,
    leaves: &str,
    style: &str,
    seed: u32,
) {
    if grid.water_level_at(x, z).is_some() || grid.is_building_col(x, z) {
        return;
    }

    let mut grounded_y = match base_y_opt {
        Some(y) => y,
        None => {
            let Some(ty) = grid.terrain_height_at(x, z) else {
                return;
            };
            if grid.local_terrain_slope(x, z, 1) > 4 {
                return;
            }
            ty + 1
        }
    };

    for _ in 0..4 {
        if !grid.is_air(x, grounded_y - 1, z) {
            break;
        }
        grounded_y -= 1;
    }

    let h = height.max(5);
    let trunk_id = grid.intern(trunk);
    let leaf_id = grid.intern(&with_props(leaves, "persistent=true"));

    for dy in 0..h {
        grid.set_id(x, grounded_y + dy, z, trunk_id);
    }

    let st = style.trim().to_ascii_lowercase();
    if st == "pine" || st == "spruce" {
        let start_y = grounded_y + (h / 3).max(2);
        let top_y = grounded_y + h;
        let span = (top_y - start_y).max(1) as f64;
        for y in start_y..top_y {
            let t = (y - start_y) as f64 / span;
            let tier = if (y - start_y) % 2 == 0 { 0.65 } else { -0.15 };
            let r = ((1.0 - t) * (h as f64 * 0.36) + tier).clamp(1.0, 3.6);
            let ri = r.ceil() as i32;
            for dz in -ri..=ri {
                for dx in -ri..=ri {
                    let dist = ((dx * dx + dz * dz) as f64).sqrt();
                    let jitter = (hash3_f64(x + dx, y, z + dz, seed) - 0.5) * 0.35;
                    if dist + jitter <= r && grid.is_air(x + dx, y, z + dz) {
                        grid.set_id(x + dx, y, z + dz, leaf_id);
                    }
                }
            }
        }
        for &(dx, dz) in &[(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            grid.set_id(x + dx, top_y, z + dz, leaf_id);
        }
        grid.set_id(x, top_y + 1, z, leaf_id);
    } else if st == "birch" {
        let crown_bot = grounded_y + (h / 2).max(3);
        let crown_top = grounded_y + h + 1;
        let cy = (crown_bot + crown_top) as f64 * 0.5;
        let ry = ((crown_top - crown_bot) as f64 * 0.55).max(2.0);
        let rxz = 2.3;
        for y in crown_bot..=crown_top {
            for dz in -3..=3 {
                for dx in -3..=3 {
                    let d = (((dx * dx + dz * dz) as f64) / (rxz * rxz)
                        + ((y as f64 - cy) / ry).powi(2))
                        .sqrt();
                    let jitter = (hash3_f64(x + dx, y, z + dz, seed) - 0.5) * 0.32;
                    if d + jitter <= 1.0 && grid.is_air(x + dx, y, z + dz) {
                        grid.set_id(x + dx, y, z + dz, leaf_id);
                    }
                }
            }
        }
    } else if st == "cherry" {
        let top_y = grounded_y + h - 1;
        let branches: [(i32, i32, i32, f64); 5] = [
            (0, 1, 0, 2.7),
            (2, 1, 1, 2.4),
            (-2, 0, 1, 2.3),
            (1, 0, -2, 2.3),
            (-2, 1, -1, 2.2),
        ];
        for (idx, &(ox, oy, oz, r)) in branches.iter().enumerate() {
            if idx > 0 {
                grid.set_id(x + ox.signum(), top_y - 1, z + oz.signum(), trunk_id);
                grid.set_id(x + ox, top_y, z + oz, trunk_id);
            }
            let (cx, cy, cz) = (x + ox, top_y + oy, z + oz);
            let ri = r.ceil() as i32;
            for dy in -2..=2 {
                for dz in -ri..=ri {
                    for dx in -ri..=ri {
                        let d = ((dx * dx + dz * dz) as f64 + (dy as f64 * 1.65).powi(2)).sqrt();
                        let jitter =
                            (hash3_f64(cx + dx, cy + dy, cz + dz, seed + idx as u32) - 0.5) * 0.55;
                        if d + jitter <= r && grid.is_air(cx + dx, cy + dy, cz + dz) {
                            grid.set_id(cx + dx, cy + dy, cz + dz, leaf_id);
                        }
                    }
                }
            }
        }
    } else if st == "willow" {
        let top_y = grounded_y + h - 1;
        let r = (h as f64 * 0.45).clamp(2.8, 4.0);
        let ri = r.ceil() as i32;
        for dy in -1..=2 {
            for dz in -ri..=ri {
                for dx in -ri..=ri {
                    let d = ((dx * dx + dz * dz) as f64 + (dy as f64 * 1.8).powi(2)).sqrt();
                    let jitter = (hash3_f64(x + dx, top_y + dy, z + dz, seed) - 0.5) * 0.5;
                    if d + jitter <= r && grid.is_air(x + dx, top_y + dy, z + dz) {
                        grid.set_id(x + dx, top_y + dy, z + dz, leaf_id);
                    }
                }
            }
        }
        for dz in -ri..=ri {
            for dx in -ri..=ri {
                let d = ((dx * dx + dz * dz) as f64).sqrt();
                if d >= r - 1.2 && d <= r + 0.3 && hash3_f64(x + dx, 0, z + dz, seed + 91) < 0.55 {
                    let drape = 2 + (hash3_f64(x + dx, 3, z + dz, seed + 97) * 3.0) as i32;
                    for dd in 1..=drape {
                        let vy = top_y - 1 - dd;
                        if vy > grounded_y && grid.is_air(x + dx, vy, z + dz) {
                            grid.set_id(x + dx, vy, z + dz, leaf_id);
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    } else {
        let top_y = grounded_y + h - 1;
        let clusters: [(i32, i32, i32, f64); 6] = [
            (0, 1, 0, (h as f64 * 0.36).clamp(2.4, 3.3)),
            (2, 0, 0, 2.2),
            (-2, 0, 0, 2.1),
            (0, 0, 2, 2.2),
            (0, 0, -2, 2.1),
            (1, 1, -1, 1.9),
        ];
        for (idx, &(ox, oy, oz, r)) in clusters.iter().enumerate() {
            let (cx, cy, cz) = (x + ox, top_y + oy, z + oz);
            if idx > 0 && idx <= 4 && h >= 6 {
                grid.set_id(x + ox.signum(), top_y - 1, z + oz.signum(), trunk_id);
            }
            let ri = r.ceil() as i32;
            for dy in -ri..=ri {
                for dz in -ri..=ri {
                    for dx in -ri..=ri {
                        let d = ((dx * dx + dz * dz) as f64 + (dy as f64 * 1.25).powi(2)).sqrt();
                        let jitter =
                            (hash3_f64(cx + dx, cy + dy, cz + dz, seed + idx as u32) - 0.5) * 0.6;
                        if d + jitter <= r && grid.is_air(cx + dx, cy + dy, cz + dz) {
                            grid.set_id(cx + dx, cy + dy, cz + dz, leaf_id);
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn lamp_post(
    grid: &mut VoxelGrid,
    x: i32,
    z: i32,
    y_opt: Option<i32>,
    height: i32,
    post_block: &str,
    base_block: &str,
    lantern_block: &str,
) {
    if grid.is_building_col(x, z) {
        return;
    }
    let y = match y_opt {
        Some(yv) => yv,
        None => {
            if grid.water_level_at(x, z).is_some() {
                return;
            }
            let Some(ty) = grid.terrain_height_at(x, z) else {
                return;
            };
            if grid.cave_floor_at(x, z).is_some_and(|cy| ty > cy + 2) {
                return;
            }
            if grid.local_terrain_slope(x, z, 1) > 3 {
                return;
            }
            ty + 1
        }
    };
    let h = height.clamp(3, 7);
    if grid.is_air(x, y - 1, z) {
        grid.set(x, y - 1, z, &stair_to_solid(base_block));
    }
    grid.set(x, y, z, base_block);
    for dy in 1..(h - 1) {
        grid.set(x, y + dy, z, post_block);
    }
    let top = crate::core::voxel::normalize_block(lantern_block);
    let lamp = if crate::core::voxel::is_lantern(base_block_id(&top)) {
        with_props(&top, "hanging=false")
    } else { top };
    grid.set(x, y + h - 1, z, &lamp);
}

#[allow(clippy::too_many_arguments)]
pub fn prop(
    grid: &mut VoxelGrid,
    x: i32,
    z: i32,
    kind: &str,
    y_opt: Option<i32>,
    facing: Facing,
    wood: &str,
    accent: &str,
) {
    if grid.is_building_col(x, z) {
        return;
    }
    let kind_l = kind.trim().to_ascii_lowercase();
    let y = match y_opt {
        Some(yv) => yv,
        None => {
            if grid.water_level_at(x, z).is_some() {
                return;
            }
            let Some(ty) = grid.terrain_height_at(x, z) else {
                return;
            };
            if grid.cave_floor_at(x, z).is_some_and(|cy| ty > cy + 2) {
                return;
            }
            let max_slope = match kind_l.as_str() {
                "bush" | "hedge" | "barrel_pile" | "barrels" => 3,
                _ => 2,
            };
            if grid.local_terrain_slope(x, z, 2) > max_slope {
                return;
            }
            ty + 1
        }
    };

    let w = normalize_wood_prefix(wood);
    let col = normalize_color(accent);
    let fence = format!("minecraft:{w}_fence");
    let stairs = format!("minecraft:{w}_stairs");
    let slab = format!("minecraft:{w}_slab");
    let trapdoor = format!("minecraft:{w}_trapdoor");
    let log = if w == "bamboo" {
        "minecraft:bamboo_block".to_string()
    } else if w == "crimson" || w == "warped" {
        format!("minecraft:{w}_stem")
    } else {
        format!("minecraft:{w}_log")
    };
    let (tx, tz) = facing.tangent();
    let (nx, nz) = facing.normal();

    let ground_support = |grid: &mut VoxelGrid, gx: i32, gy: i32, gz: i32, mat: &str| {
        for dy in 0..4 {
            let cur = grid.block_name(grid.get_id(gx, gy + dy, gz));
            if is_plant_block(cur) {
                grid.clear(gx, gy + dy, gz);
            }
        }
        if let Some(ground) = grid.floor_at_opt(gx, gz, gy - 1) {
            for py in (ground + 1)..gy {
                grid.set(gx, py, gz, mat);
            }
        }
    };

    match kind_l.as_str() {
        "barrel_pile" | "barrels" => {
            let f = facing.as_str();
            ground_support(grid, x, y, z, "minecraft:cobblestone");
            ground_support(grid, x + tx, y, z + tz, "minecraft:cobblestone");
            grid.set(x, y, z, &format!("minecraft:barrel[facing={f}]"));
            grid.set(x + tx, y, z + tz, "minecraft:barrel[facing=up]");
            grid.set(x, y + 1, z, "minecraft:decorated_pot");
            grid.set(x + tx, y + 1, z + tz, "minecraft:lantern[hanging=false]");
        }
        "woodpile" | "logs" => {
            let axis = if tx != 0 { "x" } else { "z" };
            let log_h = with_props(&log, &format!("axis={axis}"));
            for i in -1..=1 {
                let (lx, lz) = (x + tx * i, z + tz * i);
                ground_support(grid, lx, y, lz, "minecraft:dirt");
                ground_support(grid, lx + nx, y, lz + nz, "minecraft:dirt");
                grid.set(lx, y, lz, &log_h);
                grid.set(lx + nx, y, lz + nz, &log_h);
                if i == 0 {
                    grid.set(lx, y + 1, lz, &log_h);
                }
            }
            let left_d = if tx > 0 {
                Facing::West
            } else if tx < 0 {
                Facing::East
            } else if tz > 0 {
                Facing::North
            } else {
                Facing::South
            };
            let right_d = left_d.opposite();
            grid.set(
                x - tx * 2,
                y,
                z - tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    left_d.as_str()
                ),
            );
            grid.set(
                x + tx * 2,
                y,
                z + tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    right_d.as_str()
                ),
            );
        }
        "hay_pile" | "hay" => {
            for &(ox, oy, oz, axis) in &[
                (0, 0, 0, "y"),
                (1, 0, 0, "x"),
                (0, 0, 1, "z"),
                (1, 0, 1, "y"),
                (0, 1, 0, "x"),
            ] {
                if oy == 0 {
                    ground_support(grid, x + ox, y, z + oz, "minecraft:dirt");
                }
                grid.set(
                    x + ox,
                    y + oy,
                    z + oz,
                    &format!("minecraft:hay_block[axis={axis}]"),
                );
            }
        }
        "bench" => {
            let back = facing.opposite();
            for i in -1..=1 {
                let (bx, bz) = (x + tx * i, z + tz * i);
                ground_support(grid, bx, y, bz, "minecraft:cobblestone");
                grid.set(bx, y, bz, &orient_stair(&stairs, back, false));
            }
            let left_d = if tx > 0 {
                Facing::West
            } else if tx < 0 {
                Facing::East
            } else if tz > 0 {
                Facing::North
            } else {
                Facing::South
            };
            let right_d = left_d.opposite();
            grid.set(
                x - tx * 2,
                y,
                z - tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    left_d.as_str()
                ),
            );
            grid.set(
                x + tx * 2,
                y,
                z + tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    right_d.as_str()
                ),
            );
        }
        "planter" | "flowerbox" => {
            for i in -1..=1 {
                let (px, pz) = (x + tx * i, z + tz * i);
                ground_support(grid, px, y, pz, "minecraft:dirt");
                grid.set(px, y, pz, "minecraft:grass_block");
                let plant = if i == 0 {
                    "minecraft:flowering_azalea_leaves[persistent=true]"
                } else {
                    "minecraft:poppy"
                };
                grid.set(px, y + 1, pz, plant);
                grid.set(
                    px + nx,
                    y,
                    pz + nz,
                    &format!(
                        "{trapdoor}[facing={},half=bottom,open=true]",
                        facing.as_str()
                    ),
                );
                grid.set(
                    px - nx,
                    y,
                    pz - nz,
                    &format!(
                        "{trapdoor}[facing={},half=bottom,open=true]",
                        facing.opposite().as_str()
                    ),
                );
            }
            let left_d = if tx > 0 {
                Facing::West
            } else if tx < 0 {
                Facing::East
            } else if tz > 0 {
                Facing::North
            } else {
                Facing::South
            };
            let right_d = left_d.opposite();
            grid.set(
                x - tx * 2,
                y,
                z - tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    left_d.as_str()
                ),
            );
            grid.set(
                x + tx * 2,
                y,
                z + tz * 2,
                &format!(
                    "{trapdoor}[facing={},half=bottom,open=true]",
                    right_d.as_str()
                ),
            );
        }
        "well" => {
            for dz in -2..=2 {
                for dx in -2..=2 {
                    let (ax, az) = (x + dx, z + dz);
                    if grid.water_level_at(ax, az).is_some() || grid.is_building_col(ax, az) {
                        continue;
                    }
                    if dx.abs() == 2 && dz.abs() == 2 {
                        continue;
                    }
                    ground_support(grid, ax, y, az, "minecraft:cobblestone");
                    grid.set(
                        ax,
                        y - 1,
                        az,
                        if (dx + dz) % 2 == 0 {
                            "minecraft:cobblestone"
                        } else {
                            "minecraft:andesite"
                        },
                    );
                    grid.record_terrain_height(ax, az, y - 1);
                }
            }
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let (wx, wz) = (x + dx, z + dz);
                    grid.mark_building_col(wx, wz);
                    for cy in y..=(y + 5) {
                        grid.clear(wx, cy, wz);
                    }
                    if dx == 0 && dz == 0 {
                        grid.set(wx, y - 2, wz, "minecraft:cobblestone");
                        grid.set_id(wx, y - 1, wz, WATER_ID);
                        grid.set_id(wx, y, wz, WATER_ID);
                    } else if dx.abs() == 1 && dz.abs() == 1 {
                        grid.set(wx, y - 1, wz, "minecraft:stone_bricks");
                        grid.set(wx, y, wz, "minecraft:stone_bricks");
                        grid.set(wx, y + 1, wz, &fence);
                        grid.set(wx, y + 2, wz, &fence);
                        grid.set(wx, y + 3, wz, &fence);
                    } else {
                        grid.set(wx, y - 1, wz, "minecraft:stone_bricks");
                        grid.set(wx, y, wz, "minecraft:tuff_brick_wall");
                    }
                }
            }
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let (wx, wz) = (x + dx, z + dz);
                    if dx == 0 && dz == 0 {
                        grid.set(wx, y + 4, wz, &with_props(&slab, "type=top"));
                        grid.set(wx, y + 5, wz, &with_props(&slab, "type=bottom"));
                    } else if dx == 0 {
                        let f = if dz < 0 { Facing::South } else { Facing::North };
                        grid.set(wx, y + 4, wz, &orient_stair(&stairs, f, false));
                    } else if dz == 0 {
                        let f = if dx < 0 { Facing::East } else { Facing::West };
                        grid.set(wx, y + 4, wz, &orient_stair(&stairs, f, false));
                    } else {
                        let f = if dz < 0 { Facing::South } else { Facing::North };
                        grid.set(wx, y + 4, wz, &orient_stair(&stairs, f, false));
                    }
                }
            }
            grid.set(x, y + 3, z, "minecraft:iron_chain[axis=y]");
            grid.set(x, y + 2, z, "minecraft:lantern[hanging=true]");
        }
        "stall" | "market_stall" => {
            let wool_a = format!("minecraft:{col}_wool");
            let wool_b = "minecraft:white_wool";
            let f = facing.as_str();
            for i in -2..=2 {
                let (sx, sz) = (x + tx * i, z + tz * i);
                ground_support(grid, sx, y, sz, "minecraft:cobblestone");
                ground_support(grid, sx - nx, y, sz - nz, "minecraft:cobblestone");
                grid.mark_building_col(sx, sz);
                grid.mark_building_col(sx - nx, sz - nz);

                if i == -2 || i == 2 {
                    for dy in 0..3 {
                        grid.set(sx, y + dy, sz, &fence);
                        grid.set(sx - nx, y + dy, sz - nz, &fence);
                    }
                } else if i == 0 {
                    grid.set(sx, y, sz, &format!("minecraft:barrel[facing={f}]"));
                    grid.set(sx, y + 1, sz, "minecraft:lantern[hanging=false]");
                } else {
                    grid.set(sx, y, sz, &with_props(&slab, "type=top"));
                    grid.set(sx, y + 1, sz, "minecraft:decorated_pot");
                }

                let canopy = if (i + 2) % 2 == 0 {
                    wool_a.as_str()
                } else {
                    wool_b
                };
                grid.set(sx, y + 3, sz, canopy);
                grid.set(sx - nx, y + 3, sz - nz, canopy);
                grid.set(
                    sx + nx,
                    y + 2,
                    sz + nz,
                    &format!(
                        "minecraft:{}_carpet",
                        if (i + 2) % 2 == 0 { col } else { "white" }
                    ),
                );
            }
        }
        "bush" | "hedge" => {
            for &(ox, oy, oz) in &[(0, 0, 0), (1, 0, 0), (0, 0, 1), (0, 1, 0)] {
                if oy == 0 {
                    ground_support(grid, x + ox, y, z + oz, "minecraft:dirt");
                }
                let leaf = if (ox + oz + oy) % 2 == 0 {
                    "minecraft:flowering_azalea_leaves[persistent=true]"
                } else {
                    "minecraft:azalea_leaves[persistent=true]"
                };
                grid.set(x + ox, y + oy, z + oz, leaf);
            }
        }
        "cart" => {
            let axis = if tx != 0 { "x" } else { "z" };
            let log_ax = with_props(&log, &format!("axis={axis}"));
            for i in -1..=1 {
                let (cx, cz) = (x + tx * i, z + tz * i);
                ground_support(grid, cx, y, cz, "minecraft:dirt");
                grid.set(cx, y, cz, &with_props(&slab, "type=top"));
                if i == 0 {
                    grid.set(cx, y + 1, cz, "minecraft:hay_block[axis=y]");
                } else {
                    grid.set(cx, y + 1, cz, "minecraft:barrel[facing=up]");
                }
            }
            grid.set(x + tx * 2, y, z + tz * 2, &fence);
            grid.set(x + nx, y, z + nz, &log_ax);
            grid.set(x - nx, y, z - nz, &log_ax);
        }
        _ => {
            ground_support(grid, x, y, z, "minecraft:cobblestone");
            grid.set(x, y, z, "minecraft:barrel[facing=up]");
            grid.set(x, y + 1, z, "minecraft:lantern[hanging=false]");
        }
    }
}

fn sample_catmull_rom(points: &[(i32, i32)], density: f64) -> Vec<(f64, f64)> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        return vec![(points[0].0 as f64, points[0].1 as f64)];
    }

    let n = points.len();
    let pt = |idx: isize| -> (f64, f64) {
        let clamped = idx.clamp(0, (n - 1) as isize) as usize;
        (points[clamped].0 as f64, points[clamped].1 as f64)
    };

    let mut out = Vec::new();
    for i in 0..(n - 1) {
        let p0 = pt(i as isize - 1);
        let p1 = pt(i as isize);
        let p2 = pt(i as isize + 1);
        let p3 = pt(i as isize + 2);
        let seg_len = ((p2.0 - p1.0).powi(2) + (p2.1 - p1.1).powi(2))
            .sqrt()
            .max(1.0);
        let steps = (seg_len * density).ceil().max(2.0) as i32;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            out.push((
                catmull_rom_1d(p0.0, p1.0, p2.0, p3.0, t),
                catmull_rom_1d(p0.1, p1.1, p2.1, p3.1, t),
            ));
        }
    }
    out
}

#[inline]
fn catmull_rom_1d(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn is_plant_block(name: &str) -> bool {
    let b = base_block_id(name);
    (b.contains("grass") && !b.contains("grass_block"))
        || b.contains("fern")
        || b.contains("poppy")
        || b.contains("dandelion")
        || b.contains("daisy")
        || b.contains("cornflower")
        || b.contains("tulip")
        || b.contains("bluet")
        || b.contains("allium")
        || b.contains("orchid")
        || b.contains("lily_of_the_valley")
        || b.contains("flower")
        || b.contains("pink_petals")
        || b.contains("wildflowers")
        || b.contains("leaf_litter")
        || b.contains("rose_bush")
        || b.contains("peony")
        || b.contains("lilac")
        || (b.contains("azalea") && !b.contains("leaves"))
        || b.contains("sapling")
        || b.contains("mushroom")
        || b.contains("berry_bush")
        || b == "minecraft:bush"
        || b == "minecraft:firefly_bush"
}

fn is_soil_block(name: &str) -> bool {
    let b = base_block_id(name);
    b.ends_with("grass_block")
        || b.ends_with("dirt")
        || b.ends_with("podzol")
        || b.ends_with("moss_block")
        || b.ends_with("mud")
        || b.ends_with("mycelium")
        || b.ends_with("farmland")
}

#[cfg(test)]
mod tests {
    use super::{bridge, cave, flatten_pad, mountain, path, plaza, prop, river, terrain, tree};
    use crate::core::palette::Palette;
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    fn flat_grass() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -16..=16 {
            for x in -16..=16 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        grid
    }

    #[test]
    fn terrain_respects_water_level_and_beach() {
        let mut grid = VoxelGrid::new();
        let surf = Palette::single("grass_block");
        let sub = Palette::single("dirt");
        let stone = Palette::single("stone");
        let beach = Palette::single("sand");
        let reg = terrain(
            &mut grid,
            0,
            0,
            16,
            16,
            0,
            6.0,
            0.08,
            7,
            Some(1),
            &surf,
            &sub,
            &stone,
            Some(&beach),
        );
        assert!(reg.max_y >= 1);
        assert!(grid.block_count() > 256);
    }

    #[test]
    fn flatten_pad_levels_core_and_preserves_water_outside() {
        let mut grid = flat_grass();
        grid.set(10, 0, 10, "minecraft:water");
        let surf = Palette::single("grass_block");
        let sub = Palette::single("dirt");
        let stone = Palette::single("stone");
        flatten_pad(&mut grid, -2, -2, 5, 5, Some(3), 4, &surf, &sub, &stone);
        assert_eq!(grid.get(0, 3, 0), "minecraft:grass_block");
        assert_eq!(grid.get(10, 0, 10), "minecraft:water");
    }

    #[test]
    fn paving_stays_at_grade_when_crossed_or_furnished() {
        let mut grid = flat_grass();
        let paving = Palette::single("stone_bricks");
        plaza(&mut grid, 0, 0, 5., Some(0), 2, &paving, None);
        assert_eq!(grid.terrain_height_at(0, 0), Some(0));
        path(&mut grid, &[(-5, 0), (5, 0)], 3., &Palette::single("cobblestone"), 3);
        assert_eq!(grid.get(0, 0, 0), "minecraft:cobblestone");
        assert_eq!(grid.terrain_height_at(0, 0), Some(0));
        prop(&mut grid, 0, 0, "well", None, Facing::East, "oak", "blue");
        assert_eq!(grid.get(0, 1, 0), "minecraft:water");
    }

    #[test]
    fn river_carves_deterministic_water_channel() {
        let run = || {
            let mut grid = flat_grass();
            river(
                &mut grid,
                &[(-12, 0), (0, 2), (12, 0)],
                5.0,
                3,
                0,
                &Palette::single("sand"),
                &Palette::single("gravel"),
                42,
            );
            grid
        };
        let a = run();
        let b = run();
        assert_eq!(a.block_count(), b.block_count());
        assert!(a.water_level_at(0, 2).is_some());
    }

    #[test]
    fn mountain_clamps_small_radius_and_applies_snow_cap() {
        let mut grid = flat_grass();
        let reg = mountain(
            &mut grid,
            0,
            0,
            0.0,
            0,
            5.0,
            &Palette::single("stone"),
            None,
            Some(2),
            11,
        );
        assert!(reg.max_x >= reg.min_x + 2);
    }

    #[test]
    fn cave_carves_hollow_tunnel_and_records_floor() {
        let mut grid = VoxelGrid::new();
        for y in -6..=6 {
            for z in -6..=6 {
                for x in -8..=8 {
                    grid.set(x, y, z, "minecraft:stone");
                }
            }
        }
        cave(&mut grid, -4, 0, 0, 4, 0, 0, 2.5, true, 19, None, false);
        assert!(grid.is_air(0, 0, 0));
        assert!(grid.cave_floor_at(0, 0).is_some());
    }

    #[test]
    fn path_avoids_water_columns() {
        let mut grid = flat_grass();
        grid.set(0, 0, 0, "minecraft:water");
        path(
            &mut grid,
            &[(-6, 0), (6, 0)],
            3.0,
            &Palette::single("cobblestone"),
            23,
        );
        assert_eq!(grid.get(0, 0, 0), "minecraft:water");
        assert_eq!(grid.get(-4, 0, 0), "minecraft:cobblestone");
    }

    #[test]
    fn bridge_builds_deck_over_water_with_rails() {
        let mut grid = flat_grass();
        for z in -4..=4 {
            for x in -2..=2 {
                grid.set(x, 0, z, "minecraft:water");
            }
        }
        bridge(
            &mut grid,
            -5,
            Some(2),
            0,
            5,
            Some(2),
            0,
            3,
            0.0,
            &Palette::single("spruce_planks"),
            Some("minecraft:spruce_fence"),
            Some(&Palette::single("stone_bricks")),
        );
        assert_eq!(grid.get(0, 2, 0), "minecraft:spruce_planks");
        assert_eq!(grid.get(0, 3, -1), "minecraft:spruce_fence");
        assert_eq!(grid.get(0, 3, 1), "minecraft:spruce_fence");
    }

    #[test]
    fn tree_skips_water_and_building_columns() {
        let mut grid = flat_grass();
        grid.set(0, 0, 0, "minecraft:water");
        grid.mark_building(Region::from_corners((4, 0, 4), (6, 4, 6)));
        tree(&mut grid, 0, None, 0, 6, "oak_log", "oak_leaves", "oak", 5);
        tree(&mut grid, 5, None, 5, 6, "oak_log", "oak_leaves", "oak", 5);
        assert!(grid.is_air(0, 1, 0));
        assert!(grid.is_air(5, 1, 5));
    }
}