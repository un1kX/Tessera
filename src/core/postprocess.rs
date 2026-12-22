use std::collections::HashSet;

use crate::core::voxel::{
    Facing, VoxelGrid, WATER_ID, base_block_id, has_full_solid_top, stair_to_solid, with_props,
};

const F_REPAIR: u8 = 1 << 0;
const F_DOOR_LOWER: u8 = 1 << 1;
const F_SUPPORT: u8 = 1 << 2;
const F_ORIENT: u8 = 1 << 3;
const F_CHEST: u8 = 1 << 4;
const F_CONNECT: u8 = 1 << 5;

/// 4-pass Minecraft validity, orientation, support, and auto-connection pipeline.
/// Pre-classifies the block palette into bitmasks so terrain blocks (`stone`, `dirt`,
/// `grass_block`, `water`) are skipped in O(1) without cloning the whole grid.
pub fn auto_connect(grid: &mut VoxelGrid) {
    repair_multiblocks_and_states(grid);
    // Run support sanitization twice so cascading removals (e.g. stacked pots/lanterns) resolve cleanly
    sanitize_support(grid);
    sanitize_support(grid);
    auto_orient_directional(grid);
    connect_blocks(grid);
}

fn build_palette_flags(palette: &[String]) -> Vec<u8> {
    palette
        .iter()
        .map(|full| {
            let base = base_block_id(full);
            let mut f = 0u8;

            if (base.ends_with("_leaves") && !full.contains("persistent="))
                || (base == "minecraft:water_cauldron" && !full.contains("level="))
                || base.ends_with("_door")
                || is_double_plant(base)
                || base.ends_with("_bed")
            {
                f |= F_REPAIR;
            }
            if base.ends_with("_door") && prop_value(full, "half") == Some("lower") {
                f |= F_DOOR_LOWER;
            }
            if matches!(
                base,
                "minecraft:sand"
                    | "minecraft:red_sand"
                    | "minecraft:gravel"
                    | "minecraft:grindstone"
                    | "minecraft:torch"
                    | "minecraft:soul_torch"
                    | "minecraft:wall_torch"
                    | "minecraft:copper_torch" | "minecraft:copper_wall_torch" | "minecraft:soul_wall_torch"
                    | "minecraft:ladder"
                    | "minecraft:flower_pot"
                    | "minecraft:decorated_pot"
                    | "minecraft:candle"
                    | "minecraft:brewing_stand"
                    | "minecraft:lectern"
                    | "minecraft:campfire"
                    | "minecraft:soul_campfire"
                    | "minecraft:anvil"
                    | "minecraft:chipped_anvil"
                    | "minecraft:damaged_anvil"
            ) || base.ends_with("_concrete_powder")
                || base.ends_with("_fence")
                || base.ends_with("_wall")
                || base.ends_with("_slab")
                || base.ends_with("_bed")
                || crate::core::voxel::is_lantern(base)
                || base.starts_with("minecraft:potted_")
                || base.ends_with("_candle")
                || base.ends_with("_pressure_plate")
                || is_fragile_plant(base)
                || base.ends_with("_carpet")
            {
                f |= F_SUPPORT;
            }
            if base.ends_with("_fence_gate") || is_front_facing_block(base) {
                f |= F_ORIENT;
            }
            if base == "minecraft:chest" || base == "minecraft:trapped_chest" {
                f |= F_CHEST;
            }
            if base.ends_with("_pane")
                || base.ends_with("_bars")
                || base.ends_with("_fence")
                || base.ends_with("_wall")
                || base.ends_with("_stairs")
            {
                f |= F_CONNECT;
            }
            f
        })
        .collect()
}

fn collect_flagged(grid: &VoxelGrid, flags: &[u8], mask: u8) -> Vec<(i32, i32, i32, u32)> {
    grid.cells
        .iter()
        .filter_map(|(&(x, y, z), &id)| {
            if (flags.get(id as usize).copied().unwrap_or(0) & mask) != 0 {
                Some((x, y, z, id))
            } else {
                None
            }
        })
        .collect()
}

fn repair_multiblocks_and_states(grid: &mut VoxelGrid) {
    let flags = build_palette_flags(grid.palette_slice());
    let coords = collect_flagged(grid, &flags, F_REPAIR);

    let mut removals: Vec<(i32, i32, i32)> = Vec::new();
    let mut replacements: Vec<(i32, i32, i32, String)> = Vec::new();

    for (x, y, z, id) in coords {
        let full = grid.block_name(id);
        let base = base_block_id(full);

        if base.ends_with("_leaves") && !full.contains("persistent=") {
            replacements.push((x, y, z, with_props(full, "persistent=true")));
            continue;
        }

        if base == "minecraft:water_cauldron" && !full.contains("level=") {
            replacements.push((x, y, z, with_props(full, "level=3")));
            continue;
        }

        if base.ends_with("_door") {
            let is_upper = prop_value(full, "half") == Some("upper");
            if is_upper {
                let below = base_block_id(grid.block_name(grid.get_id(x, y - 1, z)));
                if below != base {
                    removals.push((x, y, z));
                }
            } else {
                let facing = prop_facing(full).unwrap_or_else(|| pick_open_facing(grid, x, y, z));
                let hinge = prop_value(full, "hinge").unwrap_or("left");
                let open = prop_value(full, "open").unwrap_or("false");
                let above_id = grid.get_id(x, y + 1, z);
                let above_base = base_block_id(grid.block_name(above_id));
                if above_base != base {
                    if above_id == 0 {
                        replacements.push((
                            x,
                            y,
                            z,
                            with_props(
                                base,
                                &format!(
                                    "facing={},half=lower,hinge={hinge},open={open}",
                                    facing.as_str()
                                ),
                            ),
                        ));
                        replacements.push((
                            x,
                            y + 1,
                            z,
                            with_props(
                                base,
                                &format!(
                                    "facing={},half=upper,hinge={hinge},open={open}",
                                    facing.as_str()
                                ),
                            ),
                        ));
                    } else {
                        removals.push((x, y, z));
                    }
                } else if !full.contains("half=lower") {
                    replacements.push((
                        x,
                        y,
                        z,
                        with_props(
                            base,
                            &format!(
                                "facing={},half=lower,hinge={hinge},open={open}",
                                facing.as_str()
                            ),
                        ),
                    ));
                }
            }
            continue;
        }

        if is_double_plant(base) {
            let is_upper = prop_value(full, "half") == Some("upper");
            if is_upper {
                let below = base_block_id(grid.block_name(grid.get_id(x, y - 1, z)));
                if below != base {
                    removals.push((x, y, z));
                }
            } else {
                let above_id = grid.get_id(x, y + 1, z);
                let above_base = base_block_id(grid.block_name(above_id));
                if above_base != base {
                    if above_id == 0 {
                        replacements.push((x, y, z, with_props(base, "half=lower")));
                        replacements.push((x, y + 1, z, with_props(base, "half=upper")));
                    } else if base == "minecraft:tall_grass" {
                        replacements.push((x, y, z, "minecraft:short_grass".to_string()));
                    } else {
                        removals.push((x, y, z));
                    }
                }
            }
            continue;
        }

        if base.ends_with("_bed") {
            let part = prop_value(full, "part");
            let facing = prop_facing(full);
            let has_valid_partner = match (part, facing) {
                (Some("head"), Some(f)) => {
                    let (dx, dz) = f.opposite().normal();
                    let p = grid.block_name(grid.get_id(x + dx, y, z + dz));
                    base_block_id(p) == base && prop_value(p, "part") == Some("foot")
                }
                (Some("foot"), Some(f)) => {
                    let (dx, dz) = f.normal();
                    let p = grid.block_name(grid.get_id(x + dx, y, z + dz));
                    base_block_id(p) == base && prop_value(p, "part") == Some("head")
                }
                _ => false,
            };

            if !has_valid_partner {
                let pref = facing.map(Facing::opposite).unwrap_or(Facing::South);
                let mut foot_dir = None;
                for dir in [
                    pref,
                    pref.opposite(),
                    pref.rotate_left(),
                    pref.rotate_right(),
                ] {
                    let (dx, dz) = dir.normal();
                    if grid.is_air(x + dx, y, z + dz) && grid.has_solid_floor(x + dx, y - 1, z + dz)
                    {
                        foot_dir = Some(dir);
                        break;
                    }
                }
                if let Some(fd) = foot_dir {
                    let bed_facing = fd.opposite();
                    let (dx, dz) = fd.normal();
                    replacements.push((
                        x,
                        y,
                        z,
                        with_props(
                            base,
                            &format!("facing={},occupied=false,part=head", bed_facing.as_str()),
                        ),
                    ));
                    replacements.push((
                        x + dx,
                        y,
                        z + dz,
                        with_props(
                            base,
                            &format!("facing={},occupied=false,part=foot", bed_facing.as_str()),
                        ),
                    ));
                } else {
                    removals.push((x, y, z));
                }
            }
        }
    }

    for (x, y, z) in removals {
        grid.clear(x, y, z);
    }
    for (x, y, z, state) in replacements {
        grid.set(x, y, z, &state);
    }

    // Auto-pair adjacent double doors (hinge=left on left, hinge=right on right)
    let flags = build_palette_flags(grid.palette_slice());
    let door_coords = collect_flagged(grid, &flags, F_DOOR_LOWER);
    let mut door_updates: Vec<(i32, i32, i32, String)> = Vec::new();
    let mut paired: HashSet<(i32, i32, i32)> = HashSet::new();

    for (x, y, z, id) in door_coords {
        if paired.contains(&(x, y, z)) {
            continue;
        }
        let full = grid.block_name(id).to_string();
        let base = base_block_id(&full).to_string();
        let Some(facing) = prop_facing(&full) else {
            continue;
        };
        let (rx, rz) = facing.rotate_right().normal();
        let partner = (x + rx, y, z + rz);
        let p_full = grid
            .block_name(grid.get_id(partner.0, partner.1, partner.2))
            .to_string();
        if base_block_id(&p_full) == base
            && prop_value(&p_full, "half") == Some("lower")
            && prop_facing(&p_full) == Some(facing)
            && !paired.contains(&partner)
        {
            paired.insert((x, y, z));
            paired.insert(partner);
            door_updates.push((x, y, z, with_props(&full, "hinge=left")));
            door_updates.push((x, y + 1, z, with_props(&full, "half=upper,hinge=left")));
            door_updates.push((
                partner.0,
                partner.1,
                partner.2,
                with_props(&p_full, "hinge=right"),
            ));
            door_updates.push((
                partner.0,
                partner.1 + 1,
                partner.2,
                with_props(&p_full, "half=upper,hinge=right"),
            ));
        }
    }

    for (x, y, z, state) in door_updates {
        grid.set(x, y, z, &state);
    }
}

/// Strictly validates physical support for carpets, beds, pots, decor, torches, ladders,
/// lanterns, fences, gravity blocks, reeds, and cleans floating orphan rubble fragments.
fn sanitize_support(grid: &mut VoxelGrid) {
    let flags = build_palette_flags(grid.palette_slice());
    let mut coords = collect_flagged(grid, &flags, F_SUPPORT);
    // Process bottom-up so lower invalid supports are caught cleanly
    coords.sort_unstable_by_key(|&(_, y, _, _)| y);

    let mut removals: Vec<(i32, i32, i32)> = Vec::new();
    let mut replacements: Vec<(i32, i32, i32, String)> = Vec::new();

    for (x, y, z, id) in coords {
        let full = grid.block_name(id);
        let base = base_block_id(full);

        // Stabilize floating gravity blocks over air/water
        if matches!(
            base,
            "minecraft:sand" | "minecraft:red_sand" | "minecraft:gravel"
        ) || base.ends_with("_concrete_powder")
        {
            let below = base_block_id(grid.block_name(grid.get_id(x, y - 1, z)));
            if below == "minecraft:air" || below == "minecraft:water" || is_fragile_plant(below) {
                let stable = if base == "minecraft:sand" {
                    "minecraft:sandstone".to_string()
                } else if base == "minecraft:red_sand" {
                    "minecraft:red_sandstone".to_string()
                } else if base == "minecraft:gravel" {
                    "minecraft:cobblestone".to_string()
                } else {
                    base.replace("_concrete_powder", "_concrete")
                };
                replacements.push((x, y, z, stable));
            }
            continue;
        }

        // Slabs are often intentional roof caps, eaves, trim, or details.
        // A six-neighbour isolation test cannot safely distinguish them.
        if base.ends_with("_slab") {
            continue;
        }

        // Beds: BOTH halves must sit on a full solid floor (never hovering over stairwells!)
        if base.ends_with("_bed") {
            let below_ok = grid.has_solid_floor(x, y - 1, z);
            if !below_ok {
                removals.push((x, y, z));
                if let Some(f) = prop_facing(full) {
                    let (dx, dz) = if prop_value(full, "part") == Some("head") {
                        f.opposite().normal()
                    } else {
                        f.normal()
                    };
                    let p_base = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
                    if p_base == base {
                        removals.push((x + dx, y, z + dz));
                    }
                }
            }
            continue;
        }

        // Fences & walls: upgrade bottom slabs beneath; remove chopped-off floating wall stubs
        if base.ends_with("_fence") || base.ends_with("_wall") {
            let below_full = grid.block_name(grid.get_id(x, y - 1, z));
            if is_bottom_slab(below_full) {
                replacements.push((x, y - 1, z, stair_to_solid(below_full)));
            } else if base.ends_with("_wall")
                && grid.is_air(x, y - 1, z)
                && grid.is_air(x, y + 1, z)
            {
                let horiz_nbrs = Facing::ALL
                    .iter()
                    .filter(|d| {
                        let (dx, dz) = d.normal();
                        !grid.is_air(x + dx, y, z + dz)
                    })
                    .count();
                if horiz_nbrs <= 1 {
                    removals.push((x, y, z));
                }
            }
            continue;
        }

        // Grindstones: auto-orient to actual solid support
        if base == "minecraft:grindstone" {
            let below = base_block_id(grid.block_name(grid.get_id(x, y - 1, z)));
            let above = base_block_id(grid.block_name(grid.get_id(x, y + 1, z)));
            let open = pick_open_facing(grid, x, y, z);
            if is_solid_support(below) {
                replacements.push((
                    x,
                    y,
                    z,
                    format!("minecraft:grindstone[face=floor,facing={}]", open.as_str()),
                ));
            } else if is_solid_support(above) {
                replacements.push((
                    x,
                    y,
                    z,
                    format!(
                        "minecraft:grindstone[face=ceiling,facing={}]",
                        open.as_str()
                    ),
                ));
            } else {
                let mut attached = None;
                for dir in Facing::ALL {
                    let (dx, dz) = dir.normal();
                    if is_solid_neighbor(base_block_id(grid.block_name(grid.get_id(
                        x + dx,
                        y,
                        z + dz,
                    )))) {
                        attached = Some(dir.opposite());
                        break;
                    }
                }
                if let Some(f) = attached {
                    replacements.push((
                        x,
                        y,
                        z,
                        format!("minecraft:grindstone[face=wall,facing={}]", f.as_str()),
                    ));
                } else {
                    removals.push((x, y, z));
                }
            }
            continue;
        }

        // Lanterns: hang only from real support above; stand only on real top surface below
        if crate::core::voxel::is_lantern(base) {
            let hanging = full.contains("hanging=true");
            let above = base_block_id(grid.block_name(grid.get_id(x, y + 1, z)));
            let below_full = grid.block_name(grid.get_id(x, y - 1, z));
            let can_hang =
                above != "minecraft:air" && !above.contains("water") && !is_fragile_plant(above);
            let can_stand = has_top_surface(below_full);

            if hanging && !can_hang {
                if can_stand {
                    replacements.push((x, y, z, format!("{base}[hanging=false]")));
                } else {
                    removals.push((x, y, z));
                }
            } else if !hanging {
                if is_bottom_slab(below_full) {
                    replacements.push((x, y - 1, z, stair_to_solid(below_full)));
                } else if !can_stand {
                    if can_hang {
                        replacements.push((x, y, z, format!("{base}[hanging=true]")));
                    } else {
                        removals.push((x, y, z));
                    }
                }
            }
            continue;
        }

        // Torches: convert floating wall-adjacent torches to wall_torch instead of deleting
        if matches!(
            base,
            "minecraft:torch"
                | "minecraft:soul_torch"
                | "minecraft:wall_torch"
                | "minecraft:copper_torch" | "minecraft:copper_wall_torch" | "minecraft:soul_wall_torch"
        ) {
            let is_soul = base.contains("soul");
            let floor_id = if base.contains("copper") { "minecraft:copper_torch" } else if is_soul {
                "minecraft:soul_torch"
            } else {
                "minecraft:torch"
            };
            let wall_id = if base.contains("copper") { "minecraft:copper_wall_torch" } else if is_soul {
                "minecraft:soul_wall_torch"
            } else {
                "minecraft:wall_torch"
            };
            let below_full = grid.block_name(grid.get_id(x, y - 1, z));

            if base.contains("wall_torch") {
                let valid = prop_facing(full).is_some_and(|f| {
                    let (dx, dz) = f.opposite().normal();
                    is_solid_neighbor(base_block_id(grid.block_name(grid.get_id(
                        x + dx,
                        y,
                        z + dz,
                    ))))
                });
                if !valid {
                    if let Some(f) = find_wall_attachment(grid, x, y, z) {
                        replacements.push((x, y, z, format!("{wall_id}[facing={}]", f.as_str())));
                    } else if has_top_surface(below_full) {
                        replacements.push((x, y, z, floor_id.to_string()));
                    } else {
                        removals.push((x, y, z));
                    }
                }
            } else if !has_top_surface(below_full) {
                if let Some(f) = find_wall_attachment(grid, x, y, z) {
                    replacements.push((x, y, z, format!("{wall_id}[facing={}]", f.as_str())));
                } else {
                    removals.push((x, y, z));
                }
            }
            continue;
        }

        // Ladders: must attach to solid wall behind `facing`
        if base == "minecraft:ladder" {
            let valid = prop_facing(full).is_some_and(|f| {
                let (dx, dz) = f.opposite().normal();
                is_solid_neighbor(base_block_id(grid.block_name(grid.get_id(
                    x + dx,
                    y,
                    z + dz,
                ))))
            });
            if !valid {
                if let Some(f) = find_wall_attachment(grid, x, y, z) {
                    replacements.push((
                        x,
                        y,
                        z,
                        with_props(base, &format!("facing={}", f.as_str())),
                    ));
                } else {
                    removals.push((x, y, z));
                }
            }
            continue;
        }

        // Standing decor & tabletop blocks MUST rest on a real flat top surface (never float!)
        if matches!(
            base,
            "minecraft:flower_pot"
                | "minecraft:decorated_pot"
                | "minecraft:candle"
                | "minecraft:brewing_stand"
                | "minecraft:lectern"
                | "minecraft:campfire"
                | "minecraft:soul_campfire"
                | "minecraft:anvil"
                | "minecraft:chipped_anvil"
                | "minecraft:damaged_anvil"
        ) || base.starts_with("minecraft:potted_")
            || base.ends_with("_candle")
            || base.ends_with("_pressure_plate")
        {
            let below_full = grid.block_name(grid.get_id(x, y - 1, z));
            let below_base = base_block_id(below_full);
            let ok = if base.ends_with("_pressure_plate") {
                has_full_solid_top(below_full) || below_base.ends_with("_fence")
            } else if base == "minecraft:decorated_pot" {
                has_top_surface(below_full) || below_base == "minecraft:decorated_pot"
            } else {
                has_top_surface(below_full)
            };
            if !ok {
                removals.push((x, y, z));
            }
            continue;
        }

        // Fragile plants, lily pads, seagrass, kelp, sugar cane
        if is_fragile_plant(base) {
            let below = base_block_id(grid.block_name(grid.get_id(x, y - 1, z)));
            if base == "minecraft:lily_pad" {
                if below != "minecraft:water" {
                    removals.push((x, y, z));
                }
            } else if base == "minecraft:seagrass"
                || base == "minecraft:kelp"
                || base == "minecraft:kelp_plant"
            {
                let above = base_block_id(grid.block_name(grid.get_id(x, y + 1, z)));
                let underwater = above == "minecraft:water"
                    || above == "minecraft:kelp"
                    || above == "minecraft:kelp_plant"
                    || grid.get_id(x + 1, y, z) == WATER_ID
                    || grid.get_id(x - 1, y, z) == WATER_ID;
                if (!is_solid_support(below) && below != "minecraft:kelp_plant") || !underwater {
                    removals.push((x, y, z));
                }
            } else if base == "minecraft:sugar_cane" {
                if below != "minecraft:sugar_cane" {
                    let valid_soil = is_soil(below)
                        || below == "minecraft:sand"
                        || below == "minecraft:red_sand";
                    let has_adj_water = grid.get_id(x + 1, y - 1, z) == WATER_ID
                        || grid.get_id(x - 1, y - 1, z) == WATER_ID
                        || grid.get_id(x, y - 1, z + 1) == WATER_ID
                        || grid.get_id(x, y - 1, z - 1) == WATER_ID;
                    if !valid_soil || !has_adj_water {
                        removals.push((x, y, z));
                        for dy in 1..=4 {
                            if base_block_id(grid.block_name(grid.get_id(x, y + dy, z)))
                                == "minecraft:sugar_cane"
                            {
                                removals.push((x, y + dy, z));
                            } else {
                                break;
                            }
                        }
                    }
                }
            } else if is_double_plant(base) && prop_value(full, "half") == Some("upper") {
                if below != base {
                    removals.push((x, y, z));
                }
            } else if !is_soil(below) {
                removals.push((x, y, z));
            }
            continue;
        }

        // Carpets: strictly require a full solid floor (or fence table leg) — NEVER on stairs/slabs/walls!
        if base.ends_with("_carpet") {
            let below_full = grid.block_name(grid.get_id(x, y - 1, z));
            let below_base = base_block_id(below_full);
            let ok = has_full_solid_top(below_full) || below_base.ends_with("_fence");
            if !ok {
                removals.push((x, y, z));
            }
        }
    }

    for (x, y, z) in removals {
        grid.clear(x, y, z);
    }
    for (x, y, z, state) in replacements {
        grid.set(x, y, z, &state);
    }
}

/// Auto-orients wall-hugging directional furniture/appliances, pairs double chests, and aligns fence gates.
fn auto_orient_directional(grid: &mut VoxelGrid) {
    let flags = build_palette_flags(grid.palette_slice());
    let coords = collect_flagged(grid, &flags, F_ORIENT);

    let mut updates: Vec<(i32, i32, i32, String)> = Vec::new();

    for (x, y, z, id) in coords {
        let full = grid.block_name(id);
        let base = base_block_id(full);

        if base.ends_with("_fence_gate") {
            let has_conn = |d: Facing| {
                let (dx, dz) = d.normal();
                let n = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
                n.ends_with("_fence") || n.ends_with("_wall") || is_solid_neighbor(n)
            };
            let is_wall = |d: Facing| {
                let (dx, dz) = d.normal();
                base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz))).ends_with("_wall")
            };
            let ew = has_conn(Facing::East) || has_conn(Facing::West);
            let ns = has_conn(Facing::North) || has_conn(Facing::South);
            let facing = if ew && !ns {
                prop_facing(full)
                    .filter(|&f| f == Facing::North || f == Facing::South)
                    .unwrap_or(Facing::North)
            } else if ns && !ew {
                prop_facing(full)
                    .filter(|&f| f == Facing::East || f == Facing::West)
                    .unwrap_or(Facing::East)
            } else {
                prop_facing(full).unwrap_or(Facing::North)
            };
            let in_wall = match facing {
                Facing::North | Facing::South => is_wall(Facing::East) || is_wall(Facing::West),
                Facing::East | Facing::West => is_wall(Facing::North) || is_wall(Facing::South),
            };
            updates.push((
                x,
                y,
                z,
                with_props(
                    full,
                    &format!("facing={},in_wall={in_wall}", facing.as_str()),
                ),
            ));
            continue;
        }

        if is_front_facing_block(base) {
            let cur_facing = prop_facing(full);
            let cur_facing_blocked = cur_facing.is_some_and(|f| {
                let (dx, dz) = f.normal();
                is_opaque_wall(base_block_id(grid.block_name(grid.get_id(
                    x + dx,
                    y,
                    z + dz,
                ))))
            });

            if cur_facing.is_none() || cur_facing_blocked {
                if base == "minecraft:barrel" {
                    let all_blocked = Facing::ALL.iter().all(|&d| {
                        let (dx, dz) = d.normal();
                        is_opaque_wall(base_block_id(grid.block_name(grid.get_id(
                            x + dx,
                            y,
                            z + dz,
                        ))))
                    });
                    if all_blocked && grid.is_air(x, y + 1, z) {
                        updates.push((x, y, z, with_props(full, "facing=up")));
                        continue;
                    }
                }
                if let Some(best) = find_best_open_facing(grid, x, y, z) {
                    updates.push((
                        x,
                        y,
                        z,
                        with_props(full, &format!("facing={}", best.as_str())),
                    ));
                }
            }
        }
    }

    for (x, y, z, state) in updates {
        grid.set(x, y, z, &state);
    }

    // Pair adjacent chests into valid vanilla double chests (`left_pos + facing.rotate_right() == right_pos`)
    let flags = build_palette_flags(grid.palette_slice());
    let chest_coords = collect_flagged(grid, &flags, F_CHEST);
    let mut chest_updates: Vec<(i32, i32, i32, String)> = Vec::new();
    let mut paired: HashSet<(i32, i32, i32)> = HashSet::new();

    for (x, y, z, id) in chest_coords {
        if paired.contains(&(x, y, z)) {
            continue;
        }
        let full = grid.block_name(id).to_string();
        let base = base_block_id(&full).to_string();
        let facing = prop_facing(&full).unwrap_or(Facing::North);
        let (rx, rz) = facing.rotate_right().normal();
        let right_pos = (x + rx, y, z + rz);
        let right_full = grid
            .block_name(grid.get_id(right_pos.0, right_pos.1, right_pos.2))
            .to_string();
        if base_block_id(&right_full) == base
            && prop_facing(&right_full).unwrap_or(Facing::North) == facing
            && !paired.contains(&right_pos)
        {
            paired.insert((x, y, z));
            paired.insert(right_pos);
            chest_updates.push((
                x,
                y,
                z,
                with_props(&full, &format!("facing={},type=left", facing.as_str())),
            ));
            chest_updates.push((
                right_pos.0,
                right_pos.1,
                right_pos.2,
                with_props(
                    &right_full,
                    &format!("facing={},type=right", facing.as_str()),
                ),
            ));
        } else if !full.contains("type=") {
            chest_updates.push((
                x,
                y,
                z,
                with_props(&full, &format!("facing={},type=single", facing.as_str())),
            ));
        }
    }

    for (x, y, z, state) in chest_updates {
        grid.set(x, y, z, &state);
    }
}

fn connect_blocks(grid: &mut VoxelGrid) {
    let flags = build_palette_flags(grid.palette_slice());
    let coords = collect_flagged(grid, &flags, F_CONNECT);
    let mut updates: Vec<(i32, i32, i32, String)> = Vec::with_capacity(coords.len());

    for (x, y, z, id) in coords {
        let full = grid.block_name(id);
        let base = base_block_id(full);

        if base.ends_with("_pane") || base.ends_with("_bars") {
            let is_pane = base.ends_with("_pane");
            let conn = |dir: Facing| {
                let (dx, dz) = dir.normal();
                let n = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
                if n == "minecraft:air" {
                    return false;
                }
                is_solid_neighbor(n)
                    || n.ends_with("_pane")
                    || n.ends_with("_bars")
                    || n.ends_with("_wall")
                    || (is_pane && is_glass_block(n))
            };
            updates.push((
                x,
                y,
                z,
                with_props(
                    full,
                    &format!(
                        "east={},north={},south={},west={}",
                        conn(Facing::East),
                        conn(Facing::North),
                        conn(Facing::South),
                        conn(Facing::West)
                    ),
                ),
            ));
        } else if base.ends_with("_fence") {
            let is_nether = base == "minecraft:nether_brick_fence";
            let conn = |dir: Facing| {
                let (dx, dz) = dir.normal();
                let nf = grid.block_name(grid.get_id(x + dx, y, z + dz));
                let n = base_block_id(nf);
                if n == "minecraft:air" {
                    return false;
                }
                if n.ends_with("_fence") {
                    return (n == "minecraft:nether_brick_fence") == is_nether;
                }
                if n.ends_with("_fence_gate") {
                    return gate_connects_along(nf, dir);
                }
                is_solid_neighbor(n) && !is_glass_block(n)
            };
            updates.push((
                x,
                y,
                z,
                with_props(
                    full,
                    &format!(
                        "east={},north={},south={},west={}",
                        conn(Facing::East),
                        conn(Facing::North),
                        conn(Facing::South),
                        conn(Facing::West)
                    ),
                ),
            ));
        } else if base.ends_with("_wall") {
            let above = base_block_id(grid.block_name(grid.get_id(x, y + 1, z)));
            let above_solid = above != "minecraft:air" && !is_fragile_plant(above);
            let side = |dir: Facing| -> (&'static str, bool) {
                let (dx, dz) = dir.normal();
                let nf = grid.block_name(grid.get_id(x + dx, y, z + dz));
                let n = base_block_id(nf);
                let connected = n != "minecraft:air"
                    && ((is_solid_neighbor(n) && !is_glass_block(n))
                        || n.ends_with("_wall")
                        || n.ends_with("_pane")
                        || n.ends_with("_bars")
                        || (n.ends_with("_fence_gate") && gate_connects_along(nf, dir)));
                if !connected {
                    return ("none", false);
                }
                let tall = above_solid && (is_solid_neighbor(above) || above.ends_with("_wall"));
                (if tall { "tall" } else { "low" }, true)
            };
            let (e_s, e) = side(Facing::East);
            let (n_s, n) = side(Facing::North);
            let (s_s, s) = side(Facing::South);
            let (w_s, w) = side(Facing::West);
            let straight_line = (n && s && !e && !w) || (e && w && !n && !s);
            let up = !straight_line || above_solid;
            updates.push((
                x,
                y,
                z,
                with_props(
                    full,
                    &format!("east={e_s},north={n_s},south={s_s},up={up},west={w_s}"),
                ),
            ));
        } else if base.ends_with("_stairs") {
            if let Some((facing, half)) = parse_stair_props(full) {
                let shape = compute_stair_shape(grid, x, y, z, facing, half);
                updates.push((
                    x,
                    y,
                    z,
                    with_props(
                        full,
                        &format!("facing={},half={half},shape={shape}", facing.as_str()),
                    ),
                ));
            }
        }
    }

    for (x, y, z, state) in updates {
        grid.set(x, y, z, &state);
    }
}

fn gate_connects_along(gate_full: &str, dir: Facing) -> bool {
    let gf = prop_facing(gate_full).unwrap_or(Facing::North);
    match gf {
        Facing::North | Facing::South => matches!(dir, Facing::East | Facing::West),
        Facing::East | Facing::West => matches!(dir, Facing::North | Facing::South),
    }
}

fn prop_value<'a>(full: &'a str, key: &str) -> Option<&'a str> {
    let props = full.split('[').nth(1)?.strip_suffix(']')?;
    for kv in props.split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            if k.trim() == key {
                return Some(v.trim());
            }
        }
    }
    None
}

fn prop_facing(full: &str) -> Option<Facing> {
    Facing::from_str(prop_value(full, "facing")?)
}

fn find_wall_attachment(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> Option<Facing> {
    for dir in Facing::ALL {
        let (dx, dz) = dir.normal();
        let n = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
        if is_solid_neighbor(n) && !is_glass_block(n) {
            return Some(dir.opposite());
        }
    }
    None
}

fn find_best_open_facing(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> Option<Facing> {
    for dir in Facing::ALL {
        let (dx, dz) = dir.normal();
        let front = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
        let back = base_block_id(grid.block_name(grid.get_id(x - dx, y, z - dz)));
        if is_passable_front(front) && is_opaque_wall(back) {
            return Some(dir);
        }
    }
    for dir in Facing::ALL {
        let (dx, dz) = dir.normal();
        let front = base_block_id(grid.block_name(grid.get_id(x + dx, y, z + dz)));
        if is_passable_front(front) {
            return Some(dir);
        }
    }
    None
}

fn pick_open_facing(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> Facing {
    find_best_open_facing(grid, x, y, z).unwrap_or(Facing::South)
}

fn is_passable_front(base: &str) -> bool {
    base == "minecraft:air"
        || base.ends_with("_carpet")
        || base == "minecraft:torch"
        || base == "minecraft:soul_torch"
        || base == "minecraft:lantern"
        || is_fragile_plant(base)
}

fn is_opaque_wall(base: &str) -> bool {
    is_solid_neighbor(base) && !is_glass_block(base)
}

fn is_bottom_slab(full: &str) -> bool {
    base_block_id(full).ends_with("_slab")
        && !full.contains("type=top")
        && !full.contains("type=double")
}

/// True if a standing lamp/pot/candle/decor block can sit cleanly on top of `full`.
fn has_top_surface(full: &str) -> bool {
    if has_full_solid_top(full) {
        return true;
    }
    let base = base_block_id(full);
    if base.ends_with("_stairs") {
        return full.contains("half=top");
    }
    if base.ends_with("_fence") || base.ends_with("_wall") {
        return true;
    }
    false
}

fn is_front_facing_block(base: &str) -> bool {
    matches!(
        base,
        "minecraft:furnace"
            | "minecraft:blast_furnace"
            | "minecraft:smoker"
            | "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:ender_chest"
            | "minecraft:lectern"
            | "minecraft:loom"
            | "minecraft:stonecutter"
            | "minecraft:chiseled_bookshelf"
            | "minecraft:beehive"
            | "minecraft:bee_nest"
            | "minecraft:carved_pumpkin"
            | "minecraft:jack_o_lantern"
            | "minecraft:dispenser"
            | "minecraft:dropper"
            | "minecraft:crafter"
            | "minecraft:barrel"
            | "minecraft:anvil"
            | "minecraft:chipped_anvil"
            | "minecraft:damaged_anvil"
    )
}

fn is_double_plant(base: &str) -> bool {
    matches!(
        base,
        "minecraft:tall_grass"
            | "minecraft:large_fern"
            | "minecraft:rose_bush"
            | "minecraft:lilac"
            | "minecraft:peony"
            | "minecraft:sunflower"
            | "minecraft:pitcher_plant"
    )
}

fn is_glass_block(base: &str) -> bool {
    base == "minecraft:glass"
        || base == "minecraft:tinted_glass"
        || base.ends_with("_stained_glass")
}

fn is_solid_support(base: &str) -> bool {
    base != "minecraft:air"
        && base != "minecraft:water"
        && base != "minecraft:lava"
        && !is_fragile_plant(base)
        && !base.ends_with("_leaves")
        && !base.ends_with("_vine")
        && base != "minecraft:vine"
        && !base.ends_with("_carpet")
        && !base.contains("torch")
        && base != "minecraft:snow"
}

fn is_soil(base: &str) -> bool {
    base.ends_with("grass_block")
        || base.ends_with("dirt")
        || base.ends_with("podzol")
        || base.ends_with("moss_block")
        || base.ends_with("mud")
        || base.ends_with("mycelium")
        || base.ends_with("farmland")
}

fn is_fragile_plant(base: &str) -> bool {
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
        || base.contains("pink_petals")
        || base.contains("wildflowers")
        || base.contains("leaf_litter")
        || base.contains("seagrass")
        || base.contains("kelp")
        || base == "minecraft:lily_pad"
        || base == "minecraft:sugar_cane"
        || base == "minecraft:bush"
        || base == "minecraft:firefly_bush"
        || is_double_plant(base)
}

fn is_solid_neighbor(base: &str) -> bool {
    if base.ends_with("_sign") || base.ends_with("_shelf") || base.ends_with("_chain") || crate::core::voxel::is_lantern(base)
        || matches!(base, "minecraft:icicle" | "minecraft:ice_crystal") { return false; }
    !matches!(
        base,
        "minecraft:air"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:vine"
            | "minecraft:torch"
            | "minecraft:soul_torch"
            | "minecraft:wall_torch"
            | "minecraft:copper_torch" | "minecraft:copper_wall_torch" | "minecraft:soul_wall_torch"
            | "minecraft:lantern"
            | "minecraft:soul_lantern"
            | "minecraft:iron_chain"
            | "minecraft:end_rod"
            | "minecraft:lightning_rod"
            | "minecraft:campfire"
            | "minecraft:soul_campfire"
            | "minecraft:flower_pot"
            | "minecraft:decorated_pot"
            | "minecraft:lectern"
            | "minecraft:grindstone"
            | "minecraft:stonecutter"
            | "minecraft:anvil"
            | "minecraft:chipped_anvil"
            | "minecraft:damaged_anvil"
            | "minecraft:bell"
            | "minecraft:brewing_stand"
            | "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:ender_chest"
            | "minecraft:ladder"
            | "minecraft:lever"
            | "minecraft:snow"
            | "minecraft:candle"
            | "minecraft:cauldron"
            | "minecraft:water_cauldron"
            | "minecraft:lava_cauldron"
            | "minecraft:scaffolding"
            | "minecraft:rail"
    ) && !is_fragile_plant(base)
        && !base.starts_with("minecraft:potted_")
        && !base.ends_with("_leaves")
        && !base.ends_with("_door")
        && !base.ends_with("_trapdoor")
        && !base.ends_with("_stairs")
        && !base.ends_with("_slab")
        && !base.ends_with("_fence")
        && !base.ends_with("_fence_gate")
        && !base.ends_with("_wall")
        && !base.ends_with("_pane")
        && !base.ends_with("_bars")
        && !base.ends_with("_carpet")
        && !base.ends_with("_button")
        && !base.ends_with("_pressure_plate")
        && !base.ends_with("_sign")
        && !base.ends_with("_bed")
        && !base.ends_with("_banner")
        && !base.ends_with("_candle")
        && !base.ends_with("_rail")
        && !base.ends_with("_head")
        && !base.ends_with("_skull")
}

fn parse_stair_props(full: &str) -> Option<(Facing, &'static str)> {
    let facing = prop_facing(full)?;
    let half = if prop_value(full, "half") == Some("top") {
        "top"
    } else {
        "bottom"
    };
    Some((facing, half))
}

fn stair_at(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> Option<(Facing, &'static str)> {
    let full = grid.block_name(grid.get_id(x, y, z));
    if !base_block_id(full).ends_with("_stairs") {
        return None;
    }
    parse_stair_props(full)
}

/// Exact vanilla Minecraft `StairBlock#getStairsShape` corner resolution (outer & inner corners).
fn compute_stair_shape(
    grid: &VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    facing: Facing,
    half: &str,
) -> &'static str {
    let (fx, fz) = facing.normal();
    let is_diff_stair = |dir: Facing| -> bool {
        let (dx, dz) = dir.normal();
        stair_at(grid, x + dx, y, z + dz).map_or(true, |(f, h)| f != facing || h != half)
    };

    if let Some((nf, nh)) = stair_at(grid, x + fx, y, z + fz) {
        if nh == half {
            if nf == facing.rotate_left() && is_diff_stair(nf.opposite()) {
                return "outer_left";
            }
            if nf == facing.rotate_right() && is_diff_stair(nf.opposite()) {
                return "outer_right";
            }
        }
    }

    if let Some((nf, nh)) = stair_at(grid, x - fx, y, z - fz) {
        if nh == half {
            if nf == facing.rotate_left() && is_diff_stair(nf) {
                return "inner_left";
            }
            if nf == facing.rotate_right() && is_diff_stair(nf) {
                return "inner_right";
            }
        }
    }

    "straight"
}
