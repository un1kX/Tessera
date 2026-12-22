from __future__ import annotations

import argparse
import re
import shutil
from pathlib import Path


FILES = {
    "dsl": Path("src/script/dsl.rs"),
    "primitives": Path("src/core/primitives.rs"),
    "junction": Path("src/core/roads/road_junction.rs"),
    "network": Path("src/core/roads/road_network.rs"),
    "connection": Path("src/core/connection.rs"),
}


def replace_once(source: str, old: str, new: str, label: str) -> str:
    count = source.count(old)
    if count != 1:
        raise RuntimeError(
            f"Не удалось применить '{label}': ожидалось 1 совпадение, найдено {count}."
        )
    return source.replace(old, new, 1)


def replace_regex_once(source: str, pattern: str, replacement: str, label: str) -> str:
    updated, count = re.subn(pattern, replacement, source, count=1, flags=re.MULTILINE | re.DOTALL)
    if count != 1:
        raise RuntimeError(
            f"Не удалось применить '{label}': регулярное выражение нашло {count} совпадений."
        )
    return updated


def replace_fn_slice(source: str, start_marker: str, end_marker: str, replacement: str, label: str) -> str:
    start = source.find(start_marker)
    if start < 0:
        raise RuntimeError(f"Не найдена функция для изменения: {label}.")
    end = source.find(end_marker, start + len(start_marker))
    if end < 0:
        raise RuntimeError(f"Не найден конец функции для изменения: {label}.")
    return source[:start] + replacement + source[end:]


def patch_connection(source: str) -> str:
    if "pub fn set_port_position(" in source:
        return source
    anchor = '''    pub fn get_port(&self, id: PortId) -> Option<&Port> {
        self.ports.get(&id)
    }
'''
    addition = anchor + '''
    /// Updates the world-space position of an existing port without changing graph indexes.
    pub fn set_port_position(
        &mut self,
        id: PortId,
        position: (i32, i32, i32),
    ) -> Result<(), ConnectionError> {
        let port = self.ports.get_mut(&id).ok_or(ConnectionError::PortNotFound(id))?;
        port.position = position;
        Ok(())
    }
'''
    source = replace_once(source, anchor, addition, "добавление обновления позиции порта")
    source += r'''

#[cfg(test)]
mod port_position_tests {
    use super::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};

    #[test]
    fn updates_port_position_without_corrupting_graph_indexes() {
        let mut spatial = SpatialMemory::new();
        let owner = spatial.register(
            "road", "road", Bounds::new((0, 0, 0), (0, 0, 0)), None, ["route"]
        ).unwrap();
        let mut graph = ConnectionGraph::new();
        let port = graph.add_port(owner, "start", (0, 1, 0), None, "road", 2, ["route"]).unwrap();
        graph.set_port_position(port, (4, 7, -2)).unwrap();
        assert_eq!(graph.get_port(port).unwrap().position, (4, 7, -2));
        assert!(graph.validate_index());
    }
}
'''
    return source


def patch_primitives(source: str) -> str:
    if "pub fn bridge_surface_y(" in source and "pub fn road_surface_y(" in source:
        return source

    impl_pattern = r"impl RoadWorld for GridRoadWorld<'_> \{.*?\n\}"
    new_impl = r'''impl GridRoadWorld<'_> {
    /// Finds a walkable deck surface in a water column. The scan starts just
    /// above the waterline so a higher decorative arch cannot hide the deck.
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
            return self.bridge_deck_block_y(x, z).map(|deck_y| deck_y.saturating_sub(1));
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

/// Returns the base Y expected by the road planner, using a bridge deck when
/// the column is water and ordinary terrain elsewhere.
pub fn road_surface_y(grid: &VoxelGrid, x: i32, z: i32) -> Option<i32> {
    GridRoadWorld { grid }.surface_y(x, z)
}

/// Returns the road-planner base Y under a bridge deck within the supplied
/// bridge bounds. The visible deck block itself is at the returned Y + 1.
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
'''
    source = replace_regex_once(source, impl_pattern, new_impl, "водонепроницаемый адаптер RoadWorld")

    source = replace_once(
        source,
        "    let mut built_cells = 0usize;\n    let mut built_positions: BTreeSet<(i32, i32)> = BTreeSet::new();",
        "    let mut built_cells = 0usize;\n    let mut existing_bridge_cells = 0usize;\n    let mut built_positions: BTreeSet<(i32, i32)> = BTreeSet::new();",
        "учёт сохранённых блоков мостового настила",
    )

    source = replace_regex_once(
        source,
        r'''        let blocked = \{\s*let world = GridRoadWorld \{ grid \};\s*world\.is_obstacle\(x, z\)\s*\};\s*if blocked \{\s*continue;\s*\}\s*let Some\(ground_y\) = grid\.height_at_opt\(x, z\) else \{\s*continue;\s*\};''',
        '''        let (blocked, bridge_deck) = {
            let world = GridRoadWorld { grid };
            (world.is_obstacle(x, z), world.bridge_deck_block_y(x, z).is_some())
        };
        if blocked {
            continue;
        }
        // A bridge deck is already a finished surface. Keep its exact material,
        // elevation and rail transitions instead of paving over it.
        if bridge_deck {
            existing_bridge_cells += 1;
            continue;
        }
        let Some(ground_y) = grid.height_at_opt(x, z) else {
            continue;
        };''',
        "сохранение настила при построении маршрута поверх моста",
    )

    source = replace_once(
        source,
        "    if built_cells == 0 {\n        return Err(PrimitiveError::EmptyRoadRoute);\n    }",
        "    if built_cells == 0 && existing_bridge_cells == 0 {\n        return Err(PrimitiveError::EmptyRoadRoute);\n    }",
        "разрешение маршрута, полностью проходящего по готовому мосту",
    )

    # Focused regression tests are appended as a separate test module.
    source += r'''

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
        assert!(route.points.iter().any(|point| point.x == 7 && point.z == 0));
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
'''
    return source


def patch_junction(source: str) -> str:
    if "pub is_bridge: bool" in source:
        return source
    old = '''pub struct RoadSegment {
    pub object: ObjectId,
    pub points: Vec<RoadPoint>,
    pub width: u16,
}

impl RoadSegment {
    pub fn new(object: ObjectId, points: Vec<RoadPoint>, width: u16) -> Option<Self> {
        (points.len() >= 2).then_some(Self {
            object,
            points,
            width: width.max(1),
        })
    }
}'''
    new = '''pub struct RoadSegment {
    pub object: ObjectId,
    pub points: Vec<RoadPoint>,
    pub width: u16,
    /// Bridge centerlines use their deck elevation and must not be re-sampled
    /// from the natural terrain cache during the final route metadata pass.
    pub is_bridge: bool,
}

impl RoadSegment {
    pub fn new(object: ObjectId, points: Vec<RoadPoint>, width: u16) -> Option<Self> {
        Self::with_kind(object, points, width, false)
    }

    pub fn new_bridge(object: ObjectId, points: Vec<RoadPoint>, width: u16) -> Option<Self> {
        Self::with_kind(object, points, width, true)
    }

    fn with_kind(object: ObjectId, points: Vec<RoadPoint>, width: u16, is_bridge: bool) -> Option<Self> {
        (points.len() >= 2).then_some(Self {
            object,
            points,
            width: width.max(1),
            is_bridge,
        })
    }
}'''
    source = replace_once(source, old, new, "маркировка сегментов-мостов")

    # Add a physical regression test for a branch attached to the middle of a bridge.
    source += r'''

#[cfg(test)]
mod bridge_junction_tests {
    use super::{connect_entrances_to_route_interiors, RoadJunctionConfig, RoadPoint, RoadSegment};
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    #[test]
    fn interior_room_door_is_not_treated_as_an_exterior_entrance() {
        let mut grid = VoxelGrid::new();
        let mut spatial = SpatialMemory::new();
        let room = spatial.register(
            "room_door", "interior_access", Bounds::new((0, 0, 0), (0, 2, 0)), None, ["interior"]
        ).unwrap();
        let mut graph = ConnectionGraph::new();
        graph.add_port(
            room, "interior_door", (0, 1, 0), Some(Facing::East), "interior_door", 1, ["interior"]
        ).unwrap();
        let mut segments = Vec::new();
        let report = connect_entrances_to_route_interiors(
            &mut grid, &mut spatial, &mut graph, &mut segments, RoadJunctionConfig::default()
        ).unwrap();
        assert_eq!(report.entrances_considered, 0);
        assert_eq!(report.junctions_built, 0);
    }

    #[test]
    fn physically_connects_an_entrance_to_the_middle_of_a_bridge_without_replacing_deck() {
        let mut grid = VoxelGrid::new();
        for z in -8..=24 {
            for x in -12..=12 {
                if z == 12 {
                    grid.set(x, 0, z, "minecraft:water");
                    grid.set(x, 1, z, "minecraft:spruce_planks");
                } else {
                    grid.set(x, 0, z, "minecraft:grass_block");
                }
            }
        }
        grid.mark_building(Region::from_corners((3, 0, -2), (7, 4, 0)));

        let mut spatial = SpatialMemory::new();
        let house = spatial.register(
            "house", "building", Bounds::new((3, 0, -2), (7, 4, 0)), None, ["building"]
        ).unwrap();
        let bridge = spatial.register(
            "bridge", "bridge", Bounds::new((-8, 0, 12), (8, 2, 12)), None, ["route", "bridge"]
        ).unwrap();
        let mut graph = ConnectionGraph::new();
        let entrance = graph.add_port(
            house, "front_door", (5, 1, 0), Some(Facing::South), "entrance", 2, ["access"]
        ).unwrap();
        graph.add_port(
            bridge, "start", (-8, 1, 12), Some(Facing::East), "bridge", 3, ["route"]
        ).unwrap();
        graph.add_port(
            bridge, "end", (8, 1, 12), Some(Facing::West), "bridge", 3, ["route"]
        ).unwrap();
        let segment = RoadSegment::new_bridge(
            bridge,
            (-8..=8).map(|x| RoadPoint { x, y: 0, z: 12 }).collect(),
            3,
        ).unwrap();
        let mut segments = vec![segment];

        let report = connect_entrances_to_route_interiors(
            &mut grid, &mut spatial, &mut graph, &mut segments, RoadJunctionConfig::default()
        ).unwrap();
        assert_eq!(report.junctions_built, 1);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(grid.get(5, 1, 12), "minecraft:spruce_planks");
        assert!(graph.validate_index());
    }
}
'''
    return source


def patch_network(source: str) -> str:
    if "mod bridge_network_tests" in source and '"road", "path", "route", "bridge"' in source:
        return source
    source = source.replace(
        "/// Bridge ports are intentionally excluded in this first version: their water-column\n/// handling requires a dedicated bridge-deck surface adapter.",
        "/// Bridge ports are supported through the bridge-deck-aware RoadWorld adapter;\n/// existing deck blocks are treated as traversable surfaces and are not re-paved.",
    )
    source = replace_once(
        source,
        '["road", "path", "route"]',
        '["road", "path", "route", "bridge"]',
        "подключение мостов к Road Network",
    )
    source += r'''

#[cfg(test)]
mod bridge_network_tests {
    use super::{connect_unconnected_entrances, RoadNetworkConfig};
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    #[test]
    fn interior_room_door_is_not_treated_as_an_exterior_entrance() {
        let mut grid = VoxelGrid::new();
        let mut spatial = SpatialMemory::new();
        let room = spatial.register(
            "room_door", "interior_access", Bounds::new((0, 0, 0), (0, 2, 0)), None, ["interior"]
        ).unwrap();
        let mut graph = ConnectionGraph::new();
        graph.add_port(
            room, "interior_door", (0, 1, 0), Some(Facing::East), "interior_door", 1, ["interior"]
        ).unwrap();
        let report = connect_unconnected_entrances(
            &mut grid, &mut spatial, &mut graph, RoadNetworkConfig::default()
        ).unwrap();
        assert_eq!(report.entrances_considered, 0);
        assert_eq!(report.connectors_built, 0);
    }

    #[test]
    fn connects_building_entrance_to_bridge_endpoint_and_preserves_deck() {
        let mut grid = VoxelGrid::new();
        for z in -8..=20 {
            for x in -8..=8 {
                if z == 12 {
                    grid.set(x, 0, z, "minecraft:water");
                    grid.set(x, 1, z, "minecraft:spruce_planks");
                } else {
                    grid.set(x, 0, z, "minecraft:grass_block");
                }
            }
        }
        grid.mark_building(Region::from_corners((0, 0, 0), (2, 4, 1)));

        let mut spatial = SpatialMemory::new();
        let house = spatial.register(
            "house", "building", Bounds::new((0, 0, 0), (2, 4, 1)), None, ["building"]
        ).unwrap();
        let bridge = spatial.register(
            "bridge", "bridge", Bounds::new((-8, 0, 12), (8, 2, 12)), None, ["route", "bridge"]
        ).unwrap();
        let mut graph = ConnectionGraph::new();
        let entrance = graph.add_port(
            house, "front_door", (1, 1, 1), Some(Facing::South), "entrance", 2, ["access"]
        ).unwrap();
        let bridge_end = graph.add_port(
            bridge, "start", (1, 1, 12), Some(Facing::North), "bridge", 3, ["route"]
        ).unwrap();
        graph.add_port(
            bridge, "end", (8, 1, 12), Some(Facing::West), "bridge", 3, ["route"]
        ).unwrap();

        let report = connect_unconnected_entrances(
            &mut grid, &mut spatial, &mut graph, RoadNetworkConfig::default()
        ).unwrap();
        assert_eq!(report.connectors_built, 1);
        assert_eq!(report.unreachable_entrances, 0);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(graph.connections_for_port(bridge_end).len(), 1);
        assert_eq!(grid.get(1, 1, 12), "minecraft:spruce_planks");
        assert!(graph.validate_index());
    }
}
'''
    return source


def patch_dsl(source: str) -> str:
    # Interior doors remain semantic graph nodes but are no longer external road entrances.
    room_door = r'''    fn remember_room_door(
        &mut self,
        region: Region,
        facing: Facing,
        offset: i32,
        width: u16,
    ) -> starlark::Result<()> {
        let x_center = region.center_x();
        let z_center = region.center_z();
        let (x, z) = match facing {
            Facing::North => (x_center.saturating_add(offset), region.min_z),
            Facing::South => (x_center.saturating_add(offset), region.max_z),
            Facing::West => (region.min_x, z_center.saturating_add(offset)),
            Facing::East => (region.max_x, z_center.saturating_add(offset)),
        };
        let span = i32::from(width.saturating_sub(1));
        let (end_x, end_z) = match facing {
            Facing::North | Facing::South => (x.saturating_add(span), z),
            Facing::East | Facing::West => (x, z.saturating_add(span)),
        };
        let bounds = Bounds::new(
            (x, region.min_y.saturating_add(1), z),
            (end_x, region.min_y.saturating_add(2), end_z),
        );
        let object_id = self.remember_bounds(
            "room_door",
            bounds,
            &["structure", "interior", "door"],
        )?;
        self.connection_graph
            .add_port(
                object_id,
                "interior_door",
                (x, region.min_y.saturating_add(1), z),
                Some(facing),
                "interior_door",
                width.max(1),
                ["interior", "door"],
            )
            .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
        Ok(())
    }

'''
    source = replace_fn_slice(
        source,
        "    fn remember_room_door(",
        "    fn route_facing(",
        room_door,
        "разделение внутренних дверей и внешних входов",
    )

    bridge_fn = r'''fn bridge<'v>(
    x1: Value<'v>, y1: NoneOr<Value<'v>>, z1: Value<'v>,
    x2: Value<'v>, y2: NoneOr<Value<'v>>, z2: Value<'v>,
    #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
    #[starlark(default = NoneOr::None)] arch_h: NoneOr<Value<'v>>,
    #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
    #[starlark(default = NoneOr::None)] rail: NoneOr<&str>,
    #[starlark(default = NoneOr::None)] pillar: NoneOr<Value<'v>>,
    eval: &mut Evaluator<'v, '_>,
) -> starlark::Result<Value<'v>> {
    let (ax, az) = (unpack_i32_flex(x1)?, unpack_i32_flex(z1)?);
    let (bx, bz) = (unpack_i32_flex(x2)?, unpack_i32_flex(z2)?);
    let (ay, by) = (opt_i32_none(y1)?, opt_i32_none(y2)?);
    let w = opt_i32_flex(width, 3)?.max(2);
    let ah = opt_f64(arch_h, 2.5)?.max(0.0);

    let region = try_with_state(eval, |s| {
        let deck_palette = match mat.into_option() {
            Some(value) => s.resolve_mat(value)?,
            None => Palette::single("spruce_planks"),
        };
        let pillar_palette = match pillar.into_option() {
            Some(value) => Some(s.resolve_mat(value)?),
            None => None,
        };
        let built = landscape::bridge(
            &mut s.grid, ax, ay, az, bx, by, bz, w, ah,
            &deck_palette, rail.into_option(), pillar_palette.as_ref(),
        );
        let bridge_id = s.remember_region(
            "bridge", built, &["infrastructure", "bridge", "connection", "route"],
        )?;

        let dx = bx as i64 - ax as i64;
        let dz = bz as i64 - az as i64;
        let steps = dx.abs().max(dz.abs()).max(1);
        if steps > 8192 {
            return Err(dsl_err("Bridge centerline is too long to retain (maximum 8192 blocks)"));
        }
        let mut centerline = Vec::with_capacity(steps as usize + 1);
        for step in 0..=steps {
            let t = step as f64 / steps as f64;
            let x = (ax as f64 + dx as f64 * t).round() as i32;
            let z = (az as f64 + dz as f64 * t).round() as i32;
            let bridge_surface = primitives::bridge_surface_y(
                &s.grid, x, z, built.min_y, built.max_y,
            );
            let terrain_surface = bridge_surface.or_else(|| s.grid.height_at_opt(x, z));
            let mut base_y = terrain_surface.ok_or_else(|| {
                dsl_err(format!("Could not determine bridge deck height at ({x}, {z})"))
            })?;
            // Prefer the actual rendered deck height over a linear guess so the
            // retained centerline follows the bridge's arch profile. Explicit
            // endpoint heights are a fallback for non-water/bank columns.
            if bridge_surface.is_none() {
                if let (Some(start_deck_y), Some(end_deck_y)) = (ay, by) {
                    let start_base = start_deck_y.saturating_sub(1);
                    let end_base = end_deck_y.saturating_sub(1);
                    base_y = (start_base as f64
                        + (end_base as f64 - start_base as f64) * t).round() as i32;
                } else if step == 0 {
                    if let Some(deck_y) = ay { base_y = deck_y.saturating_sub(1); }
                } else if step == steps {
                    if let Some(deck_y) = by { base_y = deck_y.saturating_sub(1); }
                }
            }
            centerline.push(RoadPoint { x, y: base_y, z });
        }
        if let Some(segment) = RoadSegment::new_bridge(
            bridge_id,
            centerline.clone(),
            w.clamp(1, u16::MAX as i32) as u16,
        ) {
            s.road_segments.push(segment);
        }
        let start = centerline.first().copied().ok_or_else(|| dsl_err("Bridge centerline is empty"))?;
        let end = centerline.last().copied().ok_or_else(|| dsl_err("Bridge centerline is empty"))?;
        s.add_route_ports(
            bridge_id,
            (ax, az),
            (bx, bz),
            Some(start.y.saturating_add(1)),
            Some(end.y.saturating_add(1)),
            w.clamp(1, u16::MAX as i32) as u16,
            "bridge",
        )?;
        Ok(built)
    })?;
    Ok(alloc_region(eval.heap(), region))
}

'''
    source = replace_fn_slice(
        source,
        "fn bridge<'v>(",
        "fn vines<'v>(",
        bridge_fn,
        "сохранение центральной линии моста как маршрута",
    )

    refresh_block = r'''    // Refresh ordinary route samples after all voxel post-processing. Bridge
    // samples retain deck elevations, which are intentionally independent of terrain.
    for segment in &mut state.road_segments {
        if segment.is_bridge {
            continue;
        }
        for point in &mut segment.points {
            if let Some(surface_y) = primitives::road_surface_y(&state.grid, point.x, point.z) {
                point.y = surface_y;
            }
        }
        let first = segment.points.first().copied();
        let last = segment.points.last().copied();
        let start_port = state.connection_graph
            .ports_for_object(segment.object)
            .into_iter()
            .find(|port| port.name == "start")
            .map(|port| port.id);
        let end_port = state.connection_graph
            .ports_for_object(segment.object)
            .into_iter()
            .find(|port| port.name == "end")
            .map(|port| port.id);
        if let (Some(port_id), Some(point)) = (start_port, first) {
            state.connection_graph
                .set_port_position(port_id, (point.x, point.y.saturating_add(1), point.z))
                .map_err(|error| format!("Road endpoint height refresh failed: {error}"))?;
        }
        if let (Some(port_id), Some(point)) = (end_port, last) {
            state.connection_graph
                .set_port_position(port_id, (point.x, point.y.saturating_add(1), point.z))
                .map_err(|error| format!("Road endpoint height refresh failed: {error}"))?;
        }
    }
'''
    if "Road endpoint height refresh failed" not in source:
        source = replace_once(
            source,
            "    postprocess::auto_connect(&mut state.grid);\n",
            "    postprocess::auto_connect(&mut state.grid);\n" + refresh_block,
            "обновление высот центральных линий после postprocess",
        )
    return source


def main() -> None:
    parser = argparse.ArgumentParser(description="Tessera road-network follow-up patch")
    parser.add_argument("root", nargs="?", default=".", help="корень проекта Tessera")
    args = parser.parse_args()
    root = Path(args.root).resolve()

    paths = {key: root / value for key, value in FILES.items()}
    missing = [str(path.relative_to(root)) for path in paths.values() if not path.is_file()]
    if missing:
        raise SystemExit("Не найдены необходимые файлы:\n  " + "\n  ".join(missing))

    original = {key: path.read_text(encoding="utf-8") for key, path in paths.items()}
    updated = dict(original)

    # All transformations are prepared and validated in memory before any write.
    updated["connection"] = patch_connection(updated["connection"])
    updated["primitives"] = patch_primitives(updated["primitives"])
    updated["junction"] = patch_junction(updated["junction"])
    updated["network"] = patch_network(updated["network"])
    updated["dsl"] = patch_dsl(updated["dsl"])

    changed = [key for key in paths if updated[key] != original[key]]
    if not changed:
        print("Все три улучшения уже присутствуют. Изменений нет.")
        return

    backups: dict[str, Path] = {}
    for key in changed:
        backup = paths[key].with_name(paths[key].name + ".before_road_followups.bak")
        backups[key] = backup
        if not backup.exists():
            shutil.copy2(paths[key], backup)

    written: list[str] = []
    try:
        for key in changed:
            paths[key].write_text(updated[key], encoding="utf-8", newline="\n")
            written.append(key)
    except Exception:
        for key in written:
            paths[key].write_text(original[key], encoding="utf-8", newline="\n")
        raise

    print("Tessera: применены улучшения дорожной сети.")
    for key in changed:
        print(f"Изменён: {paths[key].relative_to(root)}")
        print(f"Резервная копия: {backups[key].name}")
    print("Добавлено: внутренние двери отдельно от входов; маршруты по мостам; обновление высот дорог.")
    print("Добавлены 7 регрессионных тестов: два для маршрута по мосту, по одному для его подключения по сети и к середине, два для внутренних дверей и один для обновления позиции порта.")


if __name__ == "__main__":
    main()
