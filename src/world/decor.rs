use crate::core::{
    noise::{fbm2, hash2_f64},
    voxel::{Region, VoxelGrid, base_block_id, has_full_solid_top, with_props},
};
use std::collections::BTreeMap;

// Anchor coordinates name an existing support. Test the entire span before
// writing so decorations cannot partially replace stairs, doors or furniture.
fn span(
    grid: &VoxelGrid,
    anchor: (i32, i32, i32),
    face: &str,
    len: i32,
) -> Result<Vec<(i32, i32, i32)>, String> {
    let (x, y, z) = anchor;
    let (dx, dy, dz) = crate::core::voxel::direction_vector(face)
        .ok_or("Expected up, down, north, south, east or west")?;
    let support = grid.get(x, y, z);
    if !has_full_solid_top(support) || base_block_id(support).ends_with("_slab") {
        return Err(format!(
            "Expected solid anchor at {anchor:?}, got {support}"
        ));
    }
    let mut cells = Vec::new();
    for i in 1..=len {
        let (a, b, c) = (x + dx * i, y + dy * i, z + dz * i);
        if !grid.is_air(a, b, c) || grid.is_reserved(a, b, c) || grid.is_near_door(a, b, c, 1) {
            return Err(format!(
                "Decoration overlaps a block or passage at ({a},{b},{c})"
            ));
        }
        cells.push((a, b, c));
    }
    Ok(cells)
}

pub fn crystal(grid: &mut VoxelGrid, anchor: (i32, i32, i32), face: &str) -> Result<(), String> {
    let (x, y, z) = span(grid, anchor, face, 1)?[0];
    grid.set(x, y, z, &format!("ice_crystal[facing={face}]"));
    Ok(())
}

pub fn icicle(
    grid: &mut VoxelGrid,
    anchor: (i32, i32, i32),
    len: i32,
    face: &str,
) -> Result<(), String> {
    if !(1..=5).contains(&len) || !matches!(face, "up" | "down") {
        return Err("icicle needs length=1..5 and direction='up' or 'down'".into());
    }
    let cells = span(grid, anchor, face, len)?;
    for (i, (x, y, z)) in cells.into_iter().enumerate() {
        let thickness = match len - i as i32 {
            1 => "tip",
            2 => "frustum",
            _ if i == 0 => "base",
            _ => "middle",
        };
        grid.set(
            x,
            y,
            z,
            &format!("icicle[vertical_direction={face},thickness={thickness}]"),
        );
    }
    Ok(())
}

pub fn pendant(
    grid: &mut VoxelGrid,
    anchor: (i32, i32, i32),
    len: i32,
    metal: &str,
) -> Result<(), String> {
    if !(1..=16).contains(&len) {
        return Err("pendant needs length=1..16".into());
    }
    let (chain, lamp) = match metal {
        "iron" => ("iron_chain", "lantern"),
        "soul" => ("iron_chain", "soul_lantern"),
        "copper" => ("waxed_copper_chain", "waxed_copper_lantern"),
        "oxidized" => (
            "waxed_oxidized_copper_chain",
            "waxed_oxidized_copper_lantern",
        ),
        _ => return Err("Use iron, soul, copper or oxidized".into()),
    };
    let mut cells = span(grid, anchor, "down", len)?;
    let (x, y, z) = cells.pop().unwrap();
    for (a, b, c) in cells {
        grid.set(a, b, c, &with_props(chain, "axis=y"));
    }
    grid.set(x, y, z, &with_props(lamp, "hanging=true"));
    Ok(())
}

pub fn snow_cover(
    grid: &mut VoxelGrid,
    r: Region,
    density: f64,
    layers: i32,
    seed: u32,
) -> Result<i32, String> {
    if !(0.0..=1.0).contains(&density) || !(1..=8).contains(&layers) {
        return Err("snow_cover expects density=0..1 and layers=1..8".into());
    }
    // Project the whole scene onto XZ. A roof above the supplied region
    // must still keep the floor beneath it dry.
    let mut tops = BTreeMap::new();
    for &(x, y, z) in grid.cells.keys() {
        if (r.min_x..=r.max_x).contains(&x) && (r.min_z..=r.max_z).contains(&z) {
            let h = tops.entry((x, z)).or_insert(y);
            *h = (*h).max(y);
        }
    }
    let mut placed = 0;
    for ((x, z), y) in tops {
        if y < r.min_y
            || y > r.max_y
            || grid.is_building_col(x, z)
            || grid.is_reserved(x, y + 1, z)
            || grid.is_near_door(x, y + 1, z, 3)
            || hash2_f64(x, z, seed) >= density
        {
            continue;
        }
        let b = base_block_id(grid.get(x, y, z));
        if !matches!(
            b,
            "minecraft:grass_block"
                | "minecraft:podzol"
                | "minecraft:mycelium"
                | "minecraft:dirt"
                | "minecraft:stone"
                | "minecraft:snow_block"
        ) && !b.ends_with("_leaves")
        {
            continue;
        }
        if matches!(
            b,
            "minecraft:grass_block" | "minecraft:podzol" | "minecraft:mycelium"
        ) {
            let state = with_props(grid.get(x, y, z), "snowy=true");
            grid.set(x, y, z, &state);
        }
        let noise = fbm2(x as f64 * 0.17, z as f64 * 0.17, seed.wrapping_add(13));
        let n = 1 + (noise * layers as f64).floor() as i32;
        grid.set(x, y + 1, z, &format!("snow[layers={n}]"));
        placed += 1;
    }
    Ok(placed)
}
