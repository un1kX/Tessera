use crate::core::voxel::{Facing, VoxelGrid, base_block_id, has_full_solid_top};
use std::collections::{BTreeSet, VecDeque};

#[derive(Debug, Clone)]
pub enum ValidationProblem {
    BlockedDoor {
        x: i32,
        y: i32,
        z: i32,
        reason: String,
    },
    StairBlocksDoor {
        x: i32,
        y: i32,
        z: i32,
        reason: String,
    },
    DisconnectedStaircase {
        x: i32,
        y: i32,
        z: i32,
        reason: String,
    },
    FloatingStructure {
        x: i32,
        y: i32,
        z: i32,
        reason: String,
    },
}

impl std::fmt::Display for ValidationProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BlockedDoor { x, y, z, reason } => {
                write!(f, "Blocked door at ({x},{y},{z}): {reason}")
            }
            Self::StairBlocksDoor { x, y, z, reason } => {
                write!(f, "Staircase blocks door at ({x},{y},{z}): {reason}")
            }
            Self::DisconnectedStaircase { x, y, z, reason } => {
                write!(f, "Disconnected staircase at ({x},{y},{z}): {reason}")
            }
            Self::FloatingStructure { x, y, z, reason } => {
                write!(f, "Floating structure at ({x},{y},{z}): {reason}")
            }
        }
    }
}

pub fn validate_schematic(grid: &VoxelGrid) -> Vec<ValidationProblem> {
    let mut problems = Vec::new();
    check_doors(grid, &mut problems);
    check_staircases(grid, &mut problems);
    check_floating_spans(grid, &mut problems);
    problems
}

pub(super) fn is_walkthrough(block: &str) -> bool {
    let b = base_block_id(block);
    b == "minecraft:air"
        || b.ends_with("_carpet")
        || b.ends_with("_pressure_plate")
        || b.ends_with("_button")
        || (b.ends_with("_trapdoor") && block.contains("open=true"))
        || b == "minecraft:torch"
        || b == "minecraft:wall_torch"
        || b == "minecraft:soul_torch"
        || b == "minecraft:soul_wall_torch"
}

pub(super) fn is_walkable_support(block: &str) -> bool {
    let b = base_block_id(block);
    has_full_solid_top(block) || b.ends_with("_stairs") || b.ends_with("_slab")
}

fn parse_door_facing(full: &str) -> Option<Facing> {
    let props = full.split('[').nth(1)?.strip_suffix(']')?;
    for kv in props.split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            if k.trim() == "facing" {
                return Facing::from_str(v);
            }
        }
    }
    None
}

fn check_doors(grid: &VoxelGrid, problems: &mut Vec<ValidationProblem>) {
    let mut lower_doors: Vec<(i32, i32, i32, String)> = Vec::new();
    let mut upper_doors: Vec<(i32, i32, i32, String)> = Vec::new();

    grid.for_each_block(|x, y, z, block| {
        if !base_block_id(block).ends_with("_door") {
            return;
        }
        if block.contains("half=lower") {
            lower_doors.push((x, y, z, block.to_string()));
        } else if block.contains("half=upper") {
            upper_doors.push((x, y, z, block.to_string()));
        }
    });

    lower_doors.sort_unstable_by_key(|&(x, y, z, _)| (y, z, x));
    upper_doors.sort_unstable_by_key(|&(x, y, z, _)| (y, z, x));

    for (ux, uy, uz, full) in upper_doors {
        let base = base_block_id(&full);
        let below = grid.get(ux, uy - 1, uz);
        if base_block_id(below) != base || !below.contains("half=lower") {
            problems.push(ValidationProblem::BlockedDoor {
                x: ux,
                y: uy,
                z: uz,
                reason: "Orphan upper door half without matching lower half below".to_string(),
            });
        }
    }

    for (dx, dy, dz, full) in lower_doors {
        let base = base_block_id(&full);
        let above = grid.get(dx, dy + 1, dz);
        if base_block_id(above) != base || !above.contains("half=upper") {
            problems.push(ValidationProblem::BlockedDoor {
                x: dx,
                y: dy,
                z: dz,
                reason: "Lower door half is missing its matching upper half above".to_string(),
            });
            continue;
        }

        let dirs = match parse_door_facing(&full) {
            Some(f) => [f, f.opposite()],
            None => [Facing::North, Facing::South],
        };

        let mut open_sides = 0;
        for dir in dirs {
            let (nx, nz) = dir.normal();
            let (tx, tz) = (dx + nx, dz + nz);
            let clear =
                is_walkthrough(grid.get(tx, dy, tz)) && is_walkthrough(grid.get(tx, dy + 1, tz));
            let has_floor = is_walkable_support(grid.get(tx, dy - 1, tz))
                || is_walkable_support(grid.get(tx, dy - 2, tz));
            if clear && has_floor {
                open_sides += 1;
            }
        }

        if open_sides < 2 {
            problems.push(ValidationProblem::BlockedDoor {
                x: dx,
                y: dy,
                z: dz,
                reason: "Door is blocked on inside or outside (missing clear headroom or floor)"
                    .to_string(),
            });
        }
    }
}

fn check_staircases(grid: &VoxelGrid, problems: &mut Vec<ValidationProblem>) {
    let mut stairs: Vec<(i32, i32, i32)> = grid.stairwell_cells().iter().copied().collect();
    if stairs.is_empty() {
        return;
    }
    stairs.sort_unstable_by_key(|&(x, y, z)| (y, z, x));

    for &(sx, sy, sz) in &stairs {
        if grid.is_near_door(sx, sy, sz, 2) {
            problems.push(ValidationProblem::StairBlocksDoor {
                x: sx,
                y: sy,
                z: sz,
                reason: "Staircase placed within 2 blocks of a door; use room_staircase() or move stairs to an opposite wall".to_string(),
            });
            break;
        }
    }

    for &(x, y, z) in &stairs {
        let missing = !base_block_id(grid.get(x, y, z)).ends_with("_stairs");
        if missing || !(1..=2).all(|dy| is_walkthrough(grid.get(x, y + dy, z))) {
            problems.push(ValidationProblem::DisconnectedStaircase {
                x, y, z,
                reason: if missing { "Step was removed or overwritten" }
                        else { "Step needs two clear blocks of headroom" }.into(),
            });
            break;
        }
    }

    let stair_set = grid.stairwell_cells();
    let mut visited: BTreeSet<(i32, i32, i32)> = BTreeSet::new();

    for &start in &stairs {
        if visited.contains(&start) {
            continue;
        }
        let mut component = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(start);
        visited.insert(start);

        while let Some((x, y, z)) = queue.pop_front() {
            component.push((x, y, z));
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        if dx == 0 && dy == 0 && dz == 0 {
                            continue;
                        }
                        let next = (x + dx, y + dy, z + dz);
                        if !visited.contains(&next) && stair_set.contains(&next) {
                            visited.insert(next);
                            queue.push_back(next);
                        }
                    }
                }
            }
        }

        component.sort_unstable_by_key(|&(x, y, z)| (y, z, x));
        let min_y = component.iter().map(|&(_, y, _)| y).min().unwrap();
        let max_y = component.iter().map(|&(_, y, _)| y).max().unwrap();
        if max_y == min_y {
            continue;
        }

        let has_bottom = component.iter().any(|&(x, y, z)| {
            y == min_y
                && (is_walkable_support(grid.get(x, y - 1, z))
                || [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(ox, oz)| is_walkable_support(grid.get(x + ox, y - 1, z + oz))))
        });

        let has_top = component.iter().any(|&(x, y, z)| {
            y == max_y
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(ox, oz)| {
                is_walkable_support(grid.get(x + ox, y, z + oz))
                    && is_walkthrough(grid.get(x + ox, y + 1, z + oz))
                    && is_walkthrough(grid.get(x + ox, y + 2, z + oz))
            })
        });

        if !has_bottom || !has_top {
            let (sx, sy, sz) = component[0];
            problems.push(ValidationProblem::DisconnectedStaircase {
                x: sx,
                y: sy,
                z: sz,
                reason: format!(
                    "Staircase (y={min_y}..{max_y}) is missing a bottom floor or upper floor landing"
                ),
            });
        }
    }
}

fn check_floating_spans(grid: &VoxelGrid, problems: &mut Vec<ValidationProblem>) {
    let mut unsupported: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
    grid.for_each_block(|x, y, z, block| {
        let base = base_block_id(block);
        if (base.ends_with("_planks") || base.ends_with("_slab"))
            && (grid.is_air(x, y - 1, z) || grid.get(x, y - 1, z) == "minecraft:water")
        {
            unsupported.insert((x, y, z));
        }
    });

    let mut visited: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
    for &start in &unsupported {
        if visited.contains(&start) {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        let mut anchored = false;
        queue.push_back(start);
        visited.insert(start);

        while let Some((x, y, z)) = queue.pop_front() {
            comp.push((x, y, z));
            for (nx, ny, nz) in [
                (x + 1, y, z),
                (x - 1, y, z),
                (x, y, z + 1),
                (x, y, z - 1),
                (x, y - 1, z),
                (x, y + 1, z),
            ] {
                if unsupported.contains(&(nx, ny, nz)) {
                    if visited.insert((nx, ny, nz)) {
                        queue.push_back((nx, ny, nz));
                    }
                } else if !grid.is_air(nx, ny, nz) && grid.get(nx, ny, nz) != "minecraft:water" {
                    anchored = true;
                }
            }
        }

        if comp.len() > 4 && !anchored {
            let (sx, sy, sz) = comp[0];
            problems.push(ValidationProblem::FloatingStructure {
                x: sx,
                y: sy,
                z: sz,
                reason: format!(
                    "Completely detached floating platform ({} blocks)",
                    comp.len()
                ),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ValidationProblem, validate_schematic};
    use crate::core::voxel::VoxelGrid;

    fn place_valid_door(grid: &mut VoxelGrid) {
        for z in -2..=2 {
            for x in -2..=2 {
                grid.set(x, 0, z, "minecraft:stone_bricks");
            }
        }
        grid.set(
            0,
            1,
            0,
            "minecraft:oak_door[facing=south,half=lower,hinge=left,open=false]",
        );
        grid.set(
            0,
            2,
            0,
            "minecraft:oak_door[facing=south,half=upper,hinge=left,open=false]",
        );
    }

    #[test]
    fn valid_door_with_clear_sides_passes() {
        let mut grid = VoxelGrid::new();
        place_valid_door(&mut grid);
        assert!(validate_schematic(&grid).is_empty());
    }

    #[test]
    fn blocked_door_is_detected() {
        let mut grid = VoxelGrid::new();
        place_valid_door(&mut grid);
        grid.set(0, 1, 1, "minecraft:stone_bricks");
        let problems = validate_schematic(&grid);
        assert!(matches!(
            problems.first(),
            Some(ValidationProblem::BlockedDoor { x: 0, y: 1, z: 0, .. })
        ));
    }

    #[test]
    fn broken_single_half_door_is_detected() {
        let mut grid = VoxelGrid::new();
        grid.set(
            2,
            1,
            2,
            "minecraft:oak_door[facing=north,half=lower,hinge=left,open=false]",
        );
        grid.set(
            5,
            3,
            5,
            "minecraft:oak_door[facing=north,half=upper,hinge=left,open=false]",
        );
        let problems = validate_schematic(&grid);
        assert_eq!(problems.len(), 2);
        assert!(problems
            .iter()
            .all(|p| matches!(p, ValidationProblem::BlockedDoor { .. })));
    }

    #[test]
    fn floating_plank_platform_is_detected_deterministically() {
        let mut grid = VoxelGrid::new();
        for x in 0..3 {
            for z in 0..2 {
                grid.set(x, 10, z, "minecraft:spruce_planks");
            }
        }
        let first: Vec<String> = validate_schematic(&grid)
            .into_iter()
            .map(|p| p.to_string())
            .collect();
        let second: Vec<String> = validate_schematic(&grid)
            .into_iter()
            .map(|p| p.to_string())
            .collect();
        assert_eq!(first, second);
        assert!(matches!(
            validate_schematic(&grid).first(),
            Some(ValidationProblem::FloatingStructure { x: 0, y: 10, z: 0, .. })
        ));
    }

    #[test]
    fn anchored_bridge_deck_is_not_flagged_as_floating() {
        let mut grid = VoxelGrid::new();
        grid.set(-1, 5, 0, "minecraft:stone_bricks");
        for x in 0..5 {
            grid.set(x, 5, 0, "minecraft:spruce_planks");
            grid.set(x, 5, 1, "minecraft:spruce_planks");
        }
        assert!(validate_schematic(&grid).is_empty());
    }

    #[test]
    fn staircase_blocking_door_is_detected() {
        let mut grid = VoxelGrid::new();
        place_valid_door(&mut grid);
        grid.mark_door(0, 1, 0);
        grid.mark_stairwell(1, 1, 0);
        let problems = validate_schematic(&grid);
        assert!(problems
            .iter()
            .any(|p| matches!(p, ValidationProblem::StairBlocksDoor { .. })));
    }

    #[test]
    fn connected_staircase_with_landings_passes() {
        let mut grid = VoxelGrid::new();
        grid.set(0, 0, 0, "minecraft:stone_bricks");
        grid.set(0, 1, 0, "minecraft:oak_stairs[facing=east,half=bottom]");
        grid.set(1, 2, 0, "minecraft:oak_stairs[facing=east,half=bottom]");
        grid.set(2, 2, 0, "minecraft:stone_bricks");
        grid.mark_stairwell(0, 1, 0);
        grid.mark_stairwell(1, 2, 0);
        assert!(validate_schematic(&grid).is_empty());
    }
}