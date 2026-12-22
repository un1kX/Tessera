//! Deterministic proximity-based planner for semantic connection ports.
//!
//! The planner links only compatible port kinds. It never edits voxels and
//! never connects two ports owned by the same scene object.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::connection::{ConnectionGraph, ConnectionId, Port, PortId};

use super::validation::{is_walkable_support, is_walkthrough};
use super::voxel::{Facing, VoxelGrid};

fn clear_approach(grid: &VoxelGrid, (x, y, z): (i32, i32, i32), facing: Facing) -> bool {
    let (dx, dz) = facing.normal();
    (1..=2).all(|step| {
        let (px, pz) = (x + dx * step, z + dz * step);
        [y - 1, y - 2].into_iter().any(|floor| {
            is_walkable_support(grid.get(px, floor, pz))
                && is_walkthrough(grid.get(px, floor + 1, pz))
                && is_walkthrough(grid.get(px, floor + 2, pz))
        })
    })
}

/// A hand-drawn path can already meet the bottom of a doorstep. Link it
/// before routing so a generated connector cannot repave the entry stairs.
pub fn link_doorsteps(grid: &VoxelGrid, graph: &mut ConnectionGraph) -> usize {
    let mut endpoints = BTreeMap::<_, Vec<_>>::new();
    for p in graph
        .ports()
        .filter(|p| is_route(&p.kind) && p.tags.contains("endpoint"))
    {
        let (x, y, z) = p.position;
        endpoints
            .entry((x, z))
            .or_default()
            .push((p.id, p.object, y));
    }
    let doors: Vec<_> = graph
        .ports()
        .filter(|p| is_entrance(&p.kind) && graph.connections_for_port(p.id).is_empty())
        .cloned()
        .collect();
    let mut count = 0;
    for door in doors {
        let Some(facing) = door.facing else { continue };
        let (dx, dz) = facing.normal();
        let (x, y, z) = door.position;
        let Some(routes) = endpoints.get(&(x + 2 * dx, z + 2 * dz)) else {
            continue;
        };
        if !grid.door_cells().contains(&door.position)
            || !clear_approach(grid, door.position, facing)
        {
            continue;
        }
        for &(id, owner, height) in routes {
            if owner != door.object
                && y.abs_diff(height) <= 3
                && graph.connections_for_port(id).len() < 2
                && graph
                    .connect(door.id, id, "pedestrian", ["automatic", "doorstep"])
                    .is_ok()
            {
                count += 1;
                break;
            }
        }
    }
    count
}

#[test]
fn doorstep_requires_a_floor_and_clear_headroom() {
    let mut grid = VoxelGrid::new();
    let clear = |g: &VoxelGrid| clear_approach(g, (0, 3, 0), Facing::East);
    grid.set(1, 2, 0, "oak_stairs");
    assert!(!clear(&grid));
    grid.set(2, 1, 0, "cobblestone");
    assert!(clear(&grid));
    grid.set(1, 4, 0, "stone");
    assert!(!clear(&grid));
}

/// Result of one proximity-planning pass.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AutoConnectReport {
    /// Number of compatible port pairs considered within the distance limits.
    pub candidate_pairs: usize,
    /// IDs of connections created by this pass, in deterministic order.
    pub created: Vec<ConnectionId>,
    /// Candidate pairs skipped because one endpoint reached its connection capacity.
    pub capacity_rejected: usize,
    /// Candidate pairs that already had an edge.
    pub duplicate_pairs: usize,
}

/// Creates deterministic links between nearby compatible ports.
///
/// Horizontal distance is Chebyshev distance in XZ; vertical distance is
/// absolute Y difference. Negative limits are treated as zero.
///
/// Compatibility rules:
/// - `entrance` / `door` can connect to `road` / `path` / `route` / `bridge`;
/// - route ports can connect to other route ports;
/// - ports on the same object are never connected.
///
/// Entrance ports have capacity 1. Route ports have capacity 2, allowing a
/// route endpoint to join another route while retaining deterministic forks.
pub fn auto_connect_compatible_ports(
    graph: &mut ConnectionGraph,
    max_horizontal_distance: i32,
    max_vertical_distance: i32,
) -> AutoConnectReport {
    let ports: Vec<Port> = graph.ports().cloned().collect();
    let mut report = AutoConnectReport::default();
    let horizontal_limit = max_horizontal_distance.max(0) as u64;
    let vertical_limit = max_vertical_distance.max(0) as u64;

    let mut degrees: BTreeMap<PortId, usize> = ports
        .iter()
        .map(|port| (port.id, graph.connections_for_port(port.id).len()))
        .collect();

    let mut existing_pairs = BTreeSet::new();
    for connection in graph.connections() {
        let (a, b) = ordered_pair(connection.from, connection.to);
        existing_pairs.insert((a, b));
    }

    let mut candidates: Vec<(u64, u64, PortId, PortId)> = Vec::new();
    for left_index in 0..ports.len() {
        let left = &ports[left_index];
        for right in ports.iter().skip(left_index + 1) {
            if left.object == right.object || !compatible_kinds(&left.kind, &right.kind) {
                continue;
            }

            let horizontal = horizontal_distance(left.position, right.position);
            let vertical = (left.position.1 as i64 - right.position.1 as i64).unsigned_abs();
            if horizontal > horizontal_limit || vertical > vertical_limit {
                continue;
            }

            let (a, b) = ordered_pair(left.id, right.id);
            candidates.push((horizontal, vertical, a, b));
        }
    }

    candidates.sort_unstable();
    report.candidate_pairs = candidates.len();

    for (_, _, a, b) in candidates {
        let Some(port_a) = graph.get_port(a) else {
            continue;
        };
        let Some(port_b) = graph.get_port(b) else {
            continue;
        };

        let connection_kind = if is_entrance(&port_a.kind) || is_entrance(&port_b.kind) {
            "pedestrian"
        } else {
            "road_network"
        };
        let pair_key = (a, b);
        if existing_pairs.contains(&pair_key) {
            report.duplicate_pairs += 1;
            continue;
        }

        let capacity_a = port_capacity(&port_a.kind);
        let capacity_b = port_capacity(&port_b.kind);
        let degree_a = degrees.get(&a).copied().unwrap_or(0);
        let degree_b = degrees.get(&b).copied().unwrap_or(0);
        if degree_a >= capacity_a || degree_b >= capacity_b {
            report.capacity_rejected += 1;
            continue;
        }

        match graph.connect(a, b, connection_kind, ["automatic", "proximity"]) {
            Ok(connection_id) => {
                report.created.push(connection_id);
                *degrees.entry(a).or_default() += 1;
                *degrees.entry(b).or_default() += 1;
                existing_pairs.insert(pair_key);
            }
            Err(_) => {
                // A concurrent mutation is not possible here, but treating an
                // unexpected duplicate as a skipped pair keeps the planner safe.
                report.duplicate_pairs += 1;
            }
        }
    }

    report
}

fn compatible_kinds(a: &str, b: &str) -> bool {
    let a_entrance = is_entrance(a);
    let b_entrance = is_entrance(b);
    let a_route = is_route(a);
    let b_route = is_route(b);

    (a_entrance && b_route) || (b_entrance && a_route) || (a_route && b_route)
}

fn is_entrance(kind: &str) -> bool {
    ["entrance", "door", "front_door"]
        .iter()
        .any(|candidate| kind.eq_ignore_ascii_case(candidate))
}

fn is_route(kind: &str) -> bool {
    ["road", "path", "route", "bridge"]
        .iter()
        .any(|candidate| kind.eq_ignore_ascii_case(candidate))
}

fn port_capacity(kind: &str) -> usize {
    if is_entrance(kind) { 1 } else { 2 }
}

fn horizontal_distance(a: (i32, i32, i32), b: (i32, i32, i32)) -> u64 {
    let dx = (a.0 as i64 - b.0 as i64).unsigned_abs();
    let dz = (a.2 as i64 - b.2 as i64).unsigned_abs();
    dx.max(dz)
}

fn ordered_pair(a: PortId, b: PortId) -> (PortId, PortId) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::auto_connect_compatible_ports;
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::Facing;

    fn make_objects() -> (
        SpatialMemory,
        crate::core::spatial::ObjectId,
        crate::core::spatial::ObjectId,
    ) {
        let mut memory = SpatialMemory::new();
        let bounds = Bounds::new((0, 0, 0), (0, 0, 0));
        let house = memory
            .register("house", "building", bounds, None, [] as [&str; 0])
            .unwrap();
        let road = memory
            .register("road", "road", bounds, None, [] as [&str; 0])
            .unwrap();
        (memory, house, road)
    }

    #[test]
    fn connects_nearby_entrance_and_road_ports() {
        let (_memory, house, road) = make_objects();
        let mut graph = ConnectionGraph::new();
        let door = graph
            .add_port(
                house,
                "door",
                (0, 1, 0),
                Some(Facing::South),
                "entrance",
                2,
                [] as [&str; 0],
            )
            .unwrap();
        let road_end = graph
            .add_port(
                road,
                "start",
                (1, 1, 0),
                Some(Facing::West),
                "road",
                3,
                [] as [&str; 0],
            )
            .unwrap();

        let report = auto_connect_compatible_ports(&mut graph, 1, 0);
        assert_eq!(report.created.len(), 1);
        assert_eq!(graph.connections_for_port(door).len(), 1);
        assert_eq!(graph.connections_for_port(road_end).len(), 1);
        assert!(graph.validate_index());
    }

    #[test]
    fn does_not_connect_ports_outside_distance_limits() {
        let (_memory, house, road) = make_objects();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(
                house,
                "door",
                (0, 1, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        graph
            .add_port(road, "start", (5, 1, 0), None, "road", 3, [] as [&str; 0])
            .unwrap();

        let report = auto_connect_compatible_ports(&mut graph, 2, 0);
        assert!(report.created.is_empty());
        assert_eq!(graph.connection_count(), 0);
    }

    #[test]
    fn does_not_connect_ports_owned_by_the_same_object() {
        let mut memory = SpatialMemory::new();
        let owner = memory
            .register(
                "road segment",
                "road",
                Bounds::new((0, 0, 0), (5, 0, 0)),
                None,
                [] as [&str; 0],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(owner, "start", (0, 0, 0), None, "road", 2, [] as [&str; 0])
            .unwrap();
        graph
            .add_port(owner, "end", (1, 0, 0), None, "road", 2, [] as [&str; 0])
            .unwrap();

        let report = auto_connect_compatible_ports(&mut graph, 2, 0);
        assert!(report.created.is_empty());
        assert_eq!(graph.connection_count(), 0);
    }

    #[test]
    fn entrance_connects_to_only_the_nearest_available_route_port() {
        let mut memory = SpatialMemory::new();
        let bounds = Bounds::new((0, 0, 0), (0, 0, 0));
        let house = memory
            .register("house", "building", bounds, None, [] as [&str; 0])
            .unwrap();
        let road_a = memory
            .register("road-a", "road", bounds, None, [] as [&str; 0])
            .unwrap();
        let road_b = memory
            .register("road-b", "road", bounds, None, [] as [&str; 0])
            .unwrap();
        let mut graph = ConnectionGraph::new();
        let door = graph
            .add_port(
                house,
                "door",
                (0, 1, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        let near = graph
            .add_port(road_a, "near", (1, 1, 0), None, "road", 2, [] as [&str; 0])
            .unwrap();
        // Same distance from the entrance as `near`, but deliberately outside
        // the route-to-route connection radius from `near` (distance 2).
        graph
            .add_port(
                road_b,
                "farther-tie",
                (-1, 1, 0),
                None,
                "road",
                2,
                [] as [&str; 0],
            )
            .unwrap();

        let report = auto_connect_compatible_ports(&mut graph, 1, 0);
        assert_eq!(report.created.len(), 1);
        assert_eq!(graph.connections_for_port(door)[0].from, door);
        assert_eq!(graph.connections_for_port(door)[0].to, near);
    }

    #[test]
    fn connects_nearby_route_endpoints_and_is_idempotent() {
        let mut memory = SpatialMemory::new();
        let bounds = Bounds::new((0, 0, 0), (0, 0, 0));
        let a = memory
            .register("path-a", "road", bounds, None, [] as [&str; 0])
            .unwrap();
        let b = memory
            .register("path-b", "road", bounds, None, [] as [&str; 0])
            .unwrap();
        let mut graph = ConnectionGraph::new();
        graph
            .add_port(a, "end", (0, 0, 0), None, "road", 2, [] as [&str; 0])
            .unwrap();
        graph
            .add_port(b, "start", (0, 0, 0), None, "path", 2, [] as [&str; 0])
            .unwrap();

        let first = auto_connect_compatible_ports(&mut graph, 0, 0);
        let second = auto_connect_compatible_ports(&mut graph, 0, 0);
        assert_eq!(first.created.len(), 1);
        assert!(second.created.is_empty());
        assert_eq!(graph.connection_count(), 1);
        assert!(graph.validate_index());
    }
}
