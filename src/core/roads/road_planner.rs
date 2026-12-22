//! Deterministic A* planner for pedestrian roads on a voxel terrain.
//!
//! This module plans a route only; it does not mutate `VoxelGrid` or place
//! blocks. The caller supplies surface heights and obstacle information via
//! `RoadWorld`, then turns the returned route into slabs, stairs, and road
//! materials. Keeping search separate from rendering makes the planner
//! testable and prevents route finding from partially modifying a build.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::error::Error;
use std::fmt;

const CARDINAL_COST: u64 = 1_000;
const DIAGONAL_COST: u64 = 1_414;
const NO_DIRECTION: u8 = 8;

/// The horizontal rectangle in which a route search is allowed to travel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchBounds {
    pub min_x: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_z: i32,
}

impl SearchBounds {
    pub const fn new(a: (i32, i32), b: (i32, i32)) -> Self {
        Self {
            min_x: if a.0 < b.0 { a.0 } else { b.0 },
            min_z: if a.1 < b.1 { a.1 } else { b.1 },
            max_x: if a.0 > b.0 { a.0 } else { b.0 },
            max_z: if a.1 > b.1 { a.1 } else { b.1 },
        }
    }

    pub const fn contains(self, x: i32, z: i32) -> bool {
        x >= self.min_x && x <= self.max_x && z >= self.min_z && z <= self.max_z
    }
}

/// Read-only view of the terrain used by the route planner.
pub trait RoadWorld {
    fn surface_y(&self, x: i32, z: i32) -> Option<i32>;

    fn is_obstacle(&self, x: i32, z: i32) -> bool;

    fn extra_cost(&self, _x: i32, _z: i32) -> u32 {
        0
    }
}

/// Cost and safety constraints for A* route search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoadConfig {
    /// Allow diagonal movement. Diagonal corner-cutting is always prevented.
    pub allow_diagonal: bool,
    /// Largest permitted one-cell increase in surface height.
    pub max_step_up: i32,
    /// Largest permitted one-cell decrease in surface height.
    pub max_step_down: i32,
    /// Additional cost per block of absolute elevation change.
    pub elevation_cost: u32,
    /// Additional cost per 45-degree direction change.
    pub turn_cost: u32,
    /// Multiplier applied to `RoadWorld::extra_cost` for each entered cell.
    pub terrain_cost_multiplier: u32,
    /// Hard upper bound on the number of expanded A* states.
    pub max_expansions: usize,
    /// Optional bounds that prevent the search from leaving the build area.
    pub bounds: Option<SearchBounds>,
}

impl Default for RoadConfig {
    fn default() -> Self {
        Self {
            allow_diagonal: true,
            max_step_up: 1,
            max_step_down: 2,
            elevation_cost: 350,
            turn_cost: 120,
            terrain_cost_multiplier: 1,
            max_expansions: 250_000,
            bounds: None,
        }
    }
}

impl RoadConfig {
    fn validate(self) -> Result<(), RoadError> {
        if self.max_step_up < 0 {
            return Err(RoadError::InvalidConfig("max_step_up cannot be negative"));
        }
        if self.max_step_down < 0 {
            return Err(RoadError::InvalidConfig("max_step_down cannot be negative"));
        }
        if self.max_expansions == 0 {
            return Err(RoadError::InvalidConfig(
                "max_expansions must be at least one",
            ));
        }
        Ok(())
    }
}

/// A single route position, including the terrain surface height.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoutePoint {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl RoutePoint {
    pub const fn position(self) -> (i32, i32, i32) {
        (self.x, self.y, self.z)
    }
}

/// Result of a successful path search. Consecutive points are adjacent in XZ.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoadRoute {
    pub points: Vec<RoutePoint>,
    /// Total A* cost in fixed-point units (1,000 = one cardinal block).
    pub total_cost: u64,
    pub expanded_nodes: usize,
}

impl RoadRoute {
    pub fn is_contiguous(&self) -> bool {
        self.points.windows(2).all(|pair| {
            let dx = (pair[1].x as i64 - pair[0].x as i64).abs();
            let dz = (pair[1].z as i64 - pair[0].z as i64).abs();
            dx <= 1 && dz <= 1 && (dx != 0 || dz != 0)
        })
    }

    /// Returns only endpoints, corners, and points where the slope changes.
    pub fn waypoints(&self) -> Vec<RoutePoint> {
        if self.points.len() <= 2 {
            return self.points.clone();
        }

        let mut result = Vec::with_capacity(self.points.len());
        result.push(self.points[0]);

        for index in 1..self.points.len() - 1 {
            let previous = self.points[index - 1];
            let current = self.points[index];
            let next = self.points[index + 1];
            let incoming = step_signature(previous, current);
            let outgoing = step_signature(current, next);
            if incoming != outgoing {
                result.push(current);
            }
        }

        if let Some(last) = self.points.last().copied() {
            result.push(last);
        }
        result
    }

    pub fn xz_points(&self) -> Vec<(i32, i32)> {
        self.points.iter().map(|point| (point.x, point.z)).collect()
    }
}

fn step_signature(a: RoutePoint, b: RoutePoint) -> (i32, i32, i32) {
    (
        (b.x as i64 - a.x as i64).signum() as i32,
        (b.z as i64 - a.z as i64).signum() as i32,
        (b.y as i64 - a.y as i64).signum() as i32,
    )
}

/// Errors that can occur while planning a route.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RoadError {
    InvalidConfig(&'static str),
    StartOutOfBounds,
    GoalOutOfBounds,
    StartOutsideTerrain,
    GoalOutsideTerrain,
    StartBlocked,
    GoalBlocked,
    NoPath { expanded_nodes: usize },
    SearchLimit { expanded_nodes: usize },
    BrokenPredecessorChain,
}

impl fmt::Display for RoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(message) => write!(f, "invalid road planner config: {message}"),
            Self::StartOutOfBounds => write!(f, "road start is outside search bounds"),
            Self::GoalOutOfBounds => write!(f, "road goal is outside search bounds"),
            Self::StartOutsideTerrain => write!(f, "road start is outside generated terrain"),
            Self::GoalOutsideTerrain => write!(f, "road goal is outside generated terrain"),
            Self::StartBlocked => write!(f, "road start is blocked by an obstacle"),
            Self::GoalBlocked => write!(f, "road goal is blocked by an obstacle"),
            Self::NoPath { expanded_nodes } => write!(
                f,
                "no road route found after expanding {expanded_nodes} nodes"
            ),
            Self::SearchLimit { expanded_nodes } => write!(
                f,
                "road route search reached its limit after expanding {expanded_nodes} nodes"
            ),
            Self::BrokenPredecessorChain => {
                write!(f, "road planner produced an incomplete predecessor chain")
            }
        }
    }
}

impl Error for RoadError {}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct SearchState {
    x: i32,
    z: i32,
    direction: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct OpenEntry {
    state: SearchState,
    cost: u64,
    estimate: u64,
}

impl Ord for OpenEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimate
            .cmp(&self.estimate)
            .then_with(|| other.cost.cmp(&self.cost))
            .then_with(|| other.state.x.cmp(&self.state.x))
            .then_with(|| other.state.z.cmp(&self.state.z))
            .then_with(|| other.state.direction.cmp(&self.state.direction))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

const DIRECTIONS: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

/// Finds a lowest-cost route from `start` to `goal` using deterministic A*.
pub fn find_route<W: RoadWorld>(
    world: &W,
    start: (i32, i32),
    goal: (i32, i32),
    config: RoadConfig,
) -> Result<RoadRoute, RoadError> {
    config.validate()?;

    if let Some(bounds) = config.bounds {
        if !bounds.contains(start.0, start.1) {
            return Err(RoadError::StartOutOfBounds);
        }
        if !bounds.contains(goal.0, goal.1) {
            return Err(RoadError::GoalOutOfBounds);
        }
    }

    let start_y = world
        .surface_y(start.0, start.1)
        .ok_or(RoadError::StartOutsideTerrain)?;
    world
        .surface_y(goal.0, goal.1)
        .ok_or(RoadError::GoalOutsideTerrain)?;

    if world.is_obstacle(start.0, start.1) {
        return Err(RoadError::StartBlocked);
    }
    if world.is_obstacle(goal.0, goal.1) {
        return Err(RoadError::GoalBlocked);
    }

    let start_state = SearchState {
        x: start.0,
        z: start.1,
        direction: NO_DIRECTION,
    };

    if start == goal {
        return Ok(RoadRoute {
            points: vec![RoutePoint {
                x: start.0,
                y: start_y,
                z: start.1,
            }],
            total_cost: 0,
            expanded_nodes: 0,
        });
    }

    let mut open = BinaryHeap::new();
    let mut best_cost: HashMap<SearchState, u64> = HashMap::new();
    let mut came_from: HashMap<SearchState, SearchState> = HashMap::new();
    best_cost.insert(start_state, 0);
    open.push(OpenEntry {
        state: start_state,
        cost: 0,
        estimate: heuristic(start, goal, config.allow_diagonal),
    });

    let mut expanded_nodes = 0usize;

    while let Some(entry) = open.pop() {
        if best_cost.get(&entry.state).copied() != Some(entry.cost) {
            continue;
        }

        if expanded_nodes >= config.max_expansions {
            return Err(RoadError::SearchLimit { expanded_nodes });
        }
        expanded_nodes += 1;

        if (entry.state.x, entry.state.z) == goal {
            return reconstruct_route(
                world,
                entry.state,
                start_state,
                entry.cost,
                expanded_nodes,
                &came_from,
            );
        }

        for direction in 0..8 {
            if !config.allow_diagonal && direction % 2 == 1 {
                continue;
            }

            let (dx, dz) = DIRECTIONS[direction];
            let Some(next_x) = entry.state.x.checked_add(dx) else {
                continue;
            };
            let Some(next_z) = entry.state.z.checked_add(dz) else {
                continue;
            };

            if config
                .bounds
                .is_some_and(|bounds| !bounds.contains(next_x, next_z))
            {
                continue;
            }

            if dx != 0 && dz != 0 {
                let side_a = (entry.state.x + dx, entry.state.z);
                let side_b = (entry.state.x, entry.state.z + dz);
                if !is_clear_cell(world, config, side_a.0, side_a.1)
                    || !is_clear_cell(world, config, side_b.0, side_b.1)
                {
                    continue;
                }
            }

            let Some(next_y) = world.surface_y(next_x, next_z) else {
                continue;
            };
            if world.is_obstacle(next_x, next_z) {
                continue;
            }

            let Some(current_y) = world.surface_y(entry.state.x, entry.state.z) else {
                continue;
            };
            let height_delta = next_y as i64 - current_y as i64;
            if height_delta > config.max_step_up as i64
                || -height_delta > config.max_step_down as i64
            {
                continue;
            }

            let next_state = SearchState {
                x: next_x,
                z: next_z,
                direction: direction as u8,
            };
            let movement_cost = if dx != 0 && dz != 0 {
                DIAGONAL_COST
            } else {
                CARDINAL_COST
            };
            let elevation_cost = height_delta
                .unsigned_abs()
                .saturating_mul(config.elevation_cost as u64);
            let terrain_cost = (world.extra_cost(next_x, next_z) as u64)
                .saturating_mul(config.terrain_cost_multiplier as u64);
            let turn_cost = if entry.state.direction == NO_DIRECTION {
                0
            } else {
                let difference = direction.abs_diff(entry.state.direction as usize) as u64;
                difference.min(8 - difference) * config.turn_cost as u64
            };

            let step_cost = movement_cost
                .saturating_add(elevation_cost)
                .saturating_add(terrain_cost)
                .saturating_add(turn_cost);
            let Some(candidate_cost) = entry.cost.checked_add(step_cost) else {
                continue;
            };

            let is_better = best_cost
                .get(&next_state)
                .map_or(true, |known| candidate_cost < *known);
            if !is_better {
                continue;
            }

            best_cost.insert(next_state, candidate_cost);
            came_from.insert(next_state, entry.state);
            let estimate = candidate_cost.saturating_add(heuristic(
                (next_x, next_z),
                goal,
                config.allow_diagonal,
            ));
            open.push(OpenEntry {
                state: next_state,
                cost: candidate_cost,
                estimate,
            });
        }
    }

    Err(RoadError::NoPath { expanded_nodes })
}

/// Deterministically pulls flat zig-zag stretches into contiguous diagonal
/// Bresenham lines without crossing obstacles, cutting corners, leaving search
/// bounds, crossing height changes, or entering higher-cost terrain.
///
/// Sloped segments are left untouched so downstream stair placement remains
/// cleanly axis-aligned.
pub fn smooth_route<W: RoadWorld>(world: &W, route: &RoadRoute, config: RoadConfig) -> RoadRoute {
    const MAX_LOOKAHEAD: usize = 24;

    if route.points.len() <= 2 || !config.allow_diagonal {
        return route.clone();
    }

    let mut out = Vec::with_capacity(route.points.len());
    out.push(route.points[0]);
    let mut i = 0usize;

    while i + 1 < route.points.len() {
        let start = route.points[i];
        let max_j = (i + MAX_LOOKAHEAD).min(route.points.len() - 1);
        let mut chosen: Option<(usize, Vec<RoutePoint>)> = None;

        for j in (i + 2..=max_j).rev() {
            let end = route.points[j];
            if end.y != start.y {
                continue;
            }
            if route.points[i..=j].iter().any(|p| p.y != start.y) {
                continue;
            }
            let max_allowed_cost = route.points[i..=j]
                .iter()
                .map(|p| world.extra_cost(p.x, p.z))
                .max()
                .unwrap_or(0);
            let ray = bresenham_flat_ray(start.x, start.z, end.x, end.z, start.y);
            if ray.len() >= j - i + 1 {
                continue;
            }
            if is_clear_flat_ray(world, config, &ray, start.y, max_allowed_cost) {
                chosen = Some((j, ray));
                break;
            }
        }

        if let Some((j, ray)) = chosen {
            out.extend_from_slice(&ray[1..]);
            i = j;
        } else {
            out.push(route.points[i + 1]);
            i += 1;
        }
    }

    let smoothed = RoadRoute {
        points: out,
        total_cost: route.total_cost,
        expanded_nodes: route.expanded_nodes,
    };
    if smoothed.is_contiguous() {
        smoothed
    } else {
        route.clone()
    }
}

fn bresenham_flat_ray(x0: i32, z0: i32, x1: i32, z1: i32, y: i32) -> Vec<RoutePoint> {
    let mut x = x0;
    let mut z = z0;
    let dx = (x1 - x0).abs();
    let dz = -(z1 - z0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sz = if z0 < z1 { 1 } else { -1 };
    let mut err = dx + dz;
    let mut points = Vec::with_capacity(dx.max(-dz) as usize + 1);

    loop {
        points.push(RoutePoint { x, y, z });
        if x == x1 && z == z1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dz {
            err += dz;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            z += sz;
        }
    }
    points
}

fn is_clear_flat_ray<W: RoadWorld>(
    world: &W,
    config: RoadConfig,
    ray: &[RoutePoint],
    expected_y: i32,
    max_extra_cost: u32,
) -> bool {
    for pair in ray.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if !is_clear_cell(world, config, b.x, b.z)
            || world.surface_y(b.x, b.z) != Some(expected_y)
            || world.extra_cost(b.x, b.z) > max_extra_cost
        {
            return false;
        }
        if a.x != b.x && a.z != b.z {
            let side_a = (b.x, a.z);
            let side_b = (a.x, b.z);
            if !is_clear_cell(world, config, side_a.0, side_a.1)
                || !is_clear_cell(world, config, side_b.0, side_b.1)
                || world.surface_y(side_a.0, side_a.1) != Some(expected_y)
                || world.surface_y(side_b.0, side_b.1) != Some(expected_y)
                || world.extra_cost(side_a.0, side_a.1) > max_extra_cost
                || world.extra_cost(side_b.0, side_b.1) > max_extra_cost
            {
                return false;
            }
        }
    }
    true
}

fn is_clear_cell<W: RoadWorld>(world: &W, config: RoadConfig, x: i32, z: i32) -> bool {
    config.bounds.map_or(true, |bounds| bounds.contains(x, z))
        && world.surface_y(x, z).is_some()
        && !world.is_obstacle(x, z)
}

fn heuristic(from: (i32, i32), to: (i32, i32), diagonal: bool) -> u64 {
    let dx = (from.0 as i64 - to.0 as i64).unsigned_abs();
    let dz = (from.1 as i64 - to.1 as i64).unsigned_abs();
    if diagonal {
        let diagonal_steps = dx.min(dz);
        let straight_steps = dx.max(dz) - diagonal_steps;
        diagonal_steps * DIAGONAL_COST + straight_steps * CARDINAL_COST
    } else {
        (dx + dz) * CARDINAL_COST
    }
}

fn reconstruct_route<W: RoadWorld>(
    world: &W,
    goal_state: SearchState,
    start_state: SearchState,
    total_cost: u64,
    expanded_nodes: usize,
    came_from: &HashMap<SearchState, SearchState>,
) -> Result<RoadRoute, RoadError> {
    let mut reversed = vec![goal_state];
    let mut current = goal_state;

    while current != start_state {
        current = came_from
            .get(&current)
            .copied()
            .ok_or(RoadError::BrokenPredecessorChain)?;
        reversed.push(current);
    }
    reversed.reverse();

    let mut points = Vec::with_capacity(reversed.len());
    for state in reversed {
        let y = world
            .surface_y(state.x, state.z)
            .ok_or(RoadError::BrokenPredecessorChain)?;
        points.push(RoutePoint {
            x: state.x,
            y,
            z: state.z,
        });
    }

    let route = RoadRoute {
        points,
        total_cost,
        expanded_nodes,
    };
    if !route.is_contiguous() {
        return Err(RoadError::BrokenPredecessorChain);
    }
    Ok(route)
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::{RoadConfig, RoadError, RoadRoute, RoadWorld, SearchBounds, find_route, smooth_route};

    #[derive(Default)]
    struct TestWorld {
        bounds: Option<SearchBounds>,
        blocked: HashSet<(i32, i32)>,
        heights: HashMap<(i32, i32), i32>,
        costs: HashMap<(i32, i32), u32>,
    }

    impl RoadWorld for TestWorld {
        fn surface_y(&self, x: i32, z: i32) -> Option<i32> {
            if self.bounds.is_some_and(|bounds| !bounds.contains(x, z)) {
                return None;
            }
            Some(self.heights.get(&(x, z)).copied().unwrap_or(0))
        }

        fn is_obstacle(&self, x: i32, z: i32) -> bool {
            self.blocked.contains(&(x, z))
        }

        fn extra_cost(&self, x: i32, z: i32) -> u32 {
            self.costs.get(&(x, z)).copied().unwrap_or(0)
        }
    }

    fn bounded_world(min: (i32, i32), max: (i32, i32)) -> TestWorld {
        TestWorld {
            bounds: Some(SearchBounds::new(min, max)),
            ..TestWorld::default()
        }
    }

    fn default_config(bounds: SearchBounds) -> RoadConfig {
        RoadConfig {
            bounds: Some(bounds),
            ..RoadConfig::default()
        }
    }

    #[test]
    fn finds_a_straight_route() {
        let world = bounded_world((0, 0), (5, 0));
        let route = find_route(
            &world,
            (0, 0),
            (5, 0),
            default_config(SearchBounds::new((0, 0), (5, 0))),
        )
            .unwrap();

        assert_eq!(route.points.len(), 6);
        assert_eq!(route.total_cost, 5 * 1_000);
        assert!(route.is_contiguous());
        assert_eq!(route.waypoints().len(), 2);
    }

    #[test]
    fn routes_around_a_blocked_wall() {
        let mut world = bounded_world((0, -2), (4, 2));
        for z in -1..=1 {
            world.blocked.insert((2, z));
        }

        let route = find_route(
            &world,
            (0, 0),
            (4, 0),
            default_config(SearchBounds::new((0, -2), (4, 2))),
        )
            .unwrap();

        assert!(route.is_contiguous());
        assert!(
            route
                .points
                .iter()
                .all(|point| !world.blocked.contains(&(point.x, point.z)))
        );
        assert!(route.points.iter().any(|point| point.z.abs() == 2));
    }

    #[test]
    fn rejects_a_slope_steeper_than_the_configured_limit() {
        let mut world = bounded_world((0, 0), (4, 0));
        for x in 2..=4 {
            world.heights.insert((x, 0), 3);
        }
        let config = RoadConfig {
            max_step_up: 1,
            max_step_down: 1,
            ..default_config(SearchBounds::new((0, 0), (4, 0)))
        };

        assert!(matches!(
            find_route(&world, (0, 0), (4, 0), config),
            Err(RoadError::NoPath { .. })
        ));
    }

    #[test]
    fn accepts_a_gradual_slope() {
        let mut world = bounded_world((0, 0), (3, 0));
        for x in 0..=3 {
            world.heights.insert((x, 0), x);
        }
        let config = RoadConfig {
            max_step_up: 1,
            ..default_config(SearchBounds::new((0, 0), (3, 0)))
        };

        let route = find_route(&world, (0, 0), (3, 0), config).unwrap();
        assert_eq!(
            route.points.iter().map(|point| point.y).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn does_not_cut_diagonal_corners() {
        let mut world = bounded_world((0, 0), (1, 1));
        world.blocked.insert((1, 0));
        world.blocked.insert((0, 1));
        let config = default_config(SearchBounds::new((0, 0), (1, 1)));

        assert!(matches!(
            find_route(&world, (0, 0), (1, 1), config),
            Err(RoadError::NoPath { .. })
        ));
    }

    #[test]
    fn prefers_lower_extra_cost_when_a_detour_is_available() {
        let mut world = bounded_world((0, -1), (4, 1));
        for x in 1..=3 {
            world.costs.insert((x, 0), 5_000);
        }
        let route = find_route(
            &world,
            (0, 0),
            (4, 0),
            default_config(SearchBounds::new((0, -1), (4, 1))),
        )
            .unwrap();

        assert!(route.points.iter().any(|point| point.z != 0));
    }

    #[test]
    fn same_start_and_goal_returns_one_point() {
        let world = bounded_world((-1, -1), (1, 1));
        let route = find_route(
            &world,
            (0, 0),
            (0, 0),
            default_config(SearchBounds::new((-1, -1), (1, 1))),
        )
            .unwrap();

        assert_eq!(route.points.len(), 1);
        assert_eq!(route.total_cost, 0);
        assert_eq!(route.expanded_nodes, 0);
    }

    #[test]
    fn search_limit_is_reported_instead_of_running_unbounded() {
        let world = bounded_world((0, 0), (20, 20));
        let config = RoadConfig {
            max_expansions: 1,
            ..default_config(SearchBounds::new((0, 0), (20, 20)))
        };

        assert!(matches!(
            find_route(&world, (0, 0), (20, 20), config),
            Err(RoadError::SearchLimit { expanded_nodes: 1 })
        ));
    }

    #[test]
    fn produces_deterministic_routes() {
        let mut world = bounded_world((0, -2), (4, 2));
        for z in -1..=1 {
            world.blocked.insert((2, z));
        }
        let config = default_config(SearchBounds::new((0, -2), (4, 2)));

        let first: RoadRoute = find_route(&world, (0, 0), (4, 0), config).unwrap();
        let second = find_route(&world, (0, 0), (4, 0), config).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn smooth_route_pulls_flat_cardinal_zigzag_into_diagonal() {
        let world = bounded_world((0, 0), (8, 8));
        let cardinal_config = RoadConfig {
            allow_diagonal: false,
            ..default_config(SearchBounds::new((0, 0), (8, 8)))
        };
        let raw = find_route(&world, (0, 0), (6, 6), cardinal_config).unwrap();
        assert_eq!(raw.points.len(), 13);

        let smooth_config = RoadConfig {
            allow_diagonal: true,
            ..cardinal_config
        };
        let smoothed = smooth_route(&world, &raw, smooth_config);
        assert_eq!(smoothed.points.len(), 7);
        assert!(smoothed.is_contiguous());
        assert_eq!(smoothed.points.first(), raw.points.first());
        assert_eq!(smoothed.points.last(), raw.points.last());
    }

    #[test]
    fn smooth_route_preserves_obstacles_and_cost_detours() {
        let mut world = bounded_world((0, -2), (6, 2));
        for x in 1..=5 {
            world.costs.insert((x, 0), 5_000);
        }
        let cardinal_config = RoadConfig {
            allow_diagonal: false,
            ..default_config(SearchBounds::new((0, -2), (6, 2)))
        };
        let raw = find_route(&world, (0, 0), (6, 0), cardinal_config).unwrap();
        let smoothed = smooth_route(
            &world,
            &raw,
            RoadConfig {
                allow_diagonal: true,
                ..cardinal_config
            },
        );
        assert!(smoothed.points.iter().all(|p| world.extra_cost(p.x, p.z) == 0));
    }
}