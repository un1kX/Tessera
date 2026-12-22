use crate::core::noise::hash3_f64;
use std::collections::{BTreeMap, BTreeSet};

use crate::core::palette::Palette;
use crate::core::road_planner::{
    RoadConfig, RoadError, RoadRoute, RoadWorld, SearchBounds, find_route, smooth_route,
};
use crate::core::voxel::{
    Facing, Region, VoxelGrid, base_block_id, has_full_solid_top, is_natural_terrain_block,
    normalize_block, orient_stair, solid_to_stair, stair_to_solid,
};
use crate::world::architecture::normalize_wood_prefix;
use crate::world::landscape;
use thiserror::Error;

#[derive(Error, Debug, Clone)]
#[allow(dead_code)]
pub enum PrimitiveError {
    #[error(
        "Staircase from ({sx},{sy},{sz}) to ({ex},{ey},{ez}) has height diff {hdiff} but only {len} horizontal steps. Minecraft stairs need |dy| <= |dxz| (1:1 slope)."
    )]
    StairSlopeTooSteep {
        sx: i32,
        sy: i32,
        sz: i32,
        ex: i32,
        ey: i32,
        ez: i32,
        hdiff: i32,
        len: i32,
    },

    #[error(
        "Staircase start ({sx},{sy},{sz}) and end ({ex},{ey},{ez}) must differ along exactly one horizontal axis. Got dx={dx}, dz={dz}."
    )]
    StairNotStraight {
        sx: i32,
        sy: i32,
        sz: i32,
        ex: i32,
        ey: i32,
        ez: i32,
        dx: i32,
        dz: i32,
    },

    #[error(
        "Bridge from ({sx},{sy},{sz}) to ({ex},{ey},{ez}) has no solid support at anchor ({ax},{ay},{az}). Add a column/pier below the anchor first."
    )]
    BridgeNoSupport {
        sx: i32,
        sy: i32,
        sz: i32,
        ex: i32,
        ey: i32,
        ez: i32,
        ax: i32,
        ay: i32,
        az: i32,
    },

    #[error(
        "Bridge anchors at ({sx},{sy},{sz}) and ({ex},{ey},{ez}) are at different heights ({sy} vs {ey}). Bridges must be level."
    )]
    BridgeUneven {
        sx: i32,
        sy: i32,
        sz: i32,
        ex: i32,
        ey: i32,
        ez: i32,
    },

    #[error(
        "Path point #{idx} at ({x},{z}) is unreachable from previous point: gap of {gap} blocks."
    )]
    PathDisconnected {
        idx: usize,
        x: i32,
        z: i32,
        gap: i32,
    },

    #[error("Road from ({sx},{sz}) to ({ex},{ez}) is not axis-aligned (dx={dx}, dz={dz}).")]
    RoadNotAxisAligned {
        sx: i32,
        sz: i32,
        ex: i32,
        ez: i32,
        dx: i32,
        dz: i32,
    },

    #[error(
        "Level area ({rx0},{rz0})-({rx1},{rz1}) at y={target_y} but terrain varies from {lo} to {hi}. Max allowed cut/fill is {max_delta}; got {got}."
    )]
    LevelAreaTooSteep {
        rx0: i32,
        rz0: i32,
        rx1: i32,
        rz1: i32,
        target_y: i32,
        lo: i32,
        hi: i32,
        max_delta: i32,
        got: i32,
    },

    #[error(transparent)]
    RoadPlanning(#[from] RoadError),

    #[error("Cannot build a planned road from an empty route.")]
    EmptyRoadRoute,

    #[error("Block '{block}' is not a valid stair block (must end with '_stairs').")]
    NotAStair { block: String },
}

#[allow(dead_code)]
fn line_point(sx: i32, sz: i32, ex: i32, ez: i32, i: i32, steps: i32) -> (i32, i32) {
    if steps == 0 {
        return (sx, sz);
    }
    let t = i as f64 / steps as f64;
    (
        (sx as f64 + (ex - sx) as f64 * t).round() as i32,
        (sz as f64 + (ez - sz) as f64 * t).round() as i32,
    )
}

#[allow(dead_code)]
pub fn place_column(grid: &mut VoxelGrid, x: i32, z: i32, y_from: i32, y_to: i32, block: &str) {
    let (lo, hi) = if y_from <= y_to {
        (y_from, y_to)
    } else {
        (y_to, y_from)
    };
    for y in lo..=hi {
        grid.set(x, y, z, block);
    }
}

#[allow(dead_code)]
pub fn place_wall(grid: &mut VoxelGrid, region: Region, y: i32, axis: char, block: &str) {
    let block = normalize_block(block);
    match axis {
        'x' | 'X' => {
            for x in region.min_x..=region.max_x {
                grid.set(x, y, region.min_z, &block);
            }
        }
        'z' | 'Z' => {
            for z in region.min_z..=region.max_z {
                grid.set(region.min_x, y, z, &block);
            }
        }
        _ => {}
    }
}

pub fn place_floor(grid: &mut VoxelGrid, region: Region, y: i32, palette: &Palette) {
    let (ymin, ymax) = grid.y_bounds();
    let (ymin, ymax) = if ymin == 0 && ymax == 0 {
        (y, y)
    } else {
        (ymin, ymax)
    };
    for z in region.min_z..=region.max_z {
        for x in region.min_x..=region.max_x {
            let b = palette.sample(x, y, z, ymin, ymax);
            grid.set(x, y, z, b);
        }
    }
}

pub fn build_stairs_between(
    grid: &mut VoxelGrid,
    start: (i32, i32, i32),
    end: (i32, i32, i32),
    block: &str,
) -> Result<(), PrimitiveError> {
    let norm = normalize_block(block);
    if !base_block_id(&norm).ends_with("_stairs") {
        return Err(PrimitiveError::NotAStair { block: norm });
    }

    let (sx, sy, sz) = start;
    let (ex, ey, ez) = end;
    let dx = ex - sx;
    let dy = ey - sy;
    let dz = ez - sz;

    if dx != 0 && dz != 0 {
        return Err(PrimitiveError::StairNotStraight {
            sx,
            sy,
            sz,
            ex,
            ey,
            ez,
            dx,
            dz,
        });
    }
    if dx == 0 && dz == 0 {
        return Ok(());
    }

    let horiz_len = dx.abs().max(dz.abs());
    let hdiff = dy.abs();
    if hdiff > horiz_len {
        return Err(PrimitiveError::StairSlopeTooSteep {
            sx,
            sy,
            sz,
            ex,
            ey,
            ez,
            hdiff,
            len: horiz_len,
        });
    }

    let step_x = dx.signum();
    let step_z = dz.signum();
    let step_y = dy.signum();

    let facing = if dx != 0 {
        if dx > 0 { Facing::East } else { Facing::West }
    } else if dz > 0 {
        Facing::South
    } else {
        Facing::North
    };
    let stair_facing = if dy < 0 { facing.opposite() } else { facing };
    let stair_state = orient_stair(&norm, stair_facing, false);
    let support_block = stair_to_solid(&norm);

    for i in 0..=horiz_len {
        let x = sx + step_x * i;
        let z = sz + step_z * i;
        let y = sy + step_y * i.min(hdiff);
        for head in 1..=3 {
            grid.clear(x, y + head, z);
            grid.mark_reserved(x, y + head, z);
        }
        if hdiff > 0 && i <= hdiff {
            grid.set(x, y, z, &stair_state);
            grid.set(x, y - 1, z, &support_block);
            grid.mark_stairwell(x, y, z);
        } else {
            grid.set(x, y, z, &support_block);
        }
        grid.mark_reserved(x, y, z);
    }

    grid.mark_reserved_box(
        sx.min(ex) - 1,
        sx.max(ex) + 1,
        sy.min(ey),
        sy.max(ey) + 2,
        sz.min(ez) - 1,
        sz.max(ez) + 1,
    );
    Ok(())
}

#[allow(dead_code)]
pub fn build_bridge(
    grid: &mut VoxelGrid,
    start: (i32, i32, i32),
    end: (i32, i32, i32),
    block: &str,
    require_support: bool,
) -> Result<(), PrimitiveError> {
    let (sx, sy, sz) = start;
    let (ex, ey, ez) = end;

    if sy != ey {
        return Err(PrimitiveError::BridgeUneven {
            sx,
            sy,
            sz,
            ex,
            ey,
            ez,
        });
    }

    if require_support {
        for &(ax, az) in &[(sx, sz), (ex, ez)] {
            let below_name = grid.block_name(grid.get_id(ax, sy - 1, az));
            if below_name == "minecraft:air" || below_name == "minecraft:water" {
                return Err(PrimitiveError::BridgeNoSupport {
                    sx,
                    sy,
                    sz,
                    ex,
                    ey,
                    ez,
                    ax,
                    ay: sy - 1,
                    az,
                });
            }
        }
    }

    let block = normalize_block(block);
    let steps = (ex - sx).abs().max((ez - sz).abs());
    for i in 0..=steps {
        let (x, z) = line_point(sx, sz, ex, ez, i, steps);
        grid.set(x, sy, z, &block);
    }
    Ok(())
}

pub fn build_bridge_with_piers(
    grid: &mut VoxelGrid,
    start: (i32, i32, i32),
    end: (i32, i32, i32),
    deck_block: &str,
    pier_block: &str,
) -> Result<(), PrimitiveError> {
    let (sx, sy, sz) = start;
    let (ex, ey, ez) = end;
    let deck_pal = Palette::single(deck_block);
    let pier_pal = Palette::single(pier_block);
    let norm_deck = normalize_block(deck_block);
    let rail = if norm_deck.contains("stone")
        || norm_deck.contains("brick")
        || norm_deck.contains("deepslate")
    {
        "minecraft:stone_brick_wall".to_string()
    } else {
        format!("minecraft:{}_fence", normalize_wood_prefix(deck_block))
    };

    let horiz = (((ex - sx) as f64).powi(2) + ((ez - sz) as f64).powi(2)).sqrt();
    let arch_h = (horiz * 0.14).clamp(1.0, 3.0);

    landscape::bridge(
        grid,
        sx,
        Some(sy),
        sz,
        ex,
        Some(ey),
        ez,
        3,
        arch_h,
        &deck_pal,
        Some(&rail),
        Some(&pier_pal),
    );
    Ok(())
}

struct GridRoadWorld<'a> {
    grid: &'a VoxelGrid,
}

fn is_clearable_vegetation(block: &str) -> bool {
    let base = base_block_id(block);
    base.ends_with("_leaves")
        || base.ends_with("_flower")
        || base.ends_with("_tulip")
        || base.ends_with("_sapling")
        || base.ends_with("_petals")
        || matches!(
            base,
            "minecraft:short_grass"
                | "minecraft:tall_grass"
                | "minecraft:fern"
                | "minecraft:large_fern"
                | "minecraft:dead_bush"
                | "minecraft:vine"
                | "minecraft:glow_lichen"
                | "minecraft:snow"
                | "minecraft:sugar_cane"
                | "minecraft:bamboo"
                | "minecraft:seagrass"
                | "minecraft:tall_seagrass"
                | "minecraft:kelp"
                | "minecraft:kelp_plant"
                | "minecraft:torchflower"
        )
        || (base.contains("flower") && !base.ends_with("_pot"))
        || base.contains("poppy")
        || base.contains("dandelion")
        || base.contains("daisy")
}

/// Exposes vegetation classification to road geometry passes without duplicating block lists.
pub fn is_clearable_road_vegetation(block: &str) -> bool {
    is_clearable_vegetation(block)
}

/// Returns true for blocks that represent finished paved/walkable road surfaces
/// (excluding plain natural ground such as grass_block, dirt, or raw stone).
pub fn is_paved_road_block(block: &str) -> bool {
    let base = base_block_id(block);
    base.ends_with("_planks")
        || base.ends_with("_bricks")
        || base.ends_with("_tiles")
        || base.ends_with("_slab")
        || base.ends_with("_stairs")
        || matches!(
            base,
            "minecraft:cobblestone"
                | "minecraft:mossy_cobblestone"
                | "minecraft:dirt_path"
                | "minecraft:gravel"
                | "minecraft:polished_andesite"
                | "minecraft:polished_diorite"
                | "minecraft:polished_granite"
                | "minecraft:polished_deepslate"
                | "minecraft:polished_tuff"
                | "minecraft:polished_blackstone"
                | "minecraft:smooth_stone"
                | "minecraft:brick"
                | "minecraft:bricks"
                | "minecraft:sandstone"
                | "minecraft:red_sandstone"
                | "minecraft:blackstone"
                | "minecraft:calcite"
                | "minecraft:mud_bricks"
        )
}

/// Samples the dominant paved road material near a single XZ coordinate.
/// Stairs and slabs are normalized back to their solid base material.
pub fn sample_road_material_near(
    grid: &VoxelGrid,
    center: (i32, i32),
    radius: i32,
    fallback: &str,
) -> String {
    let r = radius.clamp(0, 6);
    let mut points = Vec::with_capacity(((r * 2 + 1) * (r * 2 + 1)) as usize);
    for dz in -r..=r {
        for dx in -r..=r {
            points.push((center.0.saturating_add(dx), center.1.saturating_add(dz)));
        }
    }
    sample_road_material(grid, &points, fallback)
}

/// Deterministically samples the dominant paved road material across a set of XZ coordinates.
/// Buildings, water columns, and natural vegetation/soil are skipped.
pub fn sample_road_material(grid: &VoxelGrid, points: &[(i32, i32)], fallback: &str) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (_, grid_max_y) = grid.y_bounds();

    for &(x, z) in points {
        if grid.is_building_col(x, z) || grid.water_level_at(x, z).is_some() {
            continue;
        }
        let Some(top_y) = grid.floor_at_opt(x, z, grid_max_y) else {
            continue;
        };
        let block = grid.get(x, top_y, z);
        if !is_paved_road_block(block) {
            continue;
        }
        let normalized = normalize_block(&stair_to_solid(block));
        *counts.entry(normalized).or_insert(0) += 1;
    }

    counts
        .into_iter()
        .max_by(|(name_a, count_a), (name_b, count_b)| {
            count_a.cmp(count_b).then_with(|| name_b.cmp(name_a))
        })
        .map(|(name, _)| name)
        .unwrap_or_else(|| normalize_block(fallback))
}

fn is_walkable_road_surface(block: &str) -> bool {
    let base = base_block_id(block);
    is_natural_terrain_block(block)
        || is_paved_road_block(block)
        || matches!(
            base,
            "minecraft:stone"
                | "minecraft:andesite"
                | "minecraft:diorite"
                | "minecraft:granite"
                | "minecraft:deepslate"
                | "minecraft:tuff"
        )
}

impl GridRoadWorld<'_> {
    fn bridge_deck_block_y(&self, x: i32, z: i32) -> Option<i32> {
        let water_y = self.grid.water_level_at(x, z)?;
        let (grid_min_y, grid_max_y) = self.grid.y_bounds();
        let low = water_y.saturating_add(1).max(grid_min_y);
        let high = water_y.saturating_add(24).min(grid_max_y);
        if low > high {
            return None;
        }

        for deck_y in low..=high {
            let block = self.grid.get(x, deck_y, z);
            if !is_bridge_deck_surface(block) {
                continue;
            }
            let headroom_clear = (1..=3).all(|offset| {
                let above = self.grid.get(x, deck_y.saturating_add(offset), z);
                base_block_id(above) == "minecraft:air" || is_clearable_vegetation(above)
            });
            if headroom_clear {
                return Some(deck_y);
            }
        }
        None
    }
}

fn is_bridge_deck_surface(block: &str) -> bool {
    let base = base_block_id(block);
    is_walkable_road_surface(block)
        || base.ends_with("_log")
        || base.ends_with("_wood")
        || base.ends_with("_hyphae")
        || base.ends_with("_stem")
        || base.ends_with("_concrete")
        || base.ends_with("_terracotta")
        || base.ends_with("_wool")
        || base.ends_with("_glass")
        || matches!(
            base,
            "minecraft:glass"
                | "minecraft:tinted_glass"
                | "minecraft:iron_block"
                | "minecraft:gold_block"
                | "minecraft:copper_block"
                | "minecraft:oxidized_copper"
        )
}

impl RoadWorld for GridRoadWorld<'_> {
    fn surface_y(&self, x: i32, z: i32) -> Option<i32> {
        if self.grid.water_level_at(x, z).is_some() {
            return self
                .bridge_deck_block_y(x, z)
                .map(|deck_y| deck_y.saturating_sub(1));
        }
        self.grid.height_at_opt(x, z)
    }

    fn is_obstacle(&self, x: i32, z: i32) -> bool {
        if self.grid.is_building_col(x, z) {
            return true;
        }
        let Some(surface_y) = self.surface_y(x, z) else {
            return true;
        };
        for offset in 1..=4 {
            let y = surface_y.saturating_add(offset);
            if self.grid.is_reserved(x, y, z) || self.grid.is_stairwell(x, y, z) {
                return true;
            }
            let block = self.grid.get(x, y, z);
            if base_block_id(block) != "minecraft:air"
                && !is_clearable_vegetation(block)
                && !is_walkable_road_surface(block)
                && !is_bridge_deck_surface(block)
            {
                return true;
            }
        }
        false
    }

    fn extra_cost(&self, x: i32, z: i32) -> u32 {
        let Some(y) = self.surface_y(x, z) else {
            return 0;
        };
        if self.grid.water_level_at(x, z).is_some() {
            return 0;
        }
        let block = base_block_id(self.grid.get(x, y, z));
        if block.ends_with("sand") || block == "minecraft:soul_soil" {
            350
        } else if block == "minecraft:gravel" || block == "minecraft:mud" {
            200
        } else if block == "minecraft:snow_block" || block == "minecraft:coarse_dirt" {
            100
        } else {
            0
        }
    }
}

pub fn road_surface_y(grid: &VoxelGrid, x: i32, z: i32) -> Option<i32> {
    GridRoadWorld { grid }.surface_y(x, z)
}

pub fn bridge_surface_y(
    grid: &VoxelGrid,
    x: i32,
    z: i32,
    min_deck_y: i32,
    max_deck_y: i32,
) -> Option<i32> {
    let water_y = grid.water_level_at(x, z)?;
    let (grid_min_y, grid_max_y) = grid.y_bounds();
    let low = min_deck_y.max(water_y.saturating_add(1)).max(grid_min_y);
    let high = max_deck_y.min(water_y.saturating_add(24)).min(grid_max_y);
    if low > high {
        return None;
    }
    (low..=high)
        .find(|&deck_y| {
            let block = grid.get(x, deck_y, z);
            if !is_bridge_deck_surface(block) {
                return false;
            }
            (1..=3).all(|offset| {
                let above = grid.get(x, deck_y.saturating_add(offset), z);
                base_block_id(above) == "minecraft:air" || is_clearable_vegetation(above)
            })
        })
        .map(|deck_y| deck_y.saturating_sub(1))
}

/// Plans a bounded pedestrian route across the generated terrain.
/// Sloped segments stay strictly cardinal for clean stair orientation, while
/// unobstructed flat zig-zags are string-pulled into smooth diagonal lines.
pub fn plan_road(
    grid: &VoxelGrid,
    start: (i32, i32),
    goal: (i32, i32),
    search_margin: i32,
    max_step_up: i32,
    max_step_down: i32,
) -> Result<RoadRoute, PrimitiveError> {
    let margin = search_margin.clamp(4, 256);
    let bounds = SearchBounds::new(
        (
            start.0.min(goal.0).saturating_sub(margin),
            start.1.min(goal.1).saturating_sub(margin),
        ),
        (
            start.0.max(goal.0).saturating_add(margin),
            start.1.max(goal.1).saturating_add(margin),
        ),
    );
    let world = GridRoadWorld { grid };
    let config = RoadConfig {
        allow_diagonal: false,
        max_step_up: max_step_up.clamp(0, 1),
        max_step_down: max_step_down.clamp(0, 1),
        bounds: Some(bounds),
        ..RoadConfig::default()
    };
    let raw = find_route(&world, start, goal, config).map_err(PrimitiveError::from)?;
    let smoothed = smooth_route(
        &world,
        &raw,
        RoadConfig {
            allow_diagonal: true,
            ..config
        },
    );
    Ok(smoothed)
}

fn route_facing(a: (i32, i32), b: (i32, i32)) -> Facing {
    let dx = b.0 as i64 - a.0 as i64;
    let dz = b.1 as i64 - a.1 as i64;
    if dx.abs() >= dz.abs() {
        if dx >= 0 { Facing::East } else { Facing::West }
    } else if dz >= 0 {
        Facing::South
    } else {
        Facing::North
    }
}

fn ensure_road_support(grid: &mut VoxelGrid, x: i32, z: i32, base_y: i32, max_depth: i32) {
    let (grid_min_y, _) = grid.y_bounds();
    let limit = base_y.saturating_sub(max_depth.max(0)).max(grid_min_y);
    for y in (limit..=base_y).rev() {
        if !grid.is_air(x, y, z) && !is_clearable_vegetation(grid.get(x, y, z)) {
            break;
        }
        grid.set(x, y, z, "minecraft:dirt");
    }
}

fn insert_surface_cell(
    cells: &mut BTreeMap<(i32, i32), i32>,
    grid: &VoxelGrid,
    x: i32,
    z: i32,
    candidate_y: i32,
) {
    cells
        .entry((x, z))
        .and_modify(|known_y| {
            if *known_y == candidate_y {
                return;
            }
            if let Some(ground_y) = grid.height_at_opt(x, z) {
                let known_dist = (*known_y as i64 - ground_y as i64).unsigned_abs();
                let cand_dist = (candidate_y as i64 - ground_y as i64).unsigned_abs();
                if cand_dist < known_dist || (cand_dist == known_dist && candidate_y < *known_y) {
                    *known_y = candidate_y;
                }
            } else if candidate_y < *known_y {
                *known_y = candidate_y;
            }
        })
        .or_insert(candidate_y);
}

fn stamp_disk_surface(
    cells: &mut BTreeMap<(i32, i32), i32>,
    grid: &VoxelGrid,
    cx: f64,
    cz: f64,
    radius: f64,
    y: i32,
) {
    let reach = radius.ceil() as i32;
    let r_sq = radius * radius;
    let min_x = cx.floor() as i32 - reach;
    let max_x = cx.ceil() as i32 + reach;
    let min_z = cz.floor() as i32 - reach;
    let max_z = cz.ceil() as i32 + reach;
    for z in min_z..=max_z {
        for x in min_x..=max_x {
            let dx = x as f64 - cx;
            let dz = z as f64 - cz;
            if dx * dx + dz * dz <= r_sq {
                insert_surface_cell(cells, grid, x, z, y);
            }
        }
    }
}

fn stamp_diagonal_segment(
    cells: &mut BTreeMap<(i32, i32), i32>,
    grid: &VoxelGrid,
    ax: i32,
    az: i32,
    ay: i32,
    bx: i32,
    bz: i32,
    by: i32,
    width: i32,
) {
    let radius = ((width as f64 - 1.0) * 0.5 + 0.35).max(0.72);
    let mid_y = ((ay as f64 + by as f64) * 0.5).round() as i32;
    stamp_disk_surface(cells, grid, ax as f64, az as f64, radius, ay);
    stamp_disk_surface(
        cells,
        grid,
        (ax as f64 + bx as f64) * 0.5,
        (az as f64 + bz as f64) * 0.5,
        radius,
        mid_y,
    );
    stamp_disk_surface(cells, grid, bx as f64, bz as f64, radius, by);
}

fn stamp_turn_fillet(
    cells: &mut BTreeMap<(i32, i32), i32>,
    grid: &VoxelGrid,
    cx: i32,
    cz: i32,
    y: i32,
    width: i32,
) {
    if width < 3 {
        return;
    }
    let radius = (width as f64 - 1.0) * 0.5 + 0.3;
    stamp_disk_surface(cells, grid, cx as f64, cz as f64, radius, y);
}

pub fn build_road_route(
    grid: &mut VoxelGrid,
    route: &RoadRoute,
    width: i32,
    palette: &Palette,
) -> Result<(), PrimitiveError> {
    if route.points.is_empty() {
        return Err(PrimitiveError::EmptyRoadRoute);
    }
    let width = width.clamp(1, 32);
    let lane_start = -((width - 1) / 2);
    let mut surface_cells: BTreeMap<(i32, i32), i32> = BTreeMap::new();

    if route.points.len() == 1 {
        let point = route.points[0];
        for lane in 0..width {
            let offset = lane_start + lane;
            insert_surface_cell(
                &mut surface_cells,
                grid,
                point.x,
                point.z.saturating_add(offset),
                point.y,
            );
        }
    } else {
        for pair in route.points.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let dx = (b.x as i64 - a.x as i64).signum() as i32;
            let dz = (b.z as i64 - a.z as i64).signum() as i32;
            if dx != 0 && dz != 0 {
                stamp_diagonal_segment(
                    &mut surface_cells,
                    grid,
                    a.x,
                    a.z,
                    a.y,
                    b.x,
                    b.z,
                    b.y,
                    width,
                );
                continue;
            }
            let normal = (-dz, dx);
            for point in [a, b] {
                for lane in 0..width {
                    let offset = lane_start + lane;
                    let x = point.x.saturating_add(normal.0.saturating_mul(offset));
                    let z = point.z.saturating_add(normal.1.saturating_mul(offset));
                    insert_surface_cell(&mut surface_cells, grid, x, z, point.y);
                }
            }
        }

        for triple in route.points.windows(3) {
            let prev = triple[0];
            let curr = triple[1];
            let next = triple[2];
            let dir_in = (
                (curr.x as i64 - prev.x as i64).signum() as i32,
                (curr.z as i64 - prev.z as i64).signum() as i32,
            );
            let dir_out = (
                (next.x as i64 - curr.x as i64).signum() as i32,
                (next.z as i64 - curr.z as i64).signum() as i32,
            );
            if dir_in != dir_out {
                stamp_turn_fillet(&mut surface_cells, grid, curr.x, curr.z, curr.y, width);
            }
        }
    }

    let (grid_min_y, grid_max_y) = grid.y_bounds();
    let mut built_cells = 0usize;
    let mut existing_bridge_cells = 0usize;
    let mut built_positions: BTreeSet<(i32, i32)> = BTreeSet::new();

    for (&(x, z), &target_y) in &surface_cells {
        let (blocked, bridge_deck) = {
            let world = GridRoadWorld { grid };
            (
                world.is_obstacle(x, z),
                world.bridge_deck_block_y(x, z).is_some(),
            )
        };
        if blocked {
            continue;
        }
        if bridge_deck {
            existing_bridge_cells += 1;
            continue;
        }
        let Some(ground_y) = grid.height_at_opt(x, z) else {
            continue;
        };
        let delta = target_y as i64 - ground_y as i64;
        if delta.abs() > 2 {
            continue;
        }

        if ground_y < target_y {
            let mut can_fill = true;
            for y in ground_y.saturating_add(1)..=target_y {
                let existing = grid.get(x, y, z);
                if !grid.is_air(x, y, z)
                    && !is_clearable_vegetation(existing)
                    && !is_paved_road_block(existing)
                {
                    can_fill = false;
                    break;
                }
            }
            if !can_fill {
                continue;
            }
            for y in ground_y.saturating_add(1)..=target_y {
                grid.set(x, y, z, "minecraft:dirt");
            }
        } else if ground_y > target_y {
            let mut can_cut = true;
            for y in target_y.saturating_add(1)..=ground_y {
                if !is_natural_terrain_block(grid.get(x, y, z)) {
                    can_cut = false;
                    break;
                }
            }
            if !can_cut {
                continue;
            }
            for y in target_y.saturating_add(1)..=ground_y {
                grid.clear(x, y, z);
            }
        }

        ensure_road_support(grid, x, z, target_y, 4);
        let road_y = target_y.saturating_add(1);
        for head in 1..=3 {
            grid.clear(x, road_y.saturating_add(head), z);
        }
        let block = palette
            .sample(x, road_y, z, grid_min_y, grid_max_y)
            .to_string();
        grid.set(x, road_y, z, &block);
        built_positions.insert((x, z));
        built_cells += 1;
    }

    for pair in route.points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if (a.y as i64 - b.y as i64).abs() != 1 {
            continue;
        }
        let (low, high_side) = if b.y > a.y { (a, b) } else { (b, a) };
        let facing = route_facing((low.x, low.z), (high_side.x, high_side.z));
        let direction = facing.normal();
        let normal = (-direction.1, direction.0);
        for lane in 0..width {
            let offset = lane_start + lane;
            let x = low.x.saturating_add(normal.0.saturating_mul(offset));
            let z = low.z.saturating_add(normal.1.saturating_mul(offset));
            if !built_positions.contains(&(x, z)) {
                continue;
            }
            if surface_cells.get(&(x, z)).copied() != Some(low.y) {
                continue;
            }
            let road_y = low.y.saturating_add(1);
            let material = palette.sample(x, road_y, z, grid_min_y, grid_max_y);
            if let Some(stair_block) = solid_to_stair(material) {
                let oriented = orient_stair(&stair_block, facing, false);
                grid.set(x, road_y, z, &oriented);
            }
        }
    }

    if built_cells == 0 && existing_bridge_cells == 0 {
        return Err(PrimitiveError::EmptyRoadRoute);
    }
    Ok(())
}

pub fn build_road(
    grid: &mut VoxelGrid,
    start: (i32, i32),
    end: (i32, i32),
    width: i32,
    y: Option<i32>,
    follow_terrain: bool,
    palette: &Palette,
) -> Result<(), PrimitiveError> {
    let w = width.max(2) as f64;
    if follow_terrain || y.is_none() {
        let seed = ((start.0.wrapping_mul(31) ^ end.1.wrapping_mul(17)) as u32).wrapping_add(23);
        landscape::path(grid, &[start, end], w, palette, seed);
        return Ok(());
    }

    let fixed_y = y.unwrap();
    let (sx, sz) = start;
    let (ex, ez) = end;
    let dx = (ex - sx) as f64;
    let dz = (ez - sz) as f64;
    let len2 = dx * dx + dz * dz;
    let half_w = (w * 0.5).max(1.0);
    let fringe_r = half_w + 1.4;
    let margin = fringe_r.ceil() as i32 + 1;

    let min_x = sx.min(ex) - margin;
    let max_x = sx.max(ex) + margin;
    let min_z = sz.min(ez) - margin;
    let max_z = sz.max(ez) + margin;

    for z in min_z..=max_z {
        for x in min_x..=max_x {
            if grid.is_building_col(x, z) || grid.water_level_at(x, z).is_some() {
                continue;
            }
            let t = if len2 < 1e-6 {
                0.0
            } else {
                (((x - sx) as f64 * dx + (z - sz) as f64 * dz) / len2).clamp(0.0, 1.0)
            };
            let px = sx as f64 + dx * t;
            let pz = sz as f64 + dz * t;
            let dist = ((x as f64 - px).powi(2) + (z as f64 - pz).powi(2)).sqrt();
            if dist > fringe_r {
                continue;
            }

            let h = hash3_f64(x, fixed_y, z, 71);
            if dist <= half_w {
                let b = palette.sample(x, fixed_y, z, fixed_y, fixed_y);
                grid.set(x, fixed_y, z, b);
                for head in 1..=3 {
                    grid.clear(x, fixed_y + head, z);
                }
                if let Some(ground) = grid.floor_at_opt(x, z, fixed_y - 1) {
                    for py in (ground + 1)..fixed_y {
                        grid.set(x, py, z, "minecraft:dirt");
                    }
                }
                grid.record_terrain_height(x, z, fixed_y);
            } else if h < 0.45 {
                let blend = if h < 0.22 {
                    "minecraft:coarse_dirt"
                } else {
                    "minecraft:dirt_path"
                };
                let ey = grid.terrain_height_at(x, z).unwrap_or(fixed_y);
                if (ey - fixed_y).abs() <= 1 {
                    grid.set(x, ey, z, blend);
                }
            }
        }
    }
    Ok(())
}

pub fn build_path(
    grid: &mut VoxelGrid,
    points: &[(i32, i32)],
    block: &str,
    _max_step: i32,
) -> Result<(), PrimitiveError> {
    if points.len() < 2 {
        return Ok(());
    }
    let pal = Palette::single(block);
    landscape::path(grid, points, 2.8, &pal, 29);
    Ok(())
}

pub fn level_area(
    grid: &mut VoxelGrid,
    region: Region,
    target_y: i32,
    fill_block: &str,
    max_delta: i32,
) -> Result<(), PrimitiveError> {
    let mut lo = i32::MAX;
    let mut hi = i32::MIN;
    for z in region.min_z..=region.max_z {
        for x in region.min_x..=region.max_x {
            if let Some(h) = grid.height_at_opt(x, z) {
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
    }
    if lo == i32::MAX {
        place_floor(grid, region, target_y, &Palette::single(fill_block));
        return Ok(());
    }

    let got = (target_y - lo).abs().max((target_y - hi).abs());
    if got > max_delta {
        return Err(PrimitiveError::LevelAreaTooSteep {
            rx0: region.min_x,
            rz0: region.min_z,
            rx1: region.max_x,
            rz1: region.max_z,
            target_y,
            lo,
            hi,
            max_delta,
            got,
        });
    }

    let fill = normalize_block(fill_block);
    let (_, grid_max_y) = grid.y_bounds();
    for z in region.min_z..=region.max_z {
        for x in region.min_x..=region.max_x {
            let clear_top = grid_max_y.max(target_y + 1);
            for y in (target_y + 1)..=clear_top {
                if !grid.is_air(x, y, z) {
                    grid.clear(x, y, z);
                }
            }
            let ground_y = grid.height_at_opt(x, z).unwrap_or(target_y);
            if ground_y < target_y {
                for y in ground_y..target_y {
                    grid.set(x, y, z, &fill);
                }
            }
            grid.set(x, target_y, z, &fill);
            grid.record_terrain_height(x, z, target_y);
        }
    }
    grid.mark_building(region);
    Ok(())
}

#[allow(dead_code)]
pub fn solidify(block: &str) -> String {
    stair_to_solid(block)
}

#[allow(dead_code)]
pub fn is_structural_support(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> bool {
    let name = grid.get(x, y, z);
    has_full_solid_top(name)
}

#[cfg(test)]
mod road_integration_tests {
    use super::{build_road_route, plan_road, sample_road_material_near};
    use crate::core::palette::Palette;
    use crate::core::road_planner::{RoadRoute, RoutePoint};
    use crate::core::voxel::{Region, VoxelGrid};

    fn flat_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -6..=12 {
            for x in -2..=14 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        grid
    }

    #[test]
    fn planned_route_avoids_marked_buildings() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((5, 0, -1), (7, 4, 1)));
        let route = plan_road(&grid, (0, 0), (12, 0), 4, 1, 1).unwrap();
        assert!(route.is_contiguous());
        assert!(
            route
                .points
                .iter()
                .all(|point| !grid.is_building_col(point.x, point.z))
        );
        assert!(route.points.iter().any(|point| point.z.abs() >= 2));
    }

    #[test]
    fn planned_road_builds_requested_width_on_flat_ground() {
        let mut grid = flat_grid();
        let route = plan_road(&grid, (0, 0), (8, 0), 4, 1, 1).unwrap();
        build_road_route(&mut grid, &route, 3, &Palette::single("cobblestone")).unwrap();
        assert_eq!(grid.get(4, 1, 0), "minecraft:cobblestone");
        assert_eq!(grid.get(4, 1, 1), "minecraft:cobblestone");
        assert_eq!(grid.get(4, 1, -1), "minecraft:cobblestone");
        assert!(grid.is_air(4, 2, 0));
    }

    #[test]
    fn smooth_plan_road_eliminates_flat_diagonal_zigzag() {
        let mut grid = flat_grid();
        let route = plan_road(&grid, (0, 0), (6, 6), 4, 1, 1).unwrap();
        assert_eq!(route.points.len(), 7);
        assert!(route.is_contiguous());
        build_road_route(&mut grid, &route, 2, &Palette::single("cobblestone")).unwrap();
        assert_eq!(grid.get(3, 1, 3), "minecraft:cobblestone");
        assert!(
            grid.get(3, 1, 2) == "minecraft:cobblestone"
                || grid.get(2, 1, 3) == "minecraft:cobblestone"
        );
    }

    #[test]
    fn existing_road_surface_is_traversable_by_later_routes() {
        let mut grid = flat_grid();
        let first = plan_road(&grid, (0, 0), (8, 0), 4, 1, 1).unwrap();
        build_road_route(&mut grid, &first, 3, &Palette::single("cobblestone")).unwrap();
        let second = plan_road(&grid, (8, 0), (12, 0), 4, 1, 1).unwrap();
        assert_eq!(second.points.first().map(|point| point.y), Some(0));
        assert!(second.is_contiguous());
    }

    #[test]
    fn planned_road_places_stairs_on_a_one_block_rise() {
        let mut grid = VoxelGrid::new();
        for z in -4..=4 {
            for x in 0..=6 {
                let y = if x >= 3 { 1 } else { 0 };
                grid.set(x, y, z, "minecraft:grass_block");
            }
        }
        let route = plan_road(&grid, (0, 0), (6, 0), 4, 1, 1).unwrap();
        build_road_route(&mut grid, &route, 3, &Palette::single("cobblestone")).unwrap();
        assert!(
            grid.get(2, 1, 0)
                .starts_with("minecraft:cobblestone_stairs")
        );
    }

    #[test]
    fn wide_turn_fills_outer_concave_notch() {
        let mut grid = flat_grid();
        let route = RoadRoute {
            points: vec![
                RoutePoint { x: 0, y: 0, z: 0 },
                RoutePoint { x: 1, y: 0, z: 0 },
                RoutePoint { x: 1, y: 0, z: 1 },
            ],
            total_cost: 2_000,
            expanded_nodes: 2,
        };
        build_road_route(&mut grid, &route, 5, &Palette::single("cobblestone")).unwrap();
        assert_eq!(grid.get(2, 1, -1), "minecraft:cobblestone");
        assert_eq!(grid.get(3, 1, -1), "minecraft:cobblestone");
    }

    #[test]
    fn diagonal_route_has_no_checkerboard_gaps() {
        let mut grid = flat_grid();
        let route = RoadRoute {
            points: vec![
                RoutePoint { x: 0, y: 0, z: 0 },
                RoutePoint { x: 1, y: 0, z: 1 },
                RoutePoint { x: 2, y: 0, z: 2 },
            ],
            total_cost: 2_828,
            expanded_nodes: 2,
        };
        build_road_route(&mut grid, &route, 2, &Palette::single("stone_bricks")).unwrap();
        let has_link = grid.get(1, 1, 0) == "minecraft:stone_bricks"
            || grid.get(0, 1, 1) == "minecraft:stone_bricks";
        assert!(has_link);
        assert_eq!(grid.get(1, 1, 1), "minecraft:stone_bricks");
    }

    #[test]
    fn samples_dominant_road_material_ignoring_stairs_suffix() {
        let mut grid = flat_grid();
        grid.set(2, 1, 0, "minecraft:stone_bricks");
        grid.set(3, 1, 0, "minecraft:stone_brick_stairs[facing=east,half=bottom]");
        grid.set(4, 1, 0, "minecraft:cobblestone");
        assert_eq!(
            sample_road_material_near(&grid, (3, 0), 2, "minecraft:cobblestone"),
            "minecraft:stone_bricks"
        );
    }
}

#[cfg(test)]
mod bridge_route_tests {
    use super::{bridge_surface_y, build_road_route, plan_road};
    use crate::core::palette::Palette;
    use crate::core::voxel::VoxelGrid;

    fn river_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -4..=4 {
            for x in -4..=14 {
                if (5..=9).contains(&x) && (-4..=4).contains(&z) {
                    grid.set(x, 0, z, "minecraft:water");
                    grid.set(x, 1, z, "minecraft:spruce_planks");
                } else {
                    grid.set(x, 0, z, "minecraft:grass_block");
                }
            }
        }
        grid
    }

    #[test]
    fn a_star_can_cross_a_bridge_deck_over_water() {
        let grid = river_grid();
        assert_eq!(bridge_surface_y(&grid, 7, 0, 1, 3), Some(0));
        let route = plan_road(&grid, (1, 0), (12, 0), 8, 1, 1).unwrap();
        assert!(
            route
                .points
                .iter()
                .any(|point| point.x == 7 && point.z == 0)
        );
    }

    #[test]
    fn building_a_route_preserves_existing_bridge_deck_blocks() {
        let mut grid = river_grid();
        let route = plan_road(&grid, (1, 0), (12, 0), 8, 1, 1).unwrap();
        build_road_route(&mut grid, &route, 1, &Palette::single("cobblestone")).unwrap();
        for z in -4..=4 {
            for x in 5..=9 {
                assert_eq!(grid.get(x, 1, z), "minecraft:spruce_planks");
            }
        }
    }
}