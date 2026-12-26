use crate::core::palette::Palette;
use crate::core::voxel::{
    Axis, Facing, Region, VoxelGrid, base_block_id, normalize_block, orient_stair, solid_to_stair,
    stair_to_slab, stair_to_solid, stair_to_tip, with_props,
};

#[inline]
fn clamp_safe(val: i32, lo: i32, hi: i32) -> i32 {
    if lo > hi {
        (lo + hi) / 2
    } else {
        val.clamp(lo, hi)
    }
}

pub fn fill_box(grid: &mut VoxelGrid, r: Region, pal: &Palette) -> Region {
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                let b = pal.sample(x, y, z, r.min_y, r.max_y);
                grid.set(x, y, z, b);
            }
        }
    }
    r
}

pub fn clear_box(grid: &mut VoxelGrid, r: Region) -> Region {
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                grid.clear(x, y, z);
            }
        }
    }
    r
}

pub fn walls(grid: &mut VoxelGrid, r: Region, pal: &Palette, thickness: i32) -> Region {
    let t = thickness.max(1);
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                let on_x = x < r.min_x + t || x > r.max_x - t;
                let on_z = z < r.min_z + t || z > r.max_z - t;
                if on_x || on_z {
                    let b = pal.sample(x, y, z, r.min_y, r.max_y);
                    grid.set(x, y, z, b);
                }
            }
        }
    }
    grid.mark_building(r);
    r
}

#[allow(clippy::too_many_arguments)]
pub fn foundation(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    w: i32,
    d: i32,
    h: i32,
    pal: &Palette,
) -> Region {
    let r = Region::from_size(x, y, z, w, h.max(1), d);
    for pz in r.min_z..=r.max_z {
        for px in r.min_x..=r.max_x {
            let bottom_y = if let Some(ground) = grid
                .terrain_height_at(px, pz)
                .or_else(|| grid.floor_at_opt(px, pz, r.min_y - 1))
            {
                (ground - 2).min(r.min_y)
            } else {
                r.min_y
            };
            for py in bottom_y..=r.max_y {
                let b = pal.sample(px, py, pz, bottom_y, r.max_y);
                grid.set(px, py, pz, b);
            }
        }
    }
    grid.mark_building(r);
    r
}

pub fn room(
    grid: &mut VoxelGrid,
    r: Region,
    wall_pal: &Palette,
    floor_pal: &Palette,
    ceiling_pal: Option<&Palette>,
) -> Region {
    for y in r.min_y..=r.max_y {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                let is_wall = x == r.min_x || x == r.max_x || z == r.min_z || z == r.max_z;
                if y == r.min_y {
                    let b = floor_pal.sample(x, y, z, r.min_y, r.max_y);
                    grid.set(x, y, z, b);
                } else if y == r.max_y && ceiling_pal.is_some() {
                    let b = ceiling_pal.unwrap().sample(x, y, z, r.min_y, r.max_y);
                    grid.set(x, y, z, b);
                } else if is_wall {
                    let b = wall_pal.sample(x, y, z, r.min_y, r.max_y);
                    grid.set(x, y, z, b);
                } else {
                    grid.clear(x, y, z);
                }
            }
        }
    }
    grid.mark_building(r);
    r
}

pub fn frame(grid: &mut VoxelGrid, r: Region, log_block: &str, corbels: bool) {
    let vert = orient_axis_block(log_block, Axis::Y);
    let along_x = orient_axis_block(log_block, Axis::X);
    let along_z = orient_axis_block(log_block, Axis::Z);

    for &(cx, cz) in &[
        (r.min_x, r.min_z),
        (r.max_x, r.min_z),
        (r.min_x, r.max_z),
        (r.max_x, r.max_z),
    ] {
        for y in r.min_y..=r.max_y {
            grid.set(cx, y, cz, &vert);
        }
    }

    if r.width() >= 11 {
        let step = if r.width() >= 15 { 5 } else { 4 };
        let mut x = r.min_x + step;
        while x <= r.max_x - step {
            for &z in &[r.min_z, r.max_z] {
                if !grid.is_near_door(x, r.min_y + 1, z, 1) {
                    for y in r.min_y..=r.max_y {
                        let cur = base_block_id(grid.get(x, y, z));
                        if !cur.ends_with("_pane")
                            && !cur.ends_with("_door")
                            && !cur.contains("glass")
                        {
                            grid.set(x, y, z, &vert);
                        }
                    }
                }
            }
            x += step;
        }
    }
    if r.depth() >= 11 {
        let step = if r.depth() >= 15 { 5 } else { 4 };
        let mut z = r.min_z + step;
        while z <= r.max_z - step {
            for &x in &[r.min_x, r.max_x] {
                if !grid.is_near_door(x, r.min_y + 1, z, 1) {
                    for y in r.min_y..=r.max_y {
                        let cur = base_block_id(grid.get(x, y, z));
                        if !cur.ends_with("_pane")
                            && !cur.ends_with("_door")
                            && !cur.contains("glass")
                        {
                            grid.set(x, y, z, &vert);
                        }
                    }
                }
            }
            z += step;
        }
    }

    for &y in &[r.min_y, r.max_y] {
        for x in (r.min_x + 1)..r.max_x {
            grid.set(x, y, r.min_z, &along_x);
            grid.set(x, y, r.max_z, &along_x);
        }
        for z in (r.min_z + 1)..r.max_z {
            grid.set(r.min_x, y, z, &along_z);
            grid.set(r.max_x, y, z, &along_z);
        }
    }

    if corbels && r.height() >= 4 && r.width() >= 5 && r.depth() >= 5 {
        let trim = format!("{}_wall_sign", normalize_wood_prefix(log_block));
        let cy = r.max_y - 1;
        let place_corbel = |grid: &mut VoxelGrid, x: i32, z: i32, f: Facing| {
            if grid.is_air(x, cy, z) && grid.is_air(x, cy - 1, z) && !grid.is_near_door(x, cy, z, 2)
            {
                grid.set(x, cy, z, &with_props(&trim, &format!("facing={}",f.opposite().as_str())));
            }
        };

        for &(cx, fx) in &[(r.min_x, Facing::West), (r.max_x, Facing::East)] {
            place_corbel(grid, cx, r.min_z - 1, Facing::South);
            place_corbel(grid, cx, r.max_z + 1, Facing::North);
            place_corbel(grid, cx + fx.normal().0, r.min_z, fx.opposite());
            place_corbel(grid, cx + fx.normal().0, r.max_z, fx.opposite());
        }
    }
}

pub fn trim_ledge(grid: &mut VoxelGrid, r: Region, mat: &str, y_opt: Option<i32>, style: &str) {
    let st = style.trim().to_ascii_lowercase();
    let y = y_opt.unwrap_or(match st.as_str() {
        "skirt" | "plinth" => r.min_y,
        "crenellation" | "battlement" => r.max_y + 1,
        _ => r.max_y,
    });

    if st == "crenellation" || st == "battlement" {
        let solid = stair_to_solid(mat);
        let slab_b = with_props(&stair_to_slab(mat), "type=bottom");
        for x in r.min_x..=r.max_x {
            for &z in &[r.min_z, r.max_z] {
                let merlon = (x - r.min_x) % 2 == 0;
                grid.set(x, y, z, if merlon { &solid } else { &slab_b });
            }
        }
        for z in (r.min_z + 1)..r.max_z {
            for &x in &[r.min_x, r.max_x] {
                let merlon = (z - r.min_z) % 2 == 0;
                grid.set(x, y, z, if merlon { &solid } else { &slab_b });
            }
        }
        return;
    }

    let stair_mat = solid_to_stair(mat).unwrap_or_else(|| normalize_block(mat));
    let slab_mat = stair_to_slab(mat);
    let use_stair = base_block_id(&stair_mat).ends_with("_stairs");
    let is_skirt = st == "skirt" || st == "plinth";
    let is_band = st == "band" || st == "slab";

    let put = |grid: &mut VoxelGrid, x: i32, z: i32, into_wall: Facing| {
        if grid.is_near_door(x, y, z, 2) || !grid.is_air(x, y, z) {
            return;
        }
        let (wx, wz) = into_wall.normal();
        let wall_b = base_block_id(grid.get(x + wx, y, z + wz));
        if wall_b == "minecraft:air" || wall_b.ends_with("_door") || wall_b.ends_with("_pane") {
            return;
        }
        if is_skirt {
            if grid.is_air(x, y - 1, z) || grid.is_building_col(x, z) {
                return;
            }
            if use_stair {
                grid.set(x, y, z, &orient_stair(&stair_mat, into_wall, false));
            } else {
                grid.set(x, y, z, &with_props(&slab_mat, "type=bottom"));
            }
            return;
        }
        if !grid.is_air(x, y - 1, z) {
            return;
        }
        if is_band || !use_stair {
            grid.set(x, y, z, &with_props(&slab_mat, "type=top"));
        } else {
            grid.set(x, y, z, &orient_stair(&stair_mat, into_wall, true));
        }
    };

    for x in r.min_x..=r.max_x {
        put(grid, x, r.min_z - 1, Facing::South);
        put(grid, x, r.max_z + 1, Facing::North);
    }
    for z in r.min_z..=r.max_z {
        put(grid, r.min_x - 1, z, Facing::East);
        put(grid, r.max_x + 1, z, Facing::West);
    }
}

pub fn buttress(grid: &mut VoxelGrid, r: Region, wall: Facing, offset: i32, mat: &str) {
    let (nx, nz) = wall.normal();
    let (tx, tz) = wall.tangent();
    let (wx, wz) = match wall {
        Facing::North => (
            clamp_safe(r.center_x() + tx * offset, r.min_x + 1, r.max_x - 1),
            r.min_z,
        ),
        Facing::South => (
            clamp_safe(r.center_x() + tx * offset, r.min_x + 1, r.max_x - 1),
            r.max_z,
        ),
        Facing::West => (
            r.min_x,
            clamp_safe(r.center_z() + tz * offset, r.min_z + 1, r.max_z - 1),
        ),
        Facing::East => (
            r.max_x,
            clamp_safe(r.center_z() + tz * offset, r.min_z + 1, r.max_z - 1),
        ),
    };

    let (bx, bz) = (wx + nx, wz + nz);
    if grid.is_near_door(bx, r.min_y + 1, bz, 2) {
        return;
    }
    for y in r.min_y..=r.max_y {
        let wb = base_block_id(grid.get(wx, y, wz));
        if wb.ends_with("_pane") || wb.contains("glass") || wb.ends_with("_door") {
            return;
        }
    }

    let solid = stair_to_solid(mat);
    let stair_mat = solid_to_stair(mat).unwrap_or_else(|| solid.clone());
    let has_stair = base_block_id(&stair_mat).ends_with("_stairs");
    let into_wall = wall.opposite();

    let ground = grid.floor_at_opt(bx, bz, r.min_y).unwrap_or(r.min_y);
    let top_y = (r.max_y - 1).max(r.min_y);

    for y in ground..top_y {
        grid.set(bx, y, bz, &solid);
    }
    if has_stair {
        grid.set(bx, top_y, bz, &orient_stair(&stair_mat, into_wall, false));
        let (fx, fz) = (bx + nx, bz + nz);
        if !grid.is_air(fx, r.min_y - 1, fz) && grid.is_air(fx, r.min_y, fz) {
            grid.set(fx, r.min_y, fz, &orient_stair(&stair_mat, into_wall, false));
        }
    } else {
        grid.set(
            bx,
            top_y,
            bz,
            &with_props(&stair_to_slab(mat), "type=bottom"),
        );
    }
    grid.mark_building_col(bx, bz);
}

pub fn slab(grid: &mut VoxelGrid, x: i32, y: i32, z: i32, mat: &str, half: &str) {
    let base = stair_to_slab(mat);
    let t = match half.trim().to_ascii_lowercase().as_str() {
        "top" | "upper" => "top",
        "double" | "full" => "double",
        _ => "bottom",
    };
    if base_block_id(&base).ends_with("_slab") {
        grid.set(x, y, z, &with_props(&base, &format!("type={t}")));
    } else {
        grid.set(x, y, z, &base);
    }
}

pub fn stair(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    mat: &str,
    facing_opt: Option<Facing>,
    half: &str,
) {
    let stair_id = solid_to_stair(mat).unwrap_or_else(|| normalize_block(mat));
    let dir = facing_opt.unwrap_or_else(|| auto_open_facing(grid, x, y, z).opposite());
    let upside_down = matches!(
        half.trim().to_ascii_lowercase().as_str(),
        "top" | "upper" | "inverted"
    );
    grid.set(x, y, z, &orient_stair(&stair_id, dir, upside_down));
}

#[allow(clippy::too_many_arguments)]
pub fn cylinder(
    grid: &mut VoxelGrid,
    cx: i32,
    base_y: i32,
    cz: i32,
    radius: f64,
    height: i32,
    pal: &Palette,
    hollow: bool,
) -> Region {
    let r_i = radius.ceil() as i32;
    let max_y = base_y + height.max(1) - 1;
    let inner_r2 = (radius - 1.05).max(0.0).powi(2);
    let outer_r2 = (radius + 0.25).powi(2);

    for dz in -r_i..=r_i {
        for dx in -r_i..=r_i {
            let d2 = (dx * dx + dz * dz) as f64;
            if d2 <= outer_r2 {
                let (x, z) = (cx + dx, cz + dz);
                if let Some(ground) = grid
                    .terrain_height_at(x, z)
                    .or_else(|| grid.floor_at_opt(x, z, base_y - 1))
                {
                    let bot = (ground - 1).min(base_y);
                    for py in bot..base_y {
                        let b = pal.sample(x, py, z, bot, max_y);
                        grid.set(x, py, z, b);
                    }
                }
            }
        }
    }

    for y in base_y..=max_y {
        for dz in -r_i..=r_i {
            for dx in -r_i..=r_i {
                let d2 = (dx * dx + dz * dz) as f64;
                if d2 <= outer_r2 && (!hollow || d2 >= inner_r2) {
                    let b = pal.sample(cx + dx, y, cz + dz, base_y, max_y);
                    grid.set(cx + dx, y, cz + dz, b);
                }
            }
        }
    }

    let reg = Region {
        min_x: cx - r_i,
        max_x: cx + r_i,
        min_y: base_y,
        max_y,
        min_z: cz - r_i,
        max_z: cz + r_i,
    };
    grid.mark_building(reg);
    reg
}

#[allow(clippy::too_many_arguments)]
pub fn tower(
    grid: &mut VoxelGrid,
    cx: i32,
    base_y_opt: Option<i32>,
    cz: i32,
    radius: f64,
    height: i32,
    wall_pal: &Palette,
    trim_mat: &str,
    roof_pal: Option<&Palette>,
    style: &str,
) -> Region {
    let rad = radius.clamp(2.5, 16.0);
    let h = height.max(8);
    let base_y = base_y_opt.unwrap_or_else(|| grid.height_at(cx, cz));
    let top_y = base_y + h - 1;
    let plinth_r = rad + 0.85;
    let plinth_ri = plinth_r.ceil() as i32;
    let plinth_top = base_y + 2;

    let trim_solid = stair_to_solid(trim_mat);
    let trim_stair = solid_to_stair(trim_mat).unwrap_or_else(|| trim_solid.clone());
    let has_trim_stair = base_block_id(&trim_stair).ends_with("_stairs");
    let trim_slab = stair_to_slab(trim_mat);

    for dz in -plinth_ri..=plinth_ri {
        for dx in -plinth_ri..=plinth_ri {
            let d = ((dx * dx + dz * dz) as f64).sqrt();
            if d > plinth_r + 0.25 {
                continue;
            }
            let (x, z) = (cx + dx, cz + dz);
            let ground = grid
                .terrain_height_at(x, z)
                .or_else(|| grid.floor_at_opt(x, z, base_y))
                .unwrap_or(base_y);
            let bot = (ground - 2).min(base_y);
            for y in bot..=plinth_top {
                let b = wall_pal.sample(x, y, z, bot, top_y);
                grid.set(x, y, z, b);
            }
            if d > rad + 0.15 && has_trim_stair {
                let f = cardinal_inward(dx, dz);
                grid.set(x, plinth_top + 1, z, &orient_stair(&trim_stair, f, false));
            }
            grid.mark_building_col(x, z);
        }
    }

    let r_i = rad.ceil() as i32;
    let inner_r2 = (rad - 1.1).max(0.0).powi(2);
    let outer_r2 = (rad + 0.25).powi(2);

    for y in (plinth_top + 1)..=top_y {
        let is_floor = (y - plinth_top) % 5 == 0 && y < top_y - 1;
        for dz in -r_i..=r_i {
            for dx in -r_i..=r_i {
                let d2 = (dx * dx + dz * dz) as f64;
                let (x, z) = (cx + dx, cz + dz);
                if d2 <= outer_r2 {
                    if d2 >= inner_r2 {
                        let b = wall_pal.sample(x, y, z, base_y, top_y);
                        grid.set(x, y, z, b);
                    } else if is_floor {
                        grid.set(x, y, z, "minecraft:spruce_planks");
                    } else {
                        grid.clear(x, y, z);
                    }
                }
            }
        }
    }

    // Match the integer shell actually built above, including half-block radii.
    let wall_dist = (rad + 0.25).floor() as i32;
    let ladder_z = cz - ((rad - 1.1).ceil() as i32 - 1);
    for y in (plinth_top + 1)..top_y {
        grid.set(cx, y, ladder_z, "minecraft:ladder[facing=south]");
    }

    let mut wy = plinth_top + 3;
    while wy + 2 < top_y - 1 {
        for dir in Facing::ALL {
            let (nx, nz) = dir.normal();
            // Keep the north wall solid behind the ladder.
            if dir == Facing::North { continue; }
            let dist = wall_dist;
            let (wx, wz) = (cx + nx * dist, cz + nz * dist);
            grid.set(wx, wy, wz, "minecraft:iron_bars");
            grid.set(wx, wy + 1, wz, "minecraft:iron_bars");
            if has_trim_stair {
                grid.set(
                    wx + nx,
                    wy - 1,
                    wz + nz,
                    &orient_stair(&trim_stair, dir.opposite(), true),
                );
                grid.set(
                    wx + nx,
                    wy + 2,
                    wz + nz,
                    &orient_stair(&trim_stair, dir.opposite(), false),
                );
            }
        }
        wy += 5;
    }

    let crown_r = rad + 0.85;
    let crown_ri = crown_r.ceil() as i32;
    let crown_inner2 = (rad - 0.6).max(0.0).powi(2);
    let crown_outer2 = (crown_r + 0.25).powi(2);

    for dz in -crown_ri..=crown_ri {
        for dx in -crown_ri..=crown_ri {
            let d2 = (dx * dx + dz * dz) as f64;
            if d2 > crown_outer2 {
                continue;
            }
            let (x, z) = (cx + dx, cz + dz);
            if d2 >= crown_inner2 {
                if has_trim_stair && d2 > outer_r2 {
                    let f = cardinal_inward(dx, dz);
                    grid.set(x, top_y - 1, z, &orient_stair(&trim_stair, f, true));
                }
                grid.set(x, top_y, z, &trim_solid);
            } else {
                grid.set(x, top_y, z, "minecraft:spruce_planks");
            }
        }
    }

    grid.set(cx, top_y, ladder_z, "minecraft:ladder[facing=south]");
    grid.set(cx, top_y, ladder_z - 1, &trim_solid);

    let st = style.trim().to_ascii_lowercase();
    let final_top = if st == "battlement" || st == "castle" || st == "keep" {
        for dz in -crown_ri..=crown_ri {
            for dx in -crown_ri..=crown_ri {
                let d2 = (dx * dx + dz * dz) as f64;
                if d2 <= crown_outer2 && d2 >= (crown_r - 1.05).max(0.0).powi(2) {
                    let (x, z) = (cx + dx, cz + dz);
                    let merlon = (dx + dz).rem_euclid(2) == 0;
                    if merlon {
                        grid.set(x, top_y + 1, z, &trim_solid);
                        grid.set(x, top_y + 2, z, &with_props(&trim_slab, "type=bottom"));
                    } else {
                        grid.set(x, top_y + 1, z, &with_props(&trim_slab, "type=bottom"));
                    }
                }
            }
        }
        top_y + 2
    } else if st == "lighthouse" {
        let lamp_r = (rad - 0.6).max(1.5);
        let lri = lamp_r.ceil() as i32;
        for ly in (top_y + 1)..=(top_y + 4) {
            for dz in -lri..=lri {
                for dx in -lri..=lri {
                    let d = ((dx * dx + dz * dz) as f64).sqrt();
                    let (x, z) = (cx + dx, cz + dz);
                    if d <= lamp_r + 0.25 && d >= lamp_r - 1.0 {
                        let is_pillar = dx.abs() == dz.abs() && dx != 0;
                        grid.set(
                            x,
                            ly,
                            z,
                            if is_pillar {
                                &trim_solid
                            } else {
                                "minecraft:glass"
                            },
                        );
                    } else if d < 1.2 && (ly == top_y + 2 || ly == top_y + 3) {
                        grid.set(x, ly, z, "minecraft:sea_lantern");
                    }
                }
            }
        }
        let default_roof = Palette::single("deepslate_tile_stairs");
        let rpal = roof_pal.unwrap_or(&default_roof);
        let roof = cone_roof(
            grid,
            cx,
            top_y + 5,
            cz,
            crown_r + 0.5,
            (rad * 1.8).round().max(5.0) as i32,
            1.15,
            rpal,
        );
        roof.max_y
    } else {
        let default_roof = Palette::single("deepslate_tile_stairs");
        let rpal = roof_pal.unwrap_or(&default_roof);
        let roof = cone_roof(
            grid,
            cx,
            top_y + 1,
            cz,
            crown_r + 0.65,
            (rad * 2.2).round().max(6.0) as i32,
            1.18,
            rpal,
        );
        roof.max_y
    };

    let reg = Region {
        min_x: cx - crown_ri,
        max_x: cx + crown_ri,
        min_y: base_y,
        max_y: final_top,
        min_z: cz - crown_ri,
        max_z: cz + crown_ri,
    };
    grid.mark_building(reg);
    reg
}

fn cardinal_inward(dx: i32, dz: i32) -> Facing {
    if dx.abs() >= dz.abs() {
        if dx > 0 { Facing::West } else { Facing::East }
    } else if dz > 0 {
        Facing::North
    } else {
        Facing::South
    }
}

pub fn gable_roof(
    grid: &mut VoxelGrid,
    base: Region,
    ridge_axis: Axis,
    overhang: i32,
    roof_pal: &Palette,
    trim_block: Option<&str>,
    gable_pal: Option<&Palette>,
) -> Region {
    let oh = overhang.max(0);
    let base_y = base.max_y + 1 - oh;

    let (span, min_along, max_along, min_across, max_across) = match ridge_axis {
        Axis::X => (
            base.depth() + oh * 2,
            base.min_x - oh,
            base.max_x + oh,
            base.min_z - oh,
            base.max_z + oh,
        ),
        Axis::Z | Axis::Y => (
            base.width() + oh * 2,
            base.min_z - oh,
            base.max_z + oh,
            base.min_x - oh,
            base.max_x + oh,
        ),
    };

    let steps = (span + 1) / 2;
    let peak_y = base_y + steps - 1;
    let mid_across = min_across + (max_across - min_across) / 2;
    let to_xz = |along: i32, across: i32| {
        if ridge_axis == Axis::X {
            (along, across)
        } else {
            (across, along)
        }
    };

    for step in 0..steps {
        let y = base_y + step;
        let left_pos = min_across + step;
        let right_pos = max_across - step;

        for along in min_along..=max_along {
            let is_end = along == min_along || along == max_along;
            let is_trim = trim_block.is_some() && is_end;

            if y > base.max_y {
                if let Some(gpal) = gable_pal {
                    let on_gable = match ridge_axis {
                        Axis::X => along == base.min_x || along == base.max_x,
                        Axis::Z | Axis::Y => along == base.min_z || along == base.max_z,
                    };
                    if on_gable && left_pos + 1 <= right_pos - 1 {
                        for fill in (left_pos + 1)..=(right_pos - 1) {
                            let (x, z) = to_xz(along, fill);
                            let is_attic_win = steps >= 5
                                && (y == base.max_y + 2 || y == base.max_y + 3)
                                && fill == mid_across
                                && fill > left_pos + 1
                                && fill < right_pos - 1;
                            if is_attic_win {
                                grid.set(x, y, z, "minecraft:light_gray_stained_glass_pane");
                            } else {
                                let gb = gpal.sample(x, y, z, base.max_y + 1, peak_y);
                                grid.set(x, y, z, gb);
                            }
                        }
                    }
                }
            }

            if left_pos == right_pos {
                let (x, z) = to_xz(along, left_pos);
                let raw = if is_trim {
                    trim_block.unwrap()
                } else {
                    roof_pal.sample(x, y, z, base_y, peak_y)
                };
                let slab_b = stair_to_slab(raw);
                grid.set(x, y, z, &with_props(&slab_b, "type=bottom"));
                if is_end && step > 0 {
                    grid.set(x, y - 1, z, &with_props(&slab_b, "type=top"));
                }
            } else {
                let (left_f, right_f) = if ridge_axis == Axis::X {
                    (Facing::South, Facing::North)
                } else {
                    (Facing::East, Facing::West)
                };
                for &(pos, facing) in &[(left_pos, left_f), (right_pos, right_f)] {
                    let (x, z) = to_xz(along, pos);
                    let raw = if is_trim {
                        trim_block.unwrap()
                    } else {
                        roof_pal.sample(x, y, z, base_y, peak_y)
                    };
                    grid.set(x, y, z, &orient_stair(raw, facing, false));
                    if is_end && step > 0 {
                        grid.set(x, y - 1, z, &orient_stair(raw, facing.opposite(), true));
                    }
                }
            }
        }
    }

    let (min_x, max_x, min_z, max_z) = match ridge_axis {
        Axis::X => (min_along, max_along, min_across, max_across),
        Axis::Z | Axis::Y => (min_across, max_across, min_along, max_along),
    };
    let reg = Region {
        min_x,
        max_x,
        min_y: base_y,
        max_y: peak_y,
        min_z,
        max_z,
    };
    grid.mark_building(reg);
    reg
}

pub fn hip_roof(grid: &mut VoxelGrid, base: Region, overhang: i32, roof_pal: &Palette) -> Region {
    let oh = overhang.max(0);
    let base_y = base.max_y + 1 - oh;
    let mut x0 = base.min_x - oh;
    let mut x1 = base.max_x + oh;
    let mut z0 = base.min_z - oh;
    let mut z1 = base.max_z + oh;
    let (min_x, max_x, min_z, max_z) = (x0, x1, z0, z1);

    let max_steps = ((x1 - x0 + 1).min(z1 - z0 + 1) + 1) / 2;
    let peak_y = base_y + max_steps - 1;
    let mut y = base_y;

    while x0 <= x1 && z0 <= z1 {
        if x0 == x1 || z0 == z1 {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let raw = roof_pal.sample(x, y, z, base_y, peak_y);
                    grid.set(x, y, z, &with_props(&stair_to_slab(raw), "type=bottom"));
                }
            }
            break;
        }

        for x in x0..=x1 {
            let b_n = roof_pal.sample(x, y, z0, base_y, peak_y);
            let b_s = roof_pal.sample(x, y, z1, base_y, peak_y);
            grid.set(x, y, z0, &orient_stair(b_n, Facing::South, false));
            grid.set(x, y, z1, &orient_stair(b_s, Facing::North, false));
        }
        for z in (z0 + 1)..z1 {
            let b_w = roof_pal.sample(x0, y, z, base_y, peak_y);
            let b_e = roof_pal.sample(x1, y, z, base_y, peak_y);
            grid.set(x0, y, z, &orient_stair(b_w, Facing::East, false));
            grid.set(x1, y, z, &orient_stair(b_e, Facing::West, false));
        }

        x0 += 1;
        x1 -= 1;
        z0 += 1;
        z1 -= 1;
        y += 1;
    }

    let reg = Region {
        min_x,
        max_x,
        min_y: base_y,
        max_y: peak_y,
        min_z,
        max_z,
    };
    grid.mark_building(reg);
    reg
}

#[allow(clippy::too_many_arguments)]
pub fn cone_roof(
    grid: &mut VoxelGrid,
    cx: i32,
    base_y: i32,
    cz: i32,
    radius: f64,
    height: i32,
    curve: f64,
    pal: &Palette,
) -> Region {
    let h = height.max(2);
    let max_y = base_y + h - 1;
    let r_i = radius.ceil() as i32;

    for step in 0..h {
        let t = step as f64 / (h - 1) as f64;
        let cur_r = radius * (1.0 - t).powf(curve.max(0.3));
        let y = base_y + step;

        if cur_r < 0.75 {
            let raw = pal.sample(cx, y, cz, base_y, max_y);
            let tip = stair_to_tip(raw);
            grid.set(cx, y, cz, &tip);
            continue;
        }

        let ri = cur_r.ceil() as i32;
        let inner = (cur_r - 1.15).max(0.0).powi(2);
        let outer = (cur_r + 0.25).powi(2);

        for dz in -ri..=ri {
            for dx in -ri..=ri {
                let d2 = (dx * dx + dz * dz) as f64;
                if d2 <= outer && d2 >= inner {
                    let (x, z) = (cx + dx, cz + dz);
                    let raw = pal.sample(x, y, z, base_y, max_y);
                    let is_cardinal = (dx.abs() - dz.abs()).abs() > 0;
                    let placed = if raw.contains("_stairs") && is_cardinal && cur_r >= 1.6 {
                        let f = if dx.abs() > dz.abs() {
                            if dx > 0 { Facing::West } else { Facing::East }
                        } else if dz > 0 {
                            Facing::North
                        } else {
                            Facing::South
                        };
                        orient_stair(raw, f, false)
                    } else {
                        stair_to_solid(raw)
                    };
                    grid.set(x, y, z, &placed);
                }
            }
        }
    }

    let reg = Region {
        min_x: cx - r_i,
        max_x: cx + r_i,
        min_y: base_y,
        max_y,
        min_z: cz - r_i,
        max_z: cz + r_i,
    };
    grid.mark_building(reg);
    reg
}

#[allow(clippy::too_many_arguments)]
pub fn arch(
    grid: &mut VoxelGrid,
    cx: i32,
    base_y: i32,
    cz: i32,
    outward: Facing,
    width: i32,
    height: i32,
    depth: i32,
    frame_pal: Option<&Palette>,
) {
    let (nx, nz) = outward.normal();
    let (tx, tz) = outward.tangent();
    let w = width.max(3);
    let h = height.max(3);
    let half_w = (w - 1) as f64 / 2.0;
    let arch_r = half_w.max(1.0);
    let straight_h = (h as f64 - arch_r).max(1.0);
    let span = half_w.ceil() as i32;

    let left_dir = if tx > 0 {
        Facing::West
    } else if tx < 0 {
        Facing::East
    } else if tz > 0 {
        Facing::North
    } else {
        Facing::South
    };
    let right_dir = left_dir.opposite();
    let d_count = depth.max(1);

    for d_step in 0..d_count {
        let (bx, bz) = (cx - nx * d_step, cz - nz * d_step);
        for dy in 0..=h {
            for i in -(span + 1)..=(span + 1) {
                let (fx, fy) = (i as f64, dy as f64);
                let inside = if fy <= straight_h {
                    fx.abs() <= half_w + 0.05
                } else {
                    let cy = fy - straight_h;
                    (fx * fx + cy * cy) <= (arch_r + 0.15).powi(2)
                };
                let (x, z) = (bx + tx * i, bz + tz * i);
                if inside && dy < h {
                    grid.clear(x, base_y + dy, z);
                    grid.mark_reserved(x, base_y + dy, z);
                    if dy == 0 && grid.is_air(x, base_y - 1, z) {
                        let floor_b = frame_pal
                            .map(|p| p.sample(x, base_y - 1, z, base_y - 1, base_y).to_string())
                            .unwrap_or_else(|| "minecraft:stone_bricks".to_string());
                        grid.set(x, base_y - 1, z, &floor_b);
                    }
                } else if let Some(pal) = frame_pal {
                    let on_border = if fy <= straight_h {
                        fx.abs() <= half_w + 1.15
                    } else {
                        let cy = fy - straight_h;
                        (fx * fx + cy * cy) <= (arch_r + 1.25).powi(2)
                    };
                    if on_border {
                        let b = pal.sample(x, base_y + dy, z, base_y, base_y + h);
                        grid.set(x, base_y + dy, z, b);
                        if dy == 0 {
                            let min_support = (base_y - 6)
                                .max(grid.floor_at_opt(x, z, base_y - 1).unwrap_or(base_y - 2));
                            for py in min_support..base_y {
                                if grid.is_air(x, py, z) {
                                    let sb = pal.sample(x, py, z, min_support, base_y);
                                    grid.set(x, py, z, sb);
                                }
                            }
                        }
                    }
                }
            }
        }

        let haunch_y = base_y + h - 1;
        let sample_mat = frame_pal
            .map(|p| p.sample(bx, haunch_y, bz, base_y, base_y + h).to_string())
            .unwrap_or_else(|| {
                let b = grid.get(bx + tx * (span + 1), base_y + 1, bz + tz * (span + 1));
                if b == "minecraft:air" {
                    "minecraft:stone_bricks".to_string()
                } else {
                    b.to_string()
                }
            });

        if let Some(st) = solid_to_stair(&sample_mat) {
            let lx = bx - tx * span;
            let lz = bz - tz * span;
            let rx = bx + tx * span;
            let rz = bz + tz * span;
            if grid.is_air(lx, haunch_y, lz) {
                grid.set(lx, haunch_y, lz, &orient_stair(&st, left_dir, true));
            }
            if grid.is_air(rx, haunch_y, rz) {
                grid.set(rx, haunch_y, rz, &orient_stair(&st, right_dir, true));
            }
        }
        if w >= 5 {
            let sl = stair_to_slab(&sample_mat);
            if base_block_id(&sl).ends_with("_slab") && grid.is_air(bx, haunch_y, bz) {
                grid.set(bx, haunch_y, bz, &with_props(&sl, "type=top"));
            }
        }
    }

    for extra in 1..=2 {
        let (bx, bz) = (
            cx - nx * (d_count - 1 + extra),
            cz - nz * (d_count - 1 + extra),
        );
        let mut hit_wall = false;
        for dy in 0..(h - 1).min(3) {
            if !grid.is_air(bx, base_y + dy, bz) {
                hit_wall = true;
                break;
            }
        }
        if !hit_wall {
            break;
        }
        for dy in 0..(h - 1).min(3) {
            for i in -span..=span {
                let (x, z) = (bx + tx * i, bz + tz * i);
                if (i as f64).abs() <= half_w {
                    grid.clear(x, base_y + dy, z);
                    grid.mark_reserved(x, base_y + dy, z);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn balcony(
    grid: &mut VoxelGrid,
    room: Region,
    wall: Facing,
    offset: i32,
    width: i32,
    depth: i32,
    mat: &str,
    rail: &str,
) -> Region {
    let (nx, nz) = wall.normal();
    let (tx, tz) = wall.tangent();
    let w = width.clamp(3, 11);
    let d = depth.clamp(2, 4);
    let half_lo = -(w / 2);
    let half_hi = half_lo + w - 1;
    let deck_y = room.min_y;

    let (anchor_x, anchor_z) = match wall {
        Facing::North => (
            clamp_safe(room.center_x() + tx * offset, room.min_x + 2, room.max_x - 2),
            room.min_z,
        ),
        Facing::South => (
            clamp_safe(room.center_x() + tx * offset, room.min_x + 2, room.max_x - 2),
            room.max_z,
        ),
        Facing::West => (
            room.min_x,
            clamp_safe(room.center_z() + tz * offset, room.min_z + 2, room.max_z - 2),
        ),
        Facing::East => (
            room.max_x,
            clamp_safe(room.center_z() + tz * offset, room.min_z + 2, room.max_z - 2),
        ),
    };

    let deck_solid = stair_to_solid(mat);
    let bracket_stair =
        solid_to_stair(mat).unwrap_or_else(|| "minecraft:spruce_stairs".to_string());
    let has_bracket = base_block_id(&bracket_stair).ends_with("_stairs");

    let (mut min_x, mut max_x) = (anchor_x + nx, anchor_x + nx);
    let (mut min_z, mut max_z) = (anchor_z + nz, anchor_z + nz);

    for dist in 1..=d {
        for i in half_lo..=half_hi {
            let x = anchor_x + nx * dist + tx * i;
            let z = anchor_z + nz * dist + tz * i;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);

            grid.set(x, deck_y, z, &deck_solid);
            grid.clear(x, deck_y + 1, z);
            grid.clear(x, deck_y + 2, z);
            grid.clear(x, deck_y + 3, z);

            let is_front = dist == d;
            let is_side = i == half_lo || i == half_hi;
            if is_front || is_side {
                grid.set(x, deck_y + 1, z, rail);
                if is_front && is_side {
                    grid.set(x, deck_y + 2, z, "minecraft:lantern[hanging=false]");
                }
            }

            if dist == 1 && has_bracket && (i == half_lo || i == half_hi || i == 0) {
                if grid.is_air(x, deck_y - 1, z) {
                    grid.set(
                        x,
                        deck_y - 1,
                        z,
                        &orient_stair(&bracket_stair, wall.opposite(), true),
                    );
                }
            }
            grid.mark_building_col(x, z);
        }
    }

    let door_mat = format!("minecraft:{}_door", normalize_wood_prefix(mat));
    door(
        grid,
        anchor_x,
        deck_y + 1,
        anchor_z,
        wall,
        &door_mat,
        None,
        None,
    );

    Region {
        min_x,
        max_x,
        min_y: deck_y,
        max_y: deck_y + 2,
        min_z,
        max_z,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn staircase(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    facing: Facing,
    steps: i32,
    width: i32,
    stair_block: &str,
) -> Region {
    let (dx, dz) = facing.normal();
    let (tx, tz) = facing.tangent();
    let count = steps.max(1);
    let w = width.max(1);
    let start_w = -(w / 2);
    let end_w = start_w + w - 1;
    let support = stair_to_solid(stair_block);
    let stair_state = orient_stair(stair_block, facing, false);

    let (mut min_x, mut max_x) = (x, x);
    let (mut min_y, mut max_y) = (y, y);
    let (mut min_z, mut max_z) = (z, z);

    for i in 0..count {
        let sy = y + i;
        for wi in start_w..=end_w {
            let sx = x + dx * i + tx * wi;
            let sz = z + dz * i + tz * wi;
            for head in 1..=3 {
                grid.clear(sx, sy + head, sz);
                grid.mark_reserved(sx, sy + head, sz);
            }
            grid.set(sx, sy, sz, &stair_state);
            if i > 0 {
                grid.set(sx, sy - 1, sz, &support);
            }
            grid.mark_stairwell(sx, sy, sz);
            grid.mark_reserved(sx, sy, sz);

            min_x = min_x.min(sx);
            max_x = max_x.max(sx);
            min_y = min_y.min(sy);
            max_y = max_y.max(sy);
            min_z = min_z.min(sz);
            max_z = max_z.max(sz);
        }
    }

    for wi in start_w..=end_w {
        let ex0 = x - dx + tx * wi;
        let ez0 = z - dz + tz * wi;
        grid.mark_reserved(ex0, y, ez0);
        grid.mark_reserved(ex0, y + 1, ez0);

        let ex1 = x + dx * count + tx * wi;
        let ez1 = z + dz * count + tz * wi;
        grid.mark_reserved(ex1, y + count, ez1);
        grid.mark_reserved(ex1, y + count + 1, ez1);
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

pub fn room_staircase(
    grid: &mut VoxelGrid,
    room: Region,
    stair_block: &str,
    width: i32,
    preferred_wall: Option<Facing>,
) -> Region {
    let steps = (room.max_y - room.min_y).max(1);
    let in_min_x = room.min_x + 1;
    let in_max_x = room.max_x - 1;
    let in_min_z = room.min_z + 1;
    let in_max_z = room.max_z - 1;
    let in_w = (in_max_x - in_min_x + 1).max(1);
    let in_d = (in_max_z - in_min_z + 1).max(1);
    let w = width.clamp(1, 2).min(in_w.min(in_d));
    let start_y = room.min_y + 1;

    struct Candidate {
        ascend: Facing,
        sx: i32,
        sz: i32,
        inward: Facing,
        steps: i32,
        score: i32,
    }

    let mut best: Option<Candidate> = None;

    for wall in Facing::ALL {
        let (inward, span, dirs) = match wall {
            Facing::North => (Facing::South, in_w, [Facing::East, Facing::West]),
            Facing::South => (Facing::North, in_w, [Facing::East, Facing::West]),
            Facing::West => (Facing::East, in_d, [Facing::South, Facing::North]),
            Facing::East => (Facing::West, in_d, [Facing::South, Facing::North]),
        };

        let fit_steps = steps.min((span - 1).max(1));
        if fit_steps < 2 {
            continue;
        }
        let pad = if span >= fit_steps + 2 { 1 } else { 0 };

        for ascend in dirs {
            let (sx, sz) = match (wall, ascend) {
                (Facing::North, Facing::East) => (in_min_x + pad, in_min_z),
                (Facing::North, Facing::West) => (in_max_x - pad, in_min_z),
                (Facing::South, Facing::East) => (in_min_x + pad, in_max_z),
                (Facing::South, Facing::West) => (in_max_x - pad, in_max_z),
                (Facing::West, Facing::South) => (in_min_x, in_min_z + pad),
                (Facing::West, Facing::North) => (in_min_x, in_max_z - pad),
                (Facing::East, Facing::South) => (in_max_x, in_min_z + pad),
                (Facing::East, Facing::North) => (in_max_x, in_max_z - pad),
                _ => continue,
            };

            let (adx, adz) = ascend.normal();
            let (idx, idz) = inward.normal();

            let mut score = 0i32;
            if preferred_wall == Some(wall) {
                score += 60;
            }
            if span >= steps + 2 {
                score += 40;
            }
            if fit_steps == steps {
                score += 50;
            } else {
                score -= (steps - fit_steps) * 40;
            }

            let mut min_door_dist = 999i32;
            for i in -1..=(fit_steps + 1) {
                for wi in 0..w {
                    let cx = sx + adx * i + idx * wi;
                    let cz = sz + adz * i + idz * wi;
                    for &(dx, dy, dz) in grid.door_cells() {
                        if (dy - start_y).abs() <= 2 {
                            let d = (cx - dx).abs() + (cz - dz).abs();
                            min_door_dist = min_door_dist.min(d);
                        }
                    }
                    if grid.is_near_door(cx, start_y, cz, 2) {
                        score -= 500;
                    }
                    if grid.is_reserved(cx, start_y, cz) {
                        score -= 200;
                    }
                }
            }
            score += min_door_dist.min(12) * 15;

            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(Candidate {
                    ascend,
                    sx,
                    sz,
                    inward,
                    steps: fit_steps,
                    score,
                });
            }
        }
    }

    let Some(c) = best else {
        return staircase(
            grid,
            in_min_x + 1,
            start_y,
            in_min_z + 1,
            Facing::East,
            steps,
            1,
            stair_block,
        );
    };

    let (adx, adz) = c.ascend.normal();
    let (idx, idz) = c.inward.normal();
    let support = stair_to_solid(stair_block);
    let stair_state = orient_stair(stair_block, c.ascend, false);
    let rail = format!("minecraft:{}_fence", normalize_wood_prefix(stair_block));
    let in_interior = |x: i32, z: i32| {
        x >= in_min_x && x <= in_max_x && z >= in_min_z && z <= in_max_z
    };

    let (mut min_x, mut max_x) = (c.sx, c.sx);
    let (mut min_y, mut max_y) = (start_y, start_y);
    let (mut min_z, mut max_z) = (c.sz, c.sz);

    for i in 0..c.steps {
        let sy = start_y + i;
        for wi in 0..w {
            let x = c.sx + adx * i + idx * wi;
            let z = c.sz + adz * i + idz * wi;
            for head in 1..=3 {
                grid.clear(x, sy + head, z);
                grid.mark_reserved(x, sy + head, z);
            }
            grid.set(x, sy, z, &stair_state);
            if i > 0 {
                grid.set(x, sy - 1, z, &support);
            }
            grid.mark_stairwell(x, sy, z);
            grid.mark_reserved(x, sy, z);

            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(sy);
            max_y = max_y.max(sy);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
    }

    for wi in 0..w {
        let bx = c.sx - adx + idx * wi;
        let bz = c.sz - adz + idz * wi;
        if in_interior(bx, bz) && !grid.is_near_door(bx, start_y, bz, 0) {
            grid.clear(bx, start_y, bz);
            grid.clear(bx, start_y + 1, bz);
            grid.mark_reserved(bx, start_y, bz);
            grid.mark_reserved(bx, start_y + 1, bz);
        }

        let top_y = room.max_y + 1;
        let tx = c.sx + adx * c.steps + idx * wi;
        let tz = c.sz + adz * c.steps + idz * wi;
        if in_interior(tx, tz) && !grid.is_near_door(tx, top_y, tz, 0) {
            grid.clear(tx, top_y, tz);
            grid.clear(tx, top_y + 1, tz);
            grid.clear(tx, top_y + 2, tz);
            grid.mark_reserved(tx, top_y, tz);
            grid.mark_reserved(tx, top_y + 1, tz);
            grid.mark_reserved(tx, top_y + 2, tz);
        }
    }

    let rail_y = room.max_y + 1;
    for i in 0..c.steps {
        let rx = c.sx + adx * i + idx * w;
        let rz = c.sz + adz * i + idz * w;
        if in_interior(rx, rz)
            && grid.has_solid_floor(rx, room.max_y, rz)
            && grid.is_air(rx, rail_y, rz)
            && !grid.is_near_door(rx, rail_y, rz, 1)
        {
            grid.set(rx, rail_y, rz, &rail);
            grid.mark_reserved(rx, rail_y, rz);
        }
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

pub fn room_door_position(room: Region, wall: Facing, offset: i32, double: bool) -> (i32, i32) {
    let margin = if double { 2 } else { 1 };
    let x = clamp_safe(room.center_x().saturating_add(offset), room.min_x + margin, room.max_x - margin);
    let z = clamp_safe(room.center_z().saturating_add(offset), room.min_z + margin, room.max_z - margin);
    match wall {
        Facing::North => (x, room.min_z),
        Facing::South => (x, room.max_z),
        Facing::West => (room.min_x, z),
        Facing::East => (room.max_x, z),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn room_door(
    grid: &mut VoxelGrid,
    room: Region,
    wall: Facing,
    offset: i32,
    door_block: &str,
    frame_block: Option<&str>,
    steps_block: Option<&str>,
    double: bool,
) {
    let y = room.min_y + 1;
    let (x, z) = room_door_position(room, wall, offset, double);
    if double {
        double_door(grid, x, y, z, wall, door_block, frame_block, steps_block);
    } else {
        door(grid, x, y, z, wall, door_block, frame_block, steps_block);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn room_window(
    grid: &mut VoxelGrid,
    room: Region,
    wall: Facing,
    offset: i32,
    width: i32,
    height: i32,
    glass_block: &str,
    sill_block: Option<&str>,
    shutter_block: Option<&str>,
    flower_block: Option<&str>,
) {
    let (tx, tz) = wall.tangent();
    let y = room.min_y + 2;
    let half = (width.max(1) / 2) + 1;
    let (cx, cz) = match wall {
        Facing::North => (
            clamp_safe(room.center_x() + tx * offset, room.min_x + half, room.max_x - half),
            room.min_z,
        ),
        Facing::South => (
            clamp_safe(room.center_x() + tx * offset, room.min_x + half, room.max_x - half),
            room.max_z,
        ),
        Facing::West => (
            room.min_x,
            clamp_safe(room.center_z() + tz * offset, room.min_z + half, room.max_z - half),
        ),
        Facing::East => (
            room.max_x,
            clamp_safe(room.center_z() + tz * offset, room.min_z + half, room.max_z - half),
        ),
    };

    window(
        grid,
        cx,
        y,
        cz,
        wall,
        width,
        height.min((room.height() - 2).max(1)),
        glass_block,
        sill_block,
        shutter_block,
        flower_block,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn door(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    outward: Facing,
    door_block: &str,
    frame_block: Option<&str>,
    steps_block: Option<&str>,
) {
    let (nx, nz) = outward.normal();
    let (tx, tz) = outward.tangent();

    for &step in &[-2, -1, 0, 1] {
        let cx = x + nx * step;
        let cz = z + nz * step;
        if step >= -1 {
            grid.clear(cx, y, cz);
            grid.clear(cx, y + 1, cz);
        }
        grid.mark_reserved(cx, y, cz);
        grid.mark_reserved(cx, y + 1, cz);
    }
    grid.mark_door(x, y, z);

    let f = outward.opposite().as_str();
    grid.set(
        x,
        y,
        z,
        &with_props(
            door_block,
            &format!("facing={f},half=lower,hinge=left,open=false"),
        ),
    );
    grid.set(
        x,
        y + 1,
        z,
        &with_props(
            door_block,
            &format!("facing={f},half=upper,hinge=left,open=false"),
        ),
    );

    if let Some(fb) = frame_block {
        let jamb = orient_axis_block(fb, Axis::Y);
        let lintel_axis = if tx != 0 { Axis::X } else { Axis::Z };
        let lintel = orient_axis_block(fb, lintel_axis);
        for dy in 0..=2 {
            grid.set(x - tx, y + dy, z - tz, &jamb);
            grid.set(x + tx, y + dy, z + tz, &jamb);
        }
        grid.set(x, y + 2, z, &lintel);

        let hood_slab = with_props(
            &format!("minecraft:{}_slab", normalize_wood_prefix(fb)),
            "type=bottom",
        );
        if grid.is_air(x + nx, y + 2, z + nz) {
            grid.set(x + nx, y + 2, z + nz, &hood_slab);
        }
        if grid.is_air(x + nx + tx, y + 1, z + nz + tz) && !grid.is_air(x + tx, y + 1, z + tz) {
            grid.set(
                x + nx + tx,
                y + 1,
                z + nz + tz,
                &format!("minecraft:wall_torch[facing={}]", outward.as_str()),
            );
        }
    }

    if let Some(sb) = steps_block {
        build_entry_steps(grid, x, y, z, outward, sb);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn double_door(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    outward: Facing,
    door_block: &str,
    frame_block: Option<&str>,
    steps_block: Option<&str>,
) {
    let (nx, nz) = outward.normal();
    let door_facing = outward.opposite();
    let (rx, rz) = door_facing.rotate_right().normal();
    let f = door_facing.as_str();

    let (x_l, z_l) = (x, z);
    let (x_r, z_r) = (x + rx, z + rz);

    for &(dx, dz) in &[(x_l, z_l), (x_r, z_r)] {
        for &step in &[-2, -1, 0, 1] {
            let cx = dx + nx * step;
            let cz = dz + nz * step;
            if step >= -1 {
                grid.clear(cx, y, cz);
                grid.clear(cx, y + 1, cz);
            }
            grid.mark_reserved(cx, y, cz);
            grid.mark_reserved(cx, y + 1, cz);
        }
        grid.mark_door(dx, y, dz);
    }

    grid.set(
        x_l,
        y,
        z_l,
        &with_props(
            door_block,
            &format!("facing={f},half=lower,hinge=left,open=false"),
        ),
    );
    grid.set(
        x_l,
        y + 1,
        z_l,
        &with_props(
            door_block,
            &format!("facing={f},half=upper,hinge=left,open=false"),
        ),
    );
    grid.set(
        x_r,
        y,
        z_r,
        &with_props(
            door_block,
            &format!("facing={f},half=lower,hinge=right,open=false"),
        ),
    );
    grid.set(
        x_r,
        y + 1,
        z_r,
        &with_props(
            door_block,
            &format!("facing={f},half=upper,hinge=right,open=false"),
        ),
    );

    if let Some(fb) = frame_block {
        let jamb = orient_axis_block(fb, Axis::Y);
        let lintel_axis = if rx != 0 { Axis::X } else { Axis::Z };
        let lintel = orient_axis_block(fb, lintel_axis);
        for dy in 0..=2 {
            grid.set(x_l - rx, y + dy, z_l - rz, &jamb);
            grid.set(x_r + rx, y + dy, z_r + rz, &jamb);
        }
        grid.set(x_l, y + 2, z_l, &lintel);
        grid.set(x_r, y + 2, z_r, &lintel);
    }

    if let Some(sb) = steps_block {
        build_entry_steps(grid, x_l, y, z_l, outward, sb);
        build_entry_steps(grid, x_r, y, z_r, outward, sb);
    }
}

fn build_entry_steps(grid: &mut VoxelGrid, x: i32, y: i32, z: i32, outward: Facing, sb: &str) {
    let (nx, nz) = outward.normal();
    let support = stair_to_solid(sb);
    let stair_state = orient_stair(sb, outward.opposite(), false);
    let mut step_y = y - 1;
    for dist in 1..=6 {
        let sx = x + nx * dist;
        let sz = z + nz * dist;
        let Some(ground_y) = grid.floor_at_opt(sx, sz, y) else {
            break;
        };
        if ground_y >= step_y {
            break;
        }
        for head in 1..=3 {
            grid.clear(sx, step_y + head, sz);
        }
        grid.set(sx, step_y, sz, &stair_state);
        for py in (ground_y + 1)..step_y {
            grid.set(sx, py, sz, &support);
        }
        grid.mark_building_col(sx, sz);
        step_y -= 1;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn window(
    grid: &mut VoxelGrid,
    cx: i32,
    base_y: i32,
    cz: i32,
    outward: Facing,
    width: i32,
    height: i32,
    glass_block: &str,
    sill_block: Option<&str>,
    shutter_block: Option<&str>,
    flower_block: Option<&str>,
) {
    let (nx, nz) = outward.normal();
    let (tx, tz) = outward.tangent();
    let w = width.max(1);
    let h = height.max(1);
    let start = -(w / 2);
    let end = start + w - 1;

    for dy in 0..h {
        for i in start..=end {
            let (wx, wz) = (cx + tx * i, cz + tz * i);
            if grid.is_near_door(wx, base_y + dy, wz, 0) {
                continue;
            }
            grid.set(wx, base_y + dy, wz, glass_block);
        }
        if let Some(sh) = shutter_block {
            let trap = with_props(
                sh,
                &format!("facing={},half=bottom,open=true", outward.as_str()),
            );
            let (lx, lz) = (cx + tx * (start - 1) + nx, cz + tz * (start - 1) + nz);
            let (rx, rz) = (cx + tx * (end + 1) + nx, cz + tz * (end + 1) + nz);
            if grid.is_air(lx, base_y + dy, lz) && !grid.is_near_door(lx, base_y + dy, lz, 1) {
                grid.set(lx, base_y + dy, lz, &trap);
            }
            if grid.is_air(rx, base_y + dy, rz) && !grid.is_near_door(rx, base_y + dy, rz, 1) {
                grid.set(rx, base_y + dy, rz, &trap);
            }
        }
    }

    if let Some(sb) = sill_block {
        let shelf = base_block_id(sb).ends_with("_shelf");
        let sill = if shelf {with_props(sb, &format!("facing={}", outward.as_str()))}
            else { orient_stair(sb, outward.opposite(), true) };
        let lintel_slab = with_props(&stair_to_slab(sb), "type=bottom");
        let lintel_stair = orient_stair(sb, outward.opposite(), false);
        let pot = flower_block.map(to_potted_flower);
        for i in start..=end {
            let sx = cx + tx * i + nx;
            let sz = cz + tz * i + nz;
            if grid.is_air(sx, base_y - 1, sz)
                || base_block_id(grid.get(sx, base_y - 1, sz)).ends_with("_stairs")
            {
                grid.set(sx, base_y - 1, sz, &sill);
            }
            if let Some(ref p) = pot {
                if grid.is_air(sx, base_y, sz)
                    && (w <= 2 || i == 0 || (w >= 3 && (i == start || i == end)))
                {
                    grid.set(sx, base_y, sz, p);
                }
            }
            if !shelf && grid.is_air(sx, base_y + h, sz) {
                let top_piece = if w >= 3 && (i == start || i == end) {
                    &lintel_stair
                } else {
                    &lintel_slab
                };
                grid.set(sx, base_y + h, sz, top_piece);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn porch(
    grid: &mut VoxelGrid,
    base: Region,
    outward: Facing,
    depth: i32,
    deck_pal: &Palette,
    rail_block: &str,
    roof_block: &str,
) -> Region {
    let d = depth.clamp(2, 5);
    let (nx, nz) = outward.normal();
    let (tx, tz) = outward.tangent();

    let mut detected_door: Option<(i32, i32, i32)> = None;
    for &(dx, dy, dz) in grid.door_cells() {
        let on_wall = match outward {
            Facing::North => dz == base.min_z && dx >= base.min_x && dx <= base.max_x,
            Facing::South => dz == base.max_z && dx >= base.min_x && dx <= base.max_x,
            Facing::West => dx == base.min_x && dz >= base.min_z && dz <= base.max_z,
            Facing::East => dx == base.max_x && dz >= base.min_z && dz <= base.max_z,
        };
        if on_wall && dy >= base.min_y && dy <= base.max_y + 4 {
            detected_door = Some((dx, dy, dz));
            break;
        }
    }

    let (deck_y, roof_y) = if let Some((_, door_y, _)) = detected_door {
        (door_y - 1, door_y + 3)
    } else if base.height() <= 3 {
        let dy = base.max_y + 1;
        (dy, dy + 4)
    } else {
        let dy = base.min_y;
        (dy, (dy + 4).min(base.max_y))
    };

    let span = match outward {
        Facing::North | Facing::South => base.width(),
        Facing::East | Facing::West => base.depth(),
    };
    let half_lo = -((span - 1) / 2);
    let half_hi = span / 2;

    let (anchor_x, anchor_z) = match outward {
        Facing::North => (base.center_x(), base.min_z),
        Facing::South => (base.center_x(), base.max_z),
        Facing::East => (base.max_x, base.center_z()),
        Facing::West => (base.min_x, base.center_z()),
    };

    let entry_center = if let Some((dx, _, dz)) = detected_door {
        clamp_safe((dx - anchor_x) * tx + (dz - anchor_z) * tz, half_lo + 1, half_hi - 1)
    } else {
        0
    };
    let entry_half = if span >= 7 { 1 } else { 0 };

    let post_block = stair_to_solid(rail_block);
    let slab_block = stair_to_slab(roof_block);
    let roof_stair = solid_to_stair(roof_block).unwrap_or_else(|| slab_block.clone());
    let has_roof_stair = base_block_id(&roof_stair).ends_with("_stairs");

    let (mut min_x, mut max_x) = (anchor_x + nx, anchor_x + nx);
    let (mut min_z, mut max_z) = (anchor_z + nz, anchor_z + nz);

    for dist in 1..=d {
        for i in half_lo..=half_hi {
            let x = anchor_x + nx * dist + tx * i;
            let z = anchor_z + nz * dist + tz * i;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);

            for y in (deck_y + 1)..=roof_y {
                grid.clear(x, y, z);
            }
            let b = deck_pal.sample(x, deck_y, z, deck_y, deck_y);
            grid.set(x, deck_y, z, b);

            let is_front = dist == d;
            let is_side = i == half_lo || i == half_hi;
            let is_corner = is_front && is_side;
            let need_pier = is_corner
                || (is_front && (i - half_lo) % 3 == 0)
                || (is_side && dist % 3 == 0);
            if need_pier {
                if let Some(ground) = grid.floor_at_opt(x, z, deck_y - 1) {
                    for py in ground..deck_y {
                        let sup = if py == deck_y - 1 {
                            "minecraft:stone_bricks"
                        } else {
                            &post_block
                        };
                        grid.set(x, py, z, sup);
                    }
                }
            }
            grid.mark_building_col(x, z);
        }
    }

    for dist in 1..=d {
        for i in half_lo..=half_hi {
            let x = anchor_x + nx * dist + tx * i;
            let z = anchor_z + nz * dist + tz * i;
            let is_front = dist == d;
            let is_side = i == half_lo || i == half_hi;
            let is_corner = is_front && is_side;
            let in_entry = is_front && (i - entry_center).abs() <= entry_half;
            let is_entry_post = is_front && (i - entry_center).abs() == entry_half + 1;

            if is_corner || is_entry_post {
                grid.set(x, deck_y + 1, z, "minecraft:stone_brick_wall");
                for y in (deck_y + 2)..roof_y {
                    grid.set(x, y, z, rail_block);
                }
            } else if (is_front || is_side) && !in_entry {
                grid.set(x, deck_y + 1, z, rail_block);
            }
        }
    }

    let step_stair = if roof_block.contains("_stairs") {
        roof_block.to_string()
    } else {
        format!("{}_stairs", normalize_wood_prefix(rail_block))
    };
    for i in (entry_center - entry_half)..=(entry_center + entry_half) {
        let ex = anchor_x + nx * d + tx * i;
        let ez = anchor_z + nz * d + tz * i;
        build_entry_steps(grid, ex, deck_y + 1, ez, outward, &step_stair);
    }

    for dist in 1..=(d + 1) {
        let drop = (dist - 1) / 2;
        let half_top = (dist - 1) % 2 == 0;
        let ry = (roof_y - drop).max(deck_y + 3);
        let piece = if dist == d + 1 && has_roof_stair {
            orient_stair(&roof_stair, outward.opposite(), false)
        } else if half_top {
            with_props(&slab_block, "type=top")
        } else {
            with_props(&slab_block, "type=bottom")
        };
        for i in half_lo..=half_hi {
            let x = anchor_x + nx * dist + tx * i;
            let z = anchor_z + nz * dist + tz * i;
            grid.set(x, ry, z, &piece);
            grid.mark_building_col(x, z);
        }
    }

    let lx = anchor_x + nx * d.min(2) + tx * entry_center;
    let lz = anchor_z + nz * d.min(2) + tz * entry_center;
    grid.set(lx, roof_y - 1, lz, "minecraft:lantern[hanging=true]");

    Region {
        min_x,
        max_x,
        min_y: deck_y,
        max_y: roof_y,
        min_z,
        max_z,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn chimney(
    grid: &mut VoxelGrid,
    x: i32,
    base_y: i32,
    z: i32,
    height: i32,
    size: i32,
    pal: &Palette,
    smoke: bool,
) -> Region {
    let h = height.max(3);
    let s = size.clamp(1, 2);
    let top_y = base_y + h - 1;

    for y in base_y..=top_y {
        for dz in 0..s {
            for dx in 0..s {
                let b = pal.sample(x + dx, y, z + dz, base_y, top_y);
                grid.set(x + dx, y, z + dz, b);
            }
        }
    }

    let sample_top = pal.sample(x, top_y, z, base_y, top_y).to_string();
    let cap_wall = stair_to_tip(&sample_top);
    let cap_slab = stair_to_slab(&sample_top);

    if smoke {
        if s == 1 {
            grid.set(x, top_y + 1, z, "minecraft:campfire[lit=true]");
            for dir in Facing::ALL {
                let (dx, dz) = dir.normal();
                grid.set(
                    x + dx,
                    top_y + 1,
                    z + dz,
                    &format!(
                        "minecraft:spruce_trapdoor[facing={},half=bottom,open=true]",
                        dir.as_str()
                    ),
                );
            }
        } else {
            grid.set(x, top_y + 1, z, "minecraft:campfire[lit=true]");
            grid.set(x + 1, top_y + 1, z, &cap_wall);
            grid.set(x, top_y + 1, z + 1, &cap_wall);
            grid.set(
                x + 1,
                top_y + 1,
                z + 1,
                &with_props(&cap_slab, "type=bottom"),
            );
        }
    } else {
        grid.set(x, top_y + 1, z, &cap_wall);
    }

    let reg = Region {
        min_x: x,
        max_x: x + s - 1,
        min_y: base_y,
        max_y: top_y + 1,
        min_z: z,
        max_z: z + s - 1,
    };
    grid.mark_building(reg);
    reg
}

fn try_place_bed(grid: &mut VoxelGrid, x: i32, y: i32, z: i32, facing: Facing, color: &str) -> bool {
    let col = normalize_color(color);
    let block = format!("minecraft:{col}_bed");

    let cell_is_free = |px: i32, py: i32, pz: i32| {
        let current = base_block_id(grid.get(px, py, pz));
        (current == "minecraft:air" || current.ends_with("_carpet"))
            && !grid.is_reserved(px, py, pz)
            && !grid.is_stairwell(px, py, pz)
    };
    let floor_is_valid = |px: i32, pz: i32| {
        grid.has_solid_floor(px, y - 1, pz)
            || base_block_id(grid.get(px, y - 1, pz)).ends_with("_carpet")
    };

    for foot_dir in [
        facing,
        facing.opposite(),
        facing.rotate_left(),
        facing.rotate_right(),
    ] {
        let (fx, fz) = foot_dir.normal();
        let foot_x = x + fx;
        let foot_z = z + fz;
        if !cell_is_free(x, y, z)
            || !cell_is_free(foot_x, y, foot_z)
            || !floor_is_valid(x, z)
            || !floor_is_valid(foot_x, foot_z)
            || !grid.is_air(x, y + 1, z)
            || !grid.is_air(foot_x, y + 1, foot_z)
        {
            continue;
        }

        let bed_facing = foot_dir.opposite();
        let f = bed_facing.as_str();
        grid.set(
            x,
            y,
            z,
            &format!("{block}[facing={f},occupied=false,part=head]"),
        );
        grid.set(
            foot_x,
            y,
            foot_z,
            &format!("{block}[facing={f},occupied=false,part=foot]"),
        );
        grid.mark_reserved(x, y, z);
        grid.mark_reserved(foot_x, y, foot_z);
        return true;
    }
    false
}

pub fn bed(grid: &mut VoxelGrid, x: i32, y: i32, z: i32, facing: Facing, color: &str) {
    let _ = try_place_bed(grid, x, y, z, facing, color);
}

pub fn place(
    grid: &mut VoxelGrid,
    x: i32,
    y: i32,
    z: i32,
    block: &str,
    facing_opt: Option<Facing>,
) {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);

    if let Some(col_prefix) = base
        .strip_prefix("minecraft:")
        .and_then(|s| s.strip_suffix("_bed"))
    {
        let dir = facing_opt.unwrap_or_else(|| auto_open_facing(grid, x, y, z));
        bed(grid, x, y, z, dir, col_prefix);
        return;
    }

    if base.ends_with("_door") {
        let outward = facing_opt.unwrap_or_else(|| auto_open_facing(grid, x, y, z));
        door(grid, x, y, z, outward, base, None, None);
        return;
    }

    if crate::core::voxel::is_lantern(base) {
        let has_below = !grid.is_air(x, y - 1, z);
        let has_above = !grid.is_air(x, y + 1, z);
        let hanging = !has_below && has_above;
        grid.set(x, y, z, &format!("{base}[hanging={hanging}]"));
        return;
    }

    if matches!(base, "minecraft:torch" | "minecraft:soul_torch") {
        if grid.is_air(x, y - 1, z) {
            let wall_id = if base.contains("soul") {
                "minecraft:soul_wall_torch"
            } else {
                "minecraft:wall_torch"
            };
            let dir = facing_opt.unwrap_or_else(|| auto_open_facing(grid, x, y, z));
            grid.set(x, y, z, &format!("{wall_id}[facing={}]", dir.as_str()));
            return;
        }
        grid.set(x, y, z, base);
        return;
    }

    let dir = facing_opt.unwrap_or_else(|| auto_open_facing(grid, x, y, z));

    if base.ends_with("_stairs") {
        let upside_down = norm.contains("half=top");
        grid.set(x, y, z, &orient_stair(base, dir, upside_down));
    } else if base.ends_with("_trapdoor") {
        let half = if norm.contains("half=top") {
            "top"
        } else {
            "bottom"
        };
        let open = if norm.contains("open=true") {
            "true"
        } else {
            "false"
        };
        grid.set(
            x,
            y,
            z,
            &with_props(
                base,
                &format!("facing={},half={half},open={open}", dir.as_str()),
            ),
        );
    } else if base.contains("log")
        || base.contains("pillar")
        || base.contains("stem")
        || base == "minecraft:hay_block"
        || base.ends_with("_chain")
    {
        let axis = match facing_opt {
            Some(Facing::East | Facing::West) => Axis::X,
            Some(Facing::North | Facing::South) => Axis::Z,
            None => Axis::Y,
        };
        grid.set(x, y, z, &orient_axis_block(base, axis));
    } else if base == "minecraft:grindstone" {
        grid.set(
            x,
            y,
            z,
            &format!("minecraft:grindstone[face=floor,facing={}]", dir.as_str()),
        );
    } else if base == "minecraft:ladder"
        || base == "minecraft:wall_torch"
        || base == "minecraft:soul_wall_torch"
        || base.ends_with("_wall_sign")
        || base.ends_with("_wall_banner")
        || base.ends_with("_fence_gate")
        || matches!(
            base,
            "minecraft:furnace"
                | "minecraft:blast_furnace"
                | "minecraft:smoker"
                | "minecraft:chest"
                | "minecraft:trapped_chest"
                | "minecraft:ender_chest"
                | "minecraft:barrel"
                | "minecraft:lectern"
                | "minecraft:loom"
                | "minecraft:stonecutter"
                | "minecraft:chiseled_bookshelf"
                | "minecraft:anvil"
                | "minecraft:chipped_anvil"
                | "minecraft:damaged_anvil"
                | "minecraft:campfire"
                | "minecraft:soul_campfire"
                | "minecraft:beehive"
                | "minecraft:bee_nest"
                | "minecraft:carved_pumpkin"
                | "minecraft:jack_o_lantern"
        )
    {
        grid.set(
            x,
            y,
            z,
            &with_props(&norm, &format!("facing={}", dir.as_str())),
        );
    } else {
        grid.set(x, y, z, &norm);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn furnish_wall(
    grid: &mut VoxelGrid,
    room: Region,
    wall: Facing,
    offset: i32,
    item: &str,
    wood: &str,
    accent: &str,
) {
    if room.width() < 3 || room.depth() < 3 || room.height() < 3 {
        return;
    }

    let y = room.min_y + 1;
    let into_room = wall.opposite();
    let (inx, inz) = into_room.normal();
    let (tx, tz) = wall.tangent();
    let (wx, wz) = wall.normal();

    let in_min_x = room.min_x + 1;
    let in_max_x = room.max_x - 1;
    let in_min_z = room.min_z + 1;
    let in_max_z = room.max_z - 1;

    let slot_safe = |grid: &VoxelGrid, sx: i32, sz: i32| -> bool {
        if grid.is_reserved(sx, y, sz)
            || grid.is_stairwell(sx, y, sz)
            || grid.is_near_door(sx, y, sz, 1)
            || !grid.has_solid_floor(sx, y - 1, sz)
        {
            return false;
        }
        let cur = base_block_id(grid.block_name(grid.get_id(sx, y, sz)));
        if cur != "minecraft:air" && !cur.ends_with("_carpet") {
            return false;
        }
        let behind = base_block_id(grid.block_name(grid.get_id(sx + wx, y, sz + wz)));
        !behind.ends_with("_door") && behind != "minecraft:air"
    };

    let (base_x, base_z) = match wall {
        Facing::North => (room.center_x() + tx * offset, in_min_z),
        Facing::South => (room.center_x() + tx * offset, in_max_z),
        Facing::West => (in_min_x, room.center_z() + tz * offset),
        Facing::East => (in_max_x, room.center_z() + tz * offset),
    };
    let mut cx = clamp_safe(base_x, in_min_x, in_max_x);
    let mut cz = clamp_safe(base_z, in_min_z, in_max_z);

    if !slot_safe(grid, cx, cz) {
        let max_shift = (in_max_x - in_min_x).max(in_max_z - in_min_z);
        let mut found = None;
        for step in 1..=max_shift {
            for &sign in &[1, -1] {
                let nx = cx + tx * step * sign;
                let nz = cz + tz * step * sign;
                if nx >= in_min_x
                    && nx <= in_max_x
                    && nz >= in_min_z
                    && nz <= in_max_z
                    && slot_safe(grid, nx, nz)
                {
                    found = Some((nx, nz));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let Some((fx, fz)) = found else {
            return;
        };
        cx = fx;
        cz = fz;
    }

    let w = normalize_wood_prefix(wood);
    let col = normalize_color(accent);
    let stairs = format!("minecraft:{w}_stairs");
    let slab_id = format!("minecraft:{w}_slab");
    let trapdoor = format!("minecraft:{w}_trapdoor");
    let f_in = into_room.as_str();
    let f_wall = wall.as_str();

    let slot_pos = |i: i32, depth: i32| -> Option<(i32, i32)> {
        let sx = cx + tx * i + inx * depth;
        let sz = cz + tz * i + inz * depth;
        if sx < in_min_x || sx > in_max_x || sz < in_min_z || sz > in_max_z {
            return None;
        }
        Some((sx, sz))
    };

    match item.trim().to_ascii_lowercase().as_str() {
        "bed" => {
            if !try_place_bed(grid, cx, y, cz, into_room, col) {
                return;
            }
            if let Some((bx, bz)) = slot_pos(1, 0) {
                if slot_safe(grid, bx, bz) {
                    grid.set(bx, y, bz, &format!("minecraft:barrel[facing={f_in}]"));
                    grid.set(bx, y + 1, bz, "minecraft:lantern[hanging=false]");
                }
            }
            if let Some((px, pz)) = slot_pos(-1, 0) {
                if slot_safe(grid, px, pz) {
                    grid.set(px, y, pz, "minecraft:decorated_pot");
                }
            }
        }
        "hearth" | "fireplace" => {
            grid.set(cx, y, cz, "minecraft:campfire[lit=true]");
            grid.set(cx, y + 1, cz, "minecraft:iron_bars");
            grid.set(
                cx,
                y + 2,
                cz,
                &orient_stair("minecraft:stone_brick_stairs", wall, true),
            );
            if room.max_y - y >= 3 {
                grid.set(cx, y + 3, cz, "minecraft:decorated_pot");
            }
            for &side in &[-1, 1] {
                if let Some((sx, sz)) = slot_pos(side, 0) {
                    if slot_safe(grid, sx, sz) {
                        grid.set(sx, y, sz, "minecraft:stone_bricks");
                        grid.set(sx, y + 1, sz, "minecraft:tuff_brick_wall");
                        grid.set(
                            sx,
                            y + 2,
                            sz,
                            &with_props("minecraft:stone_brick_slab", "type=top"),
                        );
                    }
                }
            }
        }
        "bookshelf" | "library" => {
            for i in -1..=1 {
                if let Some((sx, sz)) = slot_pos(i, 0) {
                    if !slot_safe(grid, sx, sz) {
                        continue;
                    }
                    let shelf_bot = if i == 0 {
                        format!("minecraft:chiseled_bookshelf[facing={f_in}]")
                    } else {
                        "minecraft:bookshelf".to_string()
                    };
                    let shelf_top = if i == 0 {
                        "minecraft:bookshelf".to_string()
                    } else {
                        format!("minecraft:chiseled_bookshelf[facing={f_in}]")
                    };
                    grid.set(sx, y, sz, &shelf_bot);
                    if room.max_y - y >= 2 {
                        grid.set(sx, y + 1, sz, &shelf_top);
                    }
                    if room.max_y - y >= 3 {
                        if i == 0 {
                            grid.set(sx, y + 2, sz, "minecraft:lantern[hanging=false]");
                        } else {
                            grid.set(sx, y + 2, sz, &with_props(&slab_id, "type=bottom"));
                        }
                    }
                }
            }
        }
        "kitchen" => {
            grid.set(cx, y, cz, &format!("minecraft:smoker[facing={f_in}]"));
            if let Some((lx, lz)) = slot_pos(-1, 0) {
                if slot_safe(grid, lx, lz) {
                    grid.set(lx, y, lz, "minecraft:water_cauldron[level=3]");
                }
            }
            if let Some((rx, rz)) = slot_pos(1, 0) {
                if slot_safe(grid, rx, rz) {
                    grid.set(rx, y, rz, &format!("minecraft:barrel[facing={f_in}]"));
                    grid.set(rx, y + 1, rz, "minecraft:flower_pot");
                }
            }
            if room.max_y - y >= 3 {
                for i in -1..=1 {
                    if let Some((sx, sz)) = slot_pos(i, 0) {
                        if slot_safe(grid, sx, sz) {
                            grid.set(sx, y + 2, sz, &with_props(&slab_id, "type=top"));
                        }
                    }
                }
            }
        }
        "forge" | "smith" | "smithing" => {
            grid.set(
                cx,
                y,
                cz,
                &format!("minecraft:blast_furnace[facing={f_in}]"),
            );
            grid.set(cx, y + 1, cz, "minecraft:tuff_brick_wall");
            if let Some((lx, lz)) = slot_pos(-1, 0) {
                if slot_safe(grid, lx, lz) {
                    grid.set(lx, y, lz, &format!("minecraft:anvil[facing={f_in}]"));
                }
            }
            if let Some((rx, rz)) = slot_pos(1, 0) {
                if slot_safe(grid, rx, rz) {
                    grid.set(rx, y, rz, "minecraft:smithing_table");
                    grid.set(
                        rx,
                        y + 1,
                        rz,
                        &format!("minecraft:grindstone[face=floor,facing={f_in}]"),
                    );
                }
            }
        }
        "desk" | "study" => {
            grid.set(cx, y, cz, &with_props(&slab_id, "type=top"));
            grid.set(cx, y + 1, cz, &format!("minecraft:lectern[facing={f_in}]"));
            for &side in &[-1, 1] {
                if let Some((sx, sz)) = slot_pos(side, 0) {
                    if slot_safe(grid, sx, sz) {
                        grid.set(sx, y, sz, &orient_stair(&stairs, wall, true));
                        if side == 1 {
                            grid.set(sx, y + 1, sz, "minecraft:potted_poppy");
                        } else {
                            grid.set(sx, y + 1, sz, "minecraft:lantern[hanging=false]");
                        }
                    }
                }
            }
            if let Some((chx, chz)) = slot_pos(0, 1) {
                let cur = base_block_id(grid.get(chx, y, chz));
                let chair_ok = (cur == "minecraft:air" || cur.ends_with("_carpet"))
                    && grid.has_solid_floor(chx, y - 1, chz)
                    && !grid.is_reserved(chx, y, chz)
                    && !grid.is_stairwell(chx, y, chz)
                    && !grid.is_near_door(chx, y, chz, 1);
                if chair_ok {
                    grid.set(chx, y, chz, &orient_stair(&stairs, into_room, false));
                }
            }
        }
        "storage" | "chest" => {
            grid.set(cx, y, cz, &format!("minecraft:chest[facing={f_in}]"));
            if let Some((rx, rz)) = slot_pos(1, 0) {
                if slot_safe(grid, rx, rz) {
                    grid.set(rx, y, rz, &format!("minecraft:chest[facing={f_in}]"));
                }
            }
            if let Some((lx, lz)) = slot_pos(-1, 0) {
                if slot_safe(grid, lx, lz) {
                    grid.set(lx, y, lz, &format!("minecraft:barrel[facing={f_in}]"));
                    if room.max_y - y >= 2 {
                        grid.set(lx, y + 1, lz, &format!("minecraft:barrel[facing={f_in}]"));
                    }
                }
            }
        }
        "bench" | "sofa" => {
            for i in -1..=1 {
                if let Some((sx, sz)) = slot_pos(i, 0) {
                    if slot_safe(grid, sx, sz) {
                        grid.set(sx, y, sz, &orient_stair(&stairs, wall, false));
                    }
                }
            }
            let left_dir = if tx > 0 {
                Facing::West
            } else if tx < 0 {
                Facing::East
            } else if tz > 0 {
                Facing::North
            } else {
                Facing::South
            };
            let right_dir = left_dir.opposite();
            if let Some((ax, az)) = slot_pos(-2, 0) {
                if grid.is_air(ax, y, az) && slot_safe(grid, ax, az) {
                    grid.set(
                        ax,
                        y,
                        az,
                        &format!(
                            "{trapdoor}[facing={},half=bottom,open=true]",
                            left_dir.as_str()
                        ),
                    );
                }
            }
            if let Some((ax, az)) = slot_pos(2, 0) {
                if grid.is_air(ax, y, az) && slot_safe(grid, ax, az) {
                    grid.set(
                        ax,
                        y,
                        az,
                        &format!(
                            "{trapdoor}[facing={},half=bottom,open=true]",
                            right_dir.as_str()
                        ),
                    );
                }
            }
        }
        "alchemy" | "brewing" => {
            grid.set(cx, y, cz, &with_props(&slab_id, "type=top"));
            grid.set(cx, y + 1, cz, "minecraft:brewing_stand");
            if let Some((lx, lz)) = slot_pos(-1, 0) {
                if slot_safe(grid, lx, lz) {
                    grid.set(lx, y, lz, "minecraft:water_cauldron[level=3]");
                }
            }
            if let Some((rx, rz)) = slot_pos(1, 0) {
                if slot_safe(grid, rx, rz) {
                    grid.set(rx, y, rz, "minecraft:bookshelf");
                    grid.set(rx, y + 1, rz, "minecraft:candle[candles=3,lit=true]");
                }
            }
        }
        "counter" | "bar" | "shop" => {
            for i in -1..=1 {
                if let Some((sx, sz)) = slot_pos(i, 0) {
                    if !slot_safe(grid, sx, sz) {
                        continue;
                    }
                    if i == 0 {
                        grid.set(sx, y, sz, "minecraft:crafting_table");
                        grid.set(sx, y + 1, sz, "minecraft:lantern[hanging=false]");
                    } else {
                        grid.set(sx, y, sz, &format!("minecraft:barrel[facing={f_in}]"));
                        if i == 1 {
                            grid.set(sx, y + 1, sz, "minecraft:decorated_pot");
                        }
                    }
                }
            }
        }
        _ => {
            grid.set(cx, y, cz, "minecraft:crafting_table");
            grid.set(cx, y + 1, cz, "minecraft:lantern[hanging=false]");
            if let Some((rx, rz)) = slot_pos(1, 0) {
                if slot_safe(grid, rx, rz) {
                    grid.set(rx, y, rz, &format!("minecraft:barrel[facing={f_wall}]"));
                }
            }
        }
    }
}

pub fn furnish_center(grid: &mut VoxelGrid, room: Region, item: &str, wood: &str, accent: &str) {
    let in_w = room.width() - 2;
    let in_d = room.depth() - 2;
    if in_w < 3 || in_d < 3 || room.height() < 3 {
        return;
    }

    let cx = room.center_x();
    let cz = room.center_z();
    let floor_y = room.min_y + 1;
    let ceil_y = room.max_y - 1;
    let w = normalize_wood_prefix(wood);
    let col = normalize_color(accent);
    let fence = format!("minecraft:{w}_fence");
    let stairs = format!("minecraft:{w}_stairs");
    let carpet = format!("minecraft:{col}_carpet");

    let cell_free = |grid: &VoxelGrid, x: i32, z: i32| -> bool {
        let current = base_block_id(grid.get(x, floor_y, z));
        (current == "minecraft:air" || current.ends_with("_carpet"))
            && grid.has_solid_floor(x, floor_y - 1, z)
            && !grid.is_reserved(x, floor_y, z)
            && !grid.is_stairwell(x, floor_y, z)
            && !grid.is_near_door(x, floor_y, z, 1)
    };

    match item.trim().to_ascii_lowercase().as_str() {
        "rug" | "carpet" => {
            let rx = ((in_w - 2) / 2).clamp(1, 4);
            let rz = ((in_d - 2) / 2).clamp(1, 4);
            let border = if col == "white" {
                "light_gray"
            } else {
                "white"
            };
            let border_carpet = format!("minecraft:{border}_carpet");
            for dz in -rz..=rz {
                for dx in -rx..=rx {
                    let (x, z) = (cx + dx, cz + dz);
                    if grid.is_air(x, floor_y, z)
                        && grid.has_solid_floor(x, floor_y - 1, z)
                        && !grid.is_stairwell(x, floor_y, z)
                    {
                        let is_edge = dx.abs() == rx || dz.abs() == rz;
                        grid.set(
                            x,
                            floor_y,
                            z,
                            if is_edge { &border_carpet } else { &carpet },
                        );
                    }
                }
            }
        }
        "table" | "dining" => {
            if !cell_free(grid, cx, cz) {
                return;
            }
            let wide_x = in_w >= in_d && in_w >= 5;
            let wide_z = in_d > in_w && in_d >= 5;
            if wide_x {
                for dx in -1..=1 {
                    let x = cx + dx;
                    if !cell_free(grid, x, cz) {
                        continue;
                    }
                    if dx == 0 {
                        grid.set(
                            x,
                            floor_y,
                            cz,
                            &with_props(&format!("minecraft:{w}_slab"), "type=top"),
                        );
                        grid.set(x, floor_y + 1, cz, "minecraft:lantern[hanging=false]");
                    } else {
                        grid.set(x, floor_y, cz, &fence);
                        grid.set(x, floor_y + 1, cz, &carpet);
                    }
                }
                if in_d >= 5 {
                    for &dz in &[-1, 1] {
                        let dir = if dz < 0 { Facing::North } else { Facing::South };
                        for &dx in &[-1, 1] {
                            if cell_free(grid, cx + dx, cz + dz) {
                                grid.set(
                                    cx + dx,
                                    floor_y,
                                    cz + dz,
                                    &orient_stair(&stairs, dir, false),
                                );
                            }
                        }
                    }
                }
            } else if wide_z {
                for dz in -1..=1 {
                    let z = cz + dz;
                    if !cell_free(grid, cx, z) {
                        continue;
                    }
                    if dz == 0 {
                        grid.set(
                            cx,
                            floor_y,
                            z,
                            &with_props(&format!("minecraft:{w}_slab"), "type=top"),
                        );
                        grid.set(cx, floor_y + 1, z, "minecraft:lantern[hanging=false]");
                    } else {
                        grid.set(cx, floor_y, z, &fence);
                        grid.set(cx, floor_y + 1, z, &carpet);
                    }
                }
                if in_w >= 5 {
                    for &dx in &[-1, 1] {
                        let dir = if dx < 0 { Facing::West } else { Facing::East };
                        for &dz in &[-1, 1] {
                            if cell_free(grid, cx + dx, cz + dz) {
                                grid.set(
                                    cx + dx,
                                    floor_y,
                                    cz + dz,
                                    &orient_stair(&stairs, dir, false),
                                );
                            }
                        }
                    }
                }
            } else {
                grid.set(cx, floor_y, cz, &fence);
                grid.set(
                    cx,
                    floor_y + 1,
                    cz,
                    &format!("minecraft:{w}_pressure_plate"),
                );
                for dir in [Facing::West, Facing::East] {
                    let (dx, dz) = dir.normal();
                    if cell_free(grid, cx + dx, cz + dz) {
                        grid.set(
                            cx + dx,
                            floor_y,
                            cz + dz,
                            &orient_stair(&stairs, dir, false),
                        );
                    }
                }
            }
        }
        "chandelier" | "light" => {
            if ceil_y <= floor_y + 1
                || grid.is_air(cx, room.max_y, cz)
                || !grid.is_air(cx, ceil_y, cz)
                || grid.is_reserved(cx, ceil_y, cz)
            {
                return;
            }
            if in_w >= 5 && in_d >= 5 && ceil_y - floor_y >= 3 {
                let arm_y = ceil_y - 1;
                grid.set(cx, ceil_y, cz, "minecraft:iron_chain[axis=y]");
                if grid.is_air(cx, arm_y, cz) && !grid.is_reserved(cx, arm_y, cz) {
                    grid.set(cx, arm_y, cz, &fence);
                }
                for dir in Facing::ALL {
                    let (dx, dz) = dir.normal();
                    let (ax, az) = (cx + dx, cz + dz);
                    if grid.is_air(ax, arm_y, az) && !grid.is_reserved(ax, arm_y, az) {
                        grid.set(ax, arm_y, az, &fence);
                        if arm_y - 1 > floor_y + 1
                            && grid.is_air(ax, arm_y - 1, az)
                            && !grid.is_reserved(ax, arm_y - 1, az)
                        {
                            grid.set(
                                ax,
                                arm_y - 1,
                                az,
                                "minecraft:lantern[hanging=true]",
                            );
                        }
                    }
                }
            } else {
                grid.set(cx, ceil_y, cz, "minecraft:lantern[hanging=true]");
            }
        }
        "hearth_pit" | "firepit" => {
            if !cell_free(grid, cx, cz) {
                return;
            }
            grid.set(cx, floor_y, cz, "minecraft:campfire[lit=true]");
            for dir in Facing::ALL {
                let (dx, dz) = dir.normal();
                if cell_free(grid, cx + dx, cz + dz) {
                    grid.set(
                        cx + dx,
                        floor_y,
                        cz + dz,
                        &with_props("minecraft:tuff_brick_slab", "type=bottom"),
                    );
                }
            }
            if ceil_y - floor_y >= 3
                && !grid.is_air(cx, room.max_y, cz)
                && grid.is_air(cx, ceil_y, cz)
                && !grid.is_reserved(cx, ceil_y, cz)
            {
                grid.set(cx, ceil_y, cz, "minecraft:tuff_brick_wall");
                if grid.is_air(cx, ceil_y - 1, cz) && !grid.is_reserved(cx, ceil_y - 1, cz) {
                    grid.set(cx, ceil_y - 1, cz, "minecraft:iron_bars");
                }
            }
        }
        _ => {}
    }
}

fn orient_axis_block(block: &str, axis: Axis) -> String {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);
    let has_axis = base.contains("log")
        || base.contains("wood")
        || base.contains("stem")
        || base.contains("hyphae")
        || base.contains("pillar")
        || base.ends_with("bamboo_block")
        || base == "minecraft:hay_block"
        || base.ends_with("_chain");
    if has_axis {
        with_props(base, &format!("axis={}", axis.as_str()))
    } else {
        norm
    }
}

fn auto_open_facing(grid: &VoxelGrid, x: i32, y: i32, z: i32) -> Facing {
    for dir in Facing::ALL {
        let (dx, dz) = dir.normal();
        if grid.is_air(x + dx, y, z + dz) && !grid.is_air(x - dx, y, z - dz) {
            return dir;
        }
    }
    for dir in Facing::ALL {
        let (dx, dz) = dir.normal();
        if grid.is_air(x + dx, y, z + dz) {
            return dir;
        }
    }
    Facing::South
}

fn to_potted_flower(raw: &str) -> String {
    let norm = normalize_block(raw);
    let bare = base_block_id(&norm)
        .strip_prefix("minecraft:")
        .unwrap_or(&norm);
    if bare == "flower_pot" || bare.starts_with("potted_") {
        return format!("minecraft:{bare}");
    }
    match bare {
        "poppy" | "dandelion" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip"
        | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower"
        | "lily_of_the_valley" | "fern" | "azalea" | "flowering_azalea" | "oak_sapling"
        | "spruce_sapling" | "birch_sapling" | "cherry_sapling" | "bamboo" | "cactus" => {
            format!("minecraft:potted_{bare}")
        }
        _ => "minecraft:potted_poppy".to_string(),
    }
}

pub fn normalize_wood_prefix(raw: &str) -> &'static str {
    let clean = base_block_id(raw.trim()).to_ascii_lowercase();
    let bare = clean.strip_prefix("minecraft:").unwrap_or(&clean);
    let bare = bare.strip_prefix("stripped_").unwrap_or(bare);
    let stem = bare
        .strip_suffix("_planks")
        .or_else(|| bare.strip_suffix("_stairs"))
        .or_else(|| bare.strip_suffix("_slab"))
        .or_else(|| bare.strip_suffix("_fence"))
        .or_else(|| bare.strip_suffix("_trapdoor"))
        .or_else(|| bare.strip_suffix("_log"))
        .or_else(|| bare.strip_suffix("_wood"))
        .unwrap_or(bare);
    match stem {
        "oak" => "oak",
        "spruce" => "spruce",
        "birch" => "birch",
        "jungle" => "jungle",
        "acacia" => "acacia",
        "dark_oak" => "dark_oak",
        "mangrove" => "mangrove",
        "cherry" => "cherry",
        "bamboo" => "bamboo",
        "crimson" => "crimson",
        "warped" => "warped",
        "pale_oak" => "pale_oak",
        "poplar" => "poplar",
        _ => "spruce",
    }
}

pub fn normalize_color(raw: &str) -> &'static str {
    let clean = raw.trim().to_ascii_lowercase();
    let bare = clean.strip_prefix("minecraft:").unwrap_or(&clean);
    let stem = bare
        .strip_suffix("_wool")
        .or_else(|| bare.strip_suffix("_carpet"))
        .or_else(|| bare.strip_suffix("_bed"))
        .or_else(|| bare.strip_suffix("_concrete"))
        .or_else(|| bare.strip_suffix("_terracotta"))
        .unwrap_or(bare);
    match stem {
        "white" | "ivory" | "cream" => "white",
        "light_gray" | "silver" => "light_gray",
        "gray" | "grey" => "gray",
        "black" | "charcoal" => "black",
        "brown" | "tan" => "brown",
        "red" | "crimson" | "scarlet" | "maroon" => "red",
        "orange" | "amber" | "copper" => "orange",
        "yellow" | "gold" | "golden" => "yellow",
        "lime" => "lime",
        "green" | "emerald" | "forest" => "green",
        "cyan" | "teal" | "turquoise" => "cyan",
        "light_blue" | "sky" | "aqua" => "light_blue",
        "blue" | "navy" | "cobalt" => "blue",
        "purple" | "violet" | "indigo" => "purple",
        "magenta" => "magenta",
        "pink" | "rose" => "pink",
        _ => "red",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        balcony, buttress, furnish_wall, porch, room, room_door, room_staircase, room_window, tower,
    };
    use crate::core::palette::Palette;
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    #[test]
    fn narrow_room_helpers_never_panic() {
        let mut grid = VoxelGrid::new();
        let small = Region::from_size(0, 0, 0, 3, 4, 3);
        let wall = Palette::single("stone_bricks");
        let floor = Palette::single("spruce_planks");
        room(&mut grid, small, &wall, &floor, Some(&floor));
        buttress(&mut grid, small, Facing::North, 0, "stone_bricks");
        room_door(&mut grid, small, Facing::South, 0, "oak_door", None, None, true);
        room_window(&mut grid, small, Facing::East, 0, 5, 2, "glass_pane", None, None, None);
        balcony(&mut grid, small, Facing::West, 0, 3, 2, "spruce_planks", "spruce_fence");
    }

    #[test]
    fn tower_builds_all_styles_and_marks_footprint() {
        for style in ["spire", "battlement", "lighthouse"] {
            let mut grid = VoxelGrid::new();
            let reg = tower(
                &mut grid,
                0,
                Some(0),
                0,
                3.5,
                10,
                &Palette::single("stone_bricks"),
                "stone_bricks",
                None,
                style,
            );
            assert!(reg.max_y >= 11);
            assert!(grid.is_building_col(0, 0));
        }
    }

    #[test]
    fn blocked_bed_does_not_leave_orphaned_nightstand() {
        let mut grid = VoxelGrid::new();
        let r = Region::from_size(0, 0, 0, 5, 4, 5);
        let wall = Palette::single("stone_bricks");
        let floor = Palette::single("spruce_planks");
        room(&mut grid, r, &wall, &floor, Some(&floor));
        // Reserve the entire interior floor row next to the north wall.
        grid.mark_reserved_box(1, 3, 1, 1, 1, 3);
        furnish_wall(&mut grid, r, Facing::North, 0, "bed", "spruce", "red");
        assert!(grid.is_air(2, 1, 1));
        assert!(grid.is_air(3, 1, 1));
        assert!(grid.is_air(1, 1, 1));
    }

    #[test]
    fn desk_chair_does_not_spawn_over_stairwell() {
        let mut grid = VoxelGrid::new();
        let r = Region::from_size(0, 0, 0, 7, 4, 7);
        let wall = Palette::single("stone_bricks");
        let floor = Palette::single("spruce_planks");
        room(&mut grid, r, &wall, &floor, Some(&floor));
        grid.mark_stairwell(3, 1, 2);
        furnish_wall(&mut grid, r, Facing::North, 0, "desk", "spruce", "red");
        assert!(grid.is_air(3, 1, 2));
    }

    #[test]
    fn room_staircase_stays_inside_walls_and_clears_upper_landing() {
        let mut grid = VoxelGrid::new();
        let r = Region::from_size(0, 0, 0, 9, 5, 9);
        let wall = Palette::single("stone_bricks");
        let floor = Palette::single("spruce_planks");
        room(&mut grid, r, &wall, &floor, Some(&floor));
        room_door(&mut grid, r, Facing::South, 0, "oak_door", None, None, false);
        let stair_reg = room_staircase(&mut grid, r, "spruce_stairs", 1, None);
        assert!(stair_reg.min_x > r.min_x && stair_reg.max_x < r.max_x);
        assert!(stair_reg.min_z > r.min_z && stair_reg.max_z < r.max_z);
        assert!(!grid.stairwell_cells().is_empty());
    }

    #[test]
    fn porch_builds_spaced_side_piers_not_solid_wall() {
        let mut grid = VoxelGrid::new();
        for z in -10..=10 {
            for x in -10..=10 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        let house = Region::from_size(-3, 2, -3, 7, 4, 7);
        let wall = Palette::single("stone_bricks");
        let floor = Palette::single("spruce_planks");
        room(&mut grid, house, &wall, &floor, Some(&floor));
        room_door(&mut grid, house, Facing::South, 0, "oak_door", None, None, false);
        let p = porch(
            &mut grid,
            house,
            Facing::South,
            4,
            &floor,
            "spruce_fence",
            "spruce_slab",
        );
        // Side edge at dist = 1 (not divisible by 3) should stay open underneath.
        assert!(grid.is_air(p.min_x, 1, house.max_z + 1));
    }
}