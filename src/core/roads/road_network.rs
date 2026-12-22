//! Physically connects building entrances to the existing road network.
//!
//! This layer bridges semantic ports (ConnectionGraph) and voxel construction
//! (Road Planner). It plans connectors only for unconnected entrances and
//! commits a connector after A* has found a traversable route.

use std::error::Error;
use std::fmt;

use crate::core::connection::{ConnectionGraph, Port};
use crate::core::palette::Palette;
use crate::core::primitives::{build_road_route, plan_road, sample_road_material_near};
use crate::core::road_junction::{RoadPoint, RoadSegment};
use crate::core::spatial::{Bounds, SpatialMemory};
use crate::core::voxel::{Facing, VoxelGrid};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoadNetworkConfig {
    /// Maximum Chebyshev distance from the entrance approach tile to a route port.
    pub max_connection_distance: i32,
    /// Extra search space around the segment's start/goal rectangle.
    pub search_margin: i32,
    pub max_step_up: i32,
    pub max_step_down: i32,
    pub max_vertical_port_distance: i32,
    pub min_road_width: i32,
    pub max_road_width: i32,
    /// Hard cap so a large build cannot trigger an unbounded number of A* runs.
    pub max_connectors: usize,
}

impl Default for RoadNetworkConfig {
    fn default() -> Self {
        Self {
            max_connection_distance: 64,
            search_margin: 16,
            max_step_up: 1,
            max_step_down: 1,
            max_vertical_port_distance: 6,
            min_road_width: 2,
            max_road_width: 4,
            max_connectors: 64,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoadNetworkReport {
    pub entrances_considered: usize,
    pub connectors_built: usize,
    pub unreachable_entrances: usize,
    pub candidate_routes_tested: usize,
    pub build_failures: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RoadNetworkError {
    Spatial(String),
    Connection(String),
}

impl fmt::Display for RoadNetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spatial(message) => {
                write!(f, "road connector spatial registration failed: {message}")
            }
            Self::Connection(message) => {
                write!(f, "road connector graph registration failed: {message}")
            }
        }
    }
}

impl Error for RoadNetworkError {}

pub fn connect_unconnected_entrances(
    grid: &mut VoxelGrid,
    spatial: &mut SpatialMemory,
    graph: &mut ConnectionGraph,
    config: RoadNetworkConfig,
) -> Result<RoadNetworkReport, RoadNetworkError> {
    let mut local_segments = Vec::new();
    connect_unconnected_entrances_recording(grid, spatial, graph, &mut local_segments, config)
}

pub fn connect_unconnected_entrances_recording(
    grid: &mut VoxelGrid,
    spatial: &mut SpatialMemory,
    graph: &mut ConnectionGraph,
    segments: &mut Vec<RoadSegment>,
    config: RoadNetworkConfig,
) -> Result<RoadNetworkReport, RoadNetworkError> {
    let max_distance = config.max_connection_distance.clamp(1, 128) as u64;
    let max_vertical = config.max_vertical_port_distance.max(0) as i64;
    let search_margin = config.search_margin.clamp(4, 256);
    let max_step_up = config.max_step_up.clamp(0, 1);
    let max_step_down = config.max_step_down.clamp(0, 1);
    let min_width = config.min_road_width.clamp(1, 16);
    let max_width = config.max_road_width.clamp(min_width, 16);
    let max_connectors = config.max_connectors.min(512);

    let entrances: Vec<Port> = graph
        .ports()
        .filter(|port| is_entrance_kind(&port.kind))
        .filter(|port| graph.connections_for_port(port.id).is_empty())
        .cloned()
        .collect();
    let route_ports: Vec<Port> = graph
        .ports()
        .filter(|port| is_route_kind(&port.kind))
        .cloned()
        .collect();

    let mut report = RoadNetworkReport {
        entrances_considered: entrances.len(),
        ..RoadNetworkReport::default()
    };

    for entrance in entrances {
        if report.connectors_built >= max_connectors {
            report.unreachable_entrances += 1;
            continue;
        }

        let Some(facing) = entrance.facing else {
            report.unreachable_entrances += 1;
            continue;
        };
        let (normal_x, normal_z) = facing.normal();
        let start = (
            entrance.position.0.saturating_add(normal_x),
            entrance.position.2.saturating_add(normal_z),
        );

        let mut candidates: Vec<(u64, u64, Port)> = route_ports
            .iter()
            .filter(|port| port.object != entrance.object)
            .filter(|port| is_route_kind(&port.kind))
            .filter(|port| graph.connections_for_port(port.id).len() < 2)
            .filter_map(|port| {
                let dx = (start.0 as i64 - port.position.0 as i64).unsigned_abs();
                let dz = (start.1 as i64 - port.position.2 as i64).unsigned_abs();
                let horizontal = dx.max(dz);
                let vertical = (entrance.position.1 as i64 - port.position.1 as i64).abs() as u64;
                (horizontal <= max_distance && vertical as i64 <= max_vertical)
                    .then(|| (horizontal, vertical, port.clone()))
            })
            .collect();
        candidates.sort_by_key(|(horizontal, vertical, port)| (*horizontal, *vertical, port.id));

        let mut connected = false;
        for (_, _, target) in candidates {
            if graph.connections_for_port(target.id).len() >= 2 {
                continue;
            }
            report.candidate_routes_tested += 1;
            let goal = (target.position.0, target.position.2);
            let route =
                match plan_road(grid, start, goal, search_margin, max_step_up, max_step_down) {
                    Ok(route) => route,
                    Err(_) => continue,
                };

            let width = i32::from(entrance.width.min(target.width)).clamp(min_width, max_width);
            let material = if target.kind.eq_ignore_ascii_case("bridge") {
                "minecraft:cobblestone".to_string()
            } else {
                sample_road_material_near(grid, goal, 2, "minecraft:cobblestone")
            };
            let palette = Palette::single(material);
            if build_road_route(grid, &route, width, &palette).is_err() {
                report.build_failures += 1;
                continue;
            }

            let Some(first) = route.points.first().copied() else {
                report.build_failures += 1;
                continue;
            };
            let Some(last) = route.points.last().copied() else {
                report.build_failures += 1;
                continue;
            };

            let padding = (width + 1) / 2;
            let mut min_x = first.x;
            let mut max_x = first.x;
            let mut min_y = first.y.saturating_add(1);
            let mut max_y = min_y;
            let mut min_z = first.z;
            let mut max_z = first.z;
            for point in &route.points {
                min_x = min_x.min(point.x);
                max_x = max_x.max(point.x);
                min_y = min_y.min(point.y.saturating_add(1));
                max_y = max_y.max(point.y.saturating_add(1));
                min_z = min_z.min(point.z);
                max_z = max_z.max(point.z);
            }
            let bounds = Bounds::new(
                (
                    min_x.saturating_sub(padding),
                    min_y.saturating_sub(1),
                    min_z.saturating_sub(padding),
                ),
                (
                    max_x.saturating_add(padding),
                    max_y.saturating_add(1),
                    max_z.saturating_add(padding),
                ),
            );
            let connector_name = format!(
                "auto_road_connector_{}_{}_{}",
                entrance.object.get(),
                entrance.id.get(),
                target.id.get()
            );
            let connector_object = spatial
                .register(
                    connector_name,
                    "road_connector",
                    bounds,
                    None,
                    ["infrastructure", "route", "automatic_connector"],
                )
                .map_err(|error| RoadNetworkError::Spatial(error.to_string()))?;

            let start_facing = route
                .points
                .get(1)
                .map(|next| direction_between((first.x, first.z), (next.x, next.z)))
                .unwrap_or(facing);
            let end_facing = if route.points.len() > 1 {
                let previous = route.points[route.points.len() - 2];
                direction_between((last.x, last.z), (previous.x, previous.z))
            } else {
                facing.opposite()
            };
            let port_width = width.clamp(1, u16::MAX as i32) as u16;
            let connector_start = graph
                .add_port(
                    connector_object,
                    "start",
                    (first.x, first.y.saturating_add(1), first.z),
                    Some(start_facing),
                    "road",
                    port_width,
                    ["route", "endpoint", "automatic"],
                )
                .map_err(|error| RoadNetworkError::Connection(error.to_string()))?;
            let connector_end = graph
                .add_port(
                    connector_object,
                    "end",
                    (last.x, last.y.saturating_add(1), last.z),
                    Some(end_facing),
                    "road",
                    port_width,
                    ["route", "endpoint", "automatic"],
                )
                .map_err(|error| RoadNetworkError::Connection(error.to_string()))?;

            graph
                .connect(
                    entrance.id,
                    connector_start,
                    "pedestrian",
                    ["automatic", "road_connector"],
                )
                .map_err(|error| RoadNetworkError::Connection(error.to_string()))?;
            graph
                .connect(
                    connector_end,
                    target.id,
                    "road_network",
                    ["automatic", "road_connector"],
                )
                .map_err(|error| RoadNetworkError::Connection(error.to_string()))?;

            let retained_points: Vec<RoadPoint> = route
                .points
                .iter()
                .map(|point| RoadPoint {
                    x: point.x,
                    y: point.y,
                    z: point.z,
                })
                .collect();
            if let Some(segment) = RoadSegment::new(connector_object, retained_points, port_width) {
                segments.push(segment);
            }

            report.connectors_built += 1;
            connected = true;
            break;
        }

        if !connected {
            report.unreachable_entrances += 1;
        }
    }

    Ok(report)
}

fn is_entrance_kind(kind: &str) -> bool {
    ["entrance", "door", "front_door"]
        .iter()
        .any(|candidate| kind.eq_ignore_ascii_case(candidate))
}

fn is_route_kind(kind: &str) -> bool {
    ["road", "path", "route", "bridge"]
        .iter()
        .any(|candidate| kind.eq_ignore_ascii_case(candidate))
}

fn direction_between(from: (i32, i32), to: (i32, i32)) -> Facing {
    let dx = to.0 as i64 - from.0 as i64;
    let dz = to.1 as i64 - from.1 as i64;
    if dx.abs() >= dz.abs() {
        if dx >= 0 { Facing::East } else { Facing::West }
    } else if dz >= 0 {
        Facing::South
    } else {
        Facing::North
    }
}

#[cfg(test)]
mod tests {
    use super::{RoadNetworkConfig, connect_unconnected_entrances};
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    fn flat_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -8..=20 {
            for x in -8..=8 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        grid
    }

    #[test]
    fn builds_a_physical_connector_from_entrance_to_existing_road() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((0, 0, 0), (2, 4, 1)));
        grid.set(1, 1, 12, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((0, 0, 0), (2, 4, 1)),
                None,
                ["building"],
            )
            .unwrap();
        let road = spatial
            .register(
                "main road",
                "road",
                Bounds::new((-2, 0, 12), (4, 2, 12)),
                None,
                ["route"],
            )
            .unwrap();

        let mut graph = ConnectionGraph::new();
        let entrance = graph
            .add_port(
                house,
                "front_door",
                (1, 1, 1),
                Some(Facing::South),
                "entrance",
                2,
                ["access"],
            )
            .unwrap();
        let road_end = graph
            .add_port(
                road,
                "start",
                (1, 1, 12),
                Some(Facing::North),
                "road",
                3,
                ["route"],
            )
            .unwrap();

        let report = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();

        assert_eq!(report.connectors_built, 1);
        assert_eq!(report.unreachable_entrances, 0);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(graph.connections_for_port(road_end).len(), 1);
        assert_eq!(graph.connection_count(), 2);
        assert!(graph.validate_index());
        assert!(spatial.find_by_tag("automatic_connector").count() == 1);
        assert_eq!(grid.get(1, 1, 6), "minecraft:cobblestone");
    }

    #[test]
    fn connector_matches_existing_road_material() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((0, 0, 0), (2, 4, 1)));
        grid.set(1, 1, 12, "minecraft:stone_bricks");
        grid.set(2, 1, 12, "minecraft:stone_bricks");

        let mut spatial = SpatialMemory::new();
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((0, 0, 0), (2, 4, 1)),
                None,
                ["building"],
            )
            .unwrap();
        let road = spatial
            .register(
                "main road",
                "road",
                Bounds::new((-2, 0, 12), (4, 2, 12)),
                None,
                ["route"],
            )
            .unwrap();

        let mut graph = ConnectionGraph::new();
        graph
            .add_port(
                house,
                "front_door",
                (1, 1, 1),
                Some(Facing::South),
                "entrance",
                2,
                ["access"],
            )
            .unwrap();
        graph
            .add_port(
                road,
                "start",
                (1, 1, 12),
                Some(Facing::North),
                "road",
                3,
                ["route"],
            )
            .unwrap();

        let report = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();

        assert_eq!(report.connectors_built, 1);
        assert_eq!(grid.get(1, 1, 6), "minecraft:stone_bricks");
    }

    #[test]
    fn does_not_route_through_a_complete_building_barrier() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((0, 0, 0), (2, 4, 1)));
        grid.set(1, 1, 12, "minecraft:cobblestone");
        grid.mark_building(Region::from_corners((-20, 0, 6), (20, 5, 6)));

        let mut spatial = SpatialMemory::new();
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((0, 0, 0), (2, 4, 1)),
                None,
                ["building"],
            )
            .unwrap();
        let road = spatial
            .register(
                "main road",
                "road",
                Bounds::new((-2, 0, 12), (4, 2, 12)),
                None,
                ["route"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(
                house,
                "front_door",
                (1, 1, 1),
                Some(Facing::South),
                "entrance",
                2,
                [] as [&str; 0],
            )
            .unwrap();
        graph
            .add_port(
                road,
                "start",
                (1, 1, 12),
                Some(Facing::North),
                "road",
                3,
                [] as [&str; 0],
            )
            .unwrap();

        let report = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();
        assert_eq!(report.connectors_built, 0);
        assert_eq!(report.unreachable_entrances, 1);
        assert_eq!(graph.connection_count(), 0);
    }

    #[test]
    fn is_idempotent_after_an_entrance_has_been_connected() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((0, 0, 0), (2, 4, 1)));
        grid.set(1, 1, 12, "minecraft:cobblestone");
        let mut spatial = SpatialMemory::new();
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((0, 0, 0), (2, 4, 1)),
                None,
                ["building"],
            )
            .unwrap();
        let road = spatial
            .register(
                "road",
                "road",
                Bounds::new((-2, 0, 12), (4, 2, 12)),
                None,
                ["route"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(
                house,
                "door",
                (1, 1, 1),
                Some(Facing::South),
                "entrance",
                2,
                [] as [&str; 0],
            )
            .unwrap();
        graph
            .add_port(
                road,
                "start",
                (1, 1, 12),
                Some(Facing::North),
                "road",
                3,
                [] as [&str; 0],
            )
            .unwrap();

        let first = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();
        let second = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();
        assert_eq!(first.connectors_built, 1);
        assert_eq!(second.connectors_built, 0);
        assert_eq!(second.entrances_considered, 0);
        assert_eq!(graph.connection_count(), 2);
    }
}

#[cfg(test)]
mod bridge_network_tests {
    use super::{RoadNetworkConfig, connect_unconnected_entrances};
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    #[test]
    fn interior_room_door_is_not_treated_as_an_exterior_entrance() {
        let mut grid = VoxelGrid::new();
        let mut spatial = SpatialMemory::new();
        let room = spatial
            .register(
                "room_door",
                "interior_access",
                Bounds::new((0, 0, 0), (0, 2, 0)),
                None,
                ["interior"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(
                room,
                "interior_door",
                (0, 1, 0),
                Some(Facing::East),
                "interior_door",
                1,
                ["interior"],
            )
            .unwrap();
        let report = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();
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
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((0, 0, 0), (2, 4, 1)),
                None,
                ["building"],
            )
            .unwrap();
        let bridge = spatial
            .register(
                "bridge",
                "bridge",
                Bounds::new((-8, 0, 12), (8, 2, 12)),
                None,
                ["route", "bridge"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        let entrance = graph
            .add_port(
                house,
                "front_door",
                (1, 1, 1),
                Some(Facing::South),
                "entrance",
                2,
                ["access"],
            )
            .unwrap();
        let bridge_end = graph
            .add_port(
                bridge,
                "start",
                (1, 1, 12),
                Some(Facing::North),
                "bridge",
                3,
                ["route"],
            )
            .unwrap();
        graph
            .add_port(
                bridge,
                "end",
                (8, 1, 12),
                Some(Facing::West),
                "bridge",
                3,
                ["route"],
            )
            .unwrap();

        let report = connect_unconnected_entrances(
            &mut grid,
            &mut spatial,
            &mut graph,
            RoadNetworkConfig::default(),
        )
            .unwrap();
        assert_eq!(report.connectors_built, 1);
        assert_eq!(report.unreachable_entrances, 0);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(graph.connections_for_port(bridge_end).len(), 1);
        assert_eq!(grid.get(1, 1, 12), "minecraft:spruce_planks");
        assert!(graph.validate_index());
    }
}