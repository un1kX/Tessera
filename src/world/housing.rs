use super::{architecture as arch, landscape};
use crate::core::{
    palette::Palette,
    voxel::{Axis, Facing, Region, VoxelGrid, base_block_id, is_natural_terrain_block},
};

// One block for eaves and entry, two for the grading transition.
const BORDER: i32 = 3;

pub fn find_site(
    grid: &VoxelGrid,
    x: i32,
    z: i32,
    w: i32,
    d: i32,
    search: i32,
) -> Result<Region, String> {
    if !(9..=31).contains(&w) || !(9..=31).contains(&d) || !(0..=32).contains(&search) {
        return Err("Expected w and d in 9..31 and search in 0..32".into());
    }
    if x.unsigned_abs() > 30_000_000 || z.unsigned_abs() > 30_000_000 {
        return Err("Site coordinates out of range".into());
    }
    let ox = x - search - BORDER;
    let oz = z - search - BORDER;
    let stride = w + 2 * (search + BORDER);
    let rows = d + 2 * (search + BORDER);
    let mut tops = vec![None; (stride * rows) as usize];
    let index = |px: i32, pz: i32| ((pz - oz) * stride + px - ox) as usize;
    // Scan sparse cells once, including floating obstacles above the terrain.
    for (&(px, y, pz), &id) in &grid.cells {
        if (ox..ox + stride).contains(&px) && (oz..oz + rows).contains(&pz) {
            let slot = &mut tops[index(px, pz)];
            *slot = Some(slot.unwrap_or((y, id)).max((y, id)));
        }
    }
    for (i, slot) in tops.iter_mut().enumerate() {
        let px = ox + i as i32 % stride;
        let pz = oz + i as i32 / stride;
        if let Some((y, id)) = *slot {
            let b = base_block_id(grid.block_name(id));
            if !is_natural_terrain_block(b)
                || matches!(b, "minecraft:dirt_path" | "minecraft:farmland")
                || grid.is_building_col(px, pz)
                || grid.water_level_at(px, pz).is_some()
                || y.unsigned_abs() > 30_000_000
            {
                *slot = None;
            }
        }
    }
    let mut best = None;
    let mut heights = Vec::new();
    for sz in z - search..=z + search {
        'candidate: for sx in x - search..=x + search {
            heights.clear();
            let (mut low, mut high) = (i32::MAX, i32::MIN);
            for pz in sz - BORDER..sz + d + BORDER {
                for px in sx - BORDER..sx + w + BORDER {
                    let Some((h, _)) = tops[index(px, pz)] else {
                        continue 'candidate;
                    };
                    low = low.min(h);
                    high = high.max(h);
                    if high - low > 6 {
                        continue 'candidate;
                    }
                    heights.push(h);
                }
            }
            // Median minimizes total blocks cut or filled. Penalize drift from the requested lot.
            let n = heights.len();
            let y = *heights.select_nth_unstable(n / 2).1;
            let cost = heights.iter().map(|h| (h - y).abs()).sum::<i32>();
            let distance = (sx - x).pow(2) + (sz - z).pow(2);
            let score = cost * 16 + distance * n as i32;
            best = Some(best.unwrap_or((score, sz, sx, y)).min((score, sz, sx, y)));
        }
    }
    let (_,sz,sx,y)=best.ok_or_else(||format!("No dry, clear {w}x{d} site near ({x},{z}). Generate terrain first, leave 3 blocks around it, or increase search."))?;
    Ok(Region::from_size(sx, y, sz, w, 1, d))
}

pub struct House {
    pub floors: i32,
    pub front: Facing,
    pub wood: String,
    pub walls: Palette,
    pub roof: Palette,
    pub hip: bool,
}

impl House {
    pub fn build(&self, grid: &mut VoxelGrid, site: Region) -> Region {
        let (x, y, z, w, d) = (
            site.min_x,
            site.min_y,
            site.min_z,
            site.width(),
            site.depth(),
        );
        landscape::flatten_pad(
            grid,
            x - 1,
            z - 1,
            w + 2,
            d + 2,
            Some(y),
            2,
            &Palette::single("grass_block"),
            &Palette::single("dirt"),
            &Palette::single("stone"),
        );
        arch::foundation(grid, x, y, z, w, d, 1, &Palette::single("stone_bricks"));
        let wood = &self.wood;
        let log = format!("{wood}_log");
        let stairs = format!("{wood}_stairs");
        let sill = format!("{wood}_shelf");
        let boards = Palette::single(format!("{wood}_planks"));
        let room = |i| Region::from_size(x, y + 1 + 4 * i, z, w, 5, d);
        for i in 0..self.floors {
            let r = room(i);
            arch::room(grid, r, &self.walls, &boards, Some(&boards));
            arch::frame(grid, r, &log, true);
            for wall in Facing::ALL {
                let span = match wall {
                    Facing::North | Facing::South => w,
                    _ => d,
                };
                let offset = (span - 3) / 2;
                for side in [-offset, offset] {
                    arch::room_window(
                        grid,
                        r,
                        wall,
                        side,
                        1,
                        2,
                        "glass_pane",
                        Some(&sill),
                        None,
                        None,
                    );
                }
                if wall != self.front || i > 0 {
                    arch::room_window(
                        grid,
                        r,
                        wall,
                        0,
                        if span >= 11 { 3 } else { 1 },
                        2,
                        "glass_pane",
                        Some(&sill),
                        None,
                        None,
                    );
                }
            }
            grid.set(
                r.center_x(),
                r.max_y - 1,
                r.center_z(),
                "lantern[hanging=true]",
            );
        }
        let first = room(0);
        arch::room_door(
            grid,
            first,
            self.front,
            0,
            &format!("{wood}_door"),
            Some(&log),
            Some(&stairs),
            false,
        );
        // Cut stair openings only after the floor above exists. Alternate sides for headroom.
        for i in 0..self.floors - 1 {
            let wall = if i % 2 == 0 {
                self.front.rotate_left()
            } else {
                self.front.rotate_right()
            };
            arch::room_staircase(grid, room(i), &stairs, 1, Some(wall));
        }
        let top = room(self.floors - 1);
        if self.hip {
            arch::hip_roof(grid, top, 1, &self.roof)
        } else {
            arch::gable_roof(
                grid,
                top,
                if w >= d { Axis::X } else { Axis::Z },
                1,
                &self.roof,
                Some(&stairs),
                Some(&self.walls),
            )
        };
        first
    }
}

#[test]
fn thin_trim_faces_outward() {
    let out = crate::script::dsl::eval_script(
        "terrain(-5,-5,25,25,amp=0)\nhouse(0,0,13,11,wood='oak')",
        None,
    )
    .unwrap();
    let g = out.grid;
    for (x, z, face) in [
        (0, -1, "north"),
        (-1, 0, "west"),
        (13, 10, "east"),
        (12, 11, "south"),
    ] {
        assert_eq!(
            g.get(x, 4, z),
            format!("minecraft:oak_wall_sign[facing={face}]")
        );
    }
    assert_eq!(g.get(6, 2, -1), "minecraft:oak_shelf[facing=north]");
}
