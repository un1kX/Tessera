//! Road junctions and physical road geometry refinement.
//!
//! A road segment keeps its centerline independently from its voxel rendering.
//! Junctions are represented as additional ports on the owning road object, so
//! the semantic graph can branch without losing the original segment identity.
//! The geometry pass upgrades crossings, T/Y-branches, endpoint merges, sharp
//! turns, width steps, and elevation changes into one coherent voxel surface.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::core::connection::{ConnectionGraph, Port};
use crate::core::palette::Palette;
use crate::core::primitives::{
    build_road_route, is_clearable_road_vegetation, is_paved_road_block, plan_road,
    sample_road_material,
};
use crate::core::spatial::{Bounds, ObjectId, SpatialMemory};
use crate::core::voxel::{
    Facing, VoxelGrid, base_block_id, is_natural_terrain_block, orient_stair, solid_to_stair,
};

/// One centerline sample in block coordinates. `y` is the ground/surface base
/// used by the A* planner; the rendered road surface is normally at `y + 1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoadPoint {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// Retained centerline metadata for a road/path object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoadSegment {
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

    fn with_kind(
        object: ObjectId,
        points: Vec<RoadPoint>,
        width: u16,
        is_bridge: bool,
    ) -> Option<Self> {
        (points.len() >= 2).then_some(Self {
            object,
            points,
            width: width.max(1),
            is_bridge,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoadJunctionConfig {
    pub max_connection_distance: i32,
    pub search_margin: i32,
    pub max_step_up: i32,
    pub max_step_down: i32,
    pub max_vertical_distance: i32,
    pub min_road_width: i32,
    pub max_road_width: i32,
    pub max_junctions: usize,
    pub min_endpoint_clearance: u16,
}

impl Default for RoadJunctionConfig {
    fn default() -> Self {
        Self {
            max_connection_distance: 64,
            search_margin: 16,
            max_step_up: 1,
            max_step_down: 1,
            max_vertical_distance: 6,
            min_road_width: 2,
            max_road_width: 4,
            max_junctions: 64,
            min_endpoint_clearance: 2,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoadJunctionReport {
    pub entrances_considered: usize,
    pub junctions_built: usize,
    pub unreachable_entrances: usize,
    pub candidate_segments_tested: usize,
    pub build_failures: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoadGeometryConfig {
    pub max_junction_snap_distance: i32,
    pub max_endpoint_merge_distance: i32,
    pub max_vertical_delta: i32,
    pub min_flare_length: i32,
    pub max_flare_length: i32,
    pub max_grade_delta: i32,
    pub min_turn_angle_deg: u16,
    pub max_hubs: usize,
}

impl Default for RoadGeometryConfig {
    fn default() -> Self {
        Self {
            max_junction_snap_distance: 3,
            max_endpoint_merge_distance: 3,
            max_vertical_delta: 3,
            min_flare_length: 2,
            max_flare_length: 6,
            max_grade_delta: 3,
            min_turn_angle_deg: 25,
            max_hubs: 256,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RoadGeometryReport {
    pub crossroads_built: usize,
    pub t_junctions_built: usize,
    pub y_junctions_built: usize,
    pub merges_built: usize,
    pub turns_smoothed: usize,
    pub width_transitions_built: usize,
    pub height_transitions_built: usize,
    pub cells_updated: usize,
    pub bridge_cells_preserved: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RoadJunctionError {
    Spatial(String),
    Connection(String),
}

impl fmt::Display for RoadJunctionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spatial(message) => {
                write!(f, "road junction spatial registration failed: {message}")
            }
            Self::Connection(message) => {
                write!(f, "road junction graph registration failed: {message}")
            }
        }
    }
}

impl Error for RoadJunctionError {}

#[derive(Clone, Copy, Debug)]
struct Projection {
    point: RoadPoint,
    distance_sq: u64,
    along: f64,
    total: f64,
    tangent: (i32, i32),
}

#[derive(Clone, Debug)]
struct Candidate {
    distance: u64,
    vertical: u64,
    segment: RoadSegment,
    projection: Projection,
}

pub fn connect_entrances_to_route_interiors(
    grid: &mut VoxelGrid,
    spatial: &mut SpatialMemory,
    graph: &mut ConnectionGraph,
    segments: &mut Vec<RoadSegment>,
    config: RoadJunctionConfig,
) -> Result<RoadJunctionReport, RoadJunctionError> {
    let max_distance = config.max_connection_distance.clamp(1, 128) as u64;
    let max_vertical = config.max_vertical_distance.max(0) as u64;
    let search_margin = config.search_margin.clamp(4, 256);
    let max_step_up = config.max_step_up.clamp(0, 1);
    let max_step_down = config.max_step_down.clamp(0, 1);
    let min_width = config.min_road_width.clamp(1, 16);
    let max_width = config.max_road_width.clamp(min_width, 16);
    let max_junctions = config.max_junctions.min(512);

    let entrances: Vec<Port> = graph
        .ports()
        .filter(|port| is_entrance_kind(&port.kind))
        .filter(|port| graph.connections_for_port(port.id).is_empty())
        .cloned()
        .collect();
    let mut report = RoadJunctionReport {
        entrances_considered: entrances.len(),
        ..RoadJunctionReport::default()
    };

    for entrance in entrances {
        if report.junctions_built >= max_junctions {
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

        let mut candidates = Vec::new();
        for segment in segments.iter() {
            if segment.object == entrance.object || segment.points.len() < 2 {
                continue;
            }
            let Some(projection) = project_to_segment_interior(
                &segment.points,
                start,
                config.min_endpoint_clearance as f64,
            ) else {
                continue;
            };
            let dx = (start.0 as i64 - projection.point.x as i64).unsigned_abs();
            let dz = (start.1 as i64 - projection.point.z as i64).unsigned_abs();
            let distance = dx.max(dz);
            let route_surface_y = projection.point.y.saturating_add(1);
            let vertical = (entrance.position.1 as i64 - route_surface_y as i64).unsigned_abs();
            if distance <= max_distance && vertical <= max_vertical {
                candidates.push(Candidate {
                    distance,
                    vertical,
                    segment: segment.clone(),
                    projection,
                });
            }
        }
        candidates.sort_by_key(|candidate| {
            (
                candidate.distance,
                candidate.vertical,
                candidate.segment.object,
                candidate.projection.point.x,
                candidate.projection.point.z,
            )
        });

        let mut connected = false;
        for candidate in candidates {
            report.candidate_segments_tested += 1;
            let goal = (candidate.projection.point.x, candidate.projection.point.z);
            let route =
                match plan_road(grid, start, goal, search_margin, max_step_up, max_step_down) {
                    Ok(route) => route,
                    Err(_) => continue,
                };

            let width =
                i32::from(entrance.width.min(candidate.segment.width)).clamp(min_width, max_width);
            let material = if candidate.segment.is_bridge {
                "minecraft:cobblestone".to_string()
            } else {
                let sample_pts: Vec<(i32, i32)> = candidate
                    .segment
                    .points
                    .iter()
                    .map(|point| (point.x, point.z))
                    .collect();
                sample_road_material(grid, &sample_pts, "minecraft:cobblestone")
            };
            let palette = Palette::single(material);
            if build_road_route(grid, &route, width, &palette).is_err() {
                report.build_failures += 1;
                continue;
            }

            let (Some(first), Some(last)) =
                (route.points.first().copied(), route.points.last().copied())
            else {
                report.build_failures += 1;
                continue;
            };

            let retained_points: Vec<RoadPoint> = route
                .points
                .iter()
                .map(|point| RoadPoint {
                    x: point.x,
                    y: point.y,
                    z: point.z,
                })
                .collect();
            let bounds = route_bounds(&retained_points, width);
            let connector_name = format!(
                "road_junction_spur_{}_{}_{}",
                entrance.object.get(),
                entrance.id.get(),
                candidate.segment.object.get()
            );
            let connector_object = spatial
                .register(
                    connector_name,
                    "road_connector",
                    bounds,
                    None,
                    ["infrastructure", "route", "junction_spur"],
                )
                .map_err(|error| RoadJunctionError::Spatial(error.to_string()))?;

            let start_facing = route
                .points
                .get(1)
                .map(|next| direction_between((first.x, first.z), (next.x, next.z)))
                .unwrap_or(facing);
            let end_facing = if route.points.len() > 1 {
                let previous = route.points[route.points.len() - 2];
                direction_between((last.x, last.z), (previous.x, previous.z))
            } else {
                direction_between(goal, start)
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
                    ["route", "endpoint", "junction_spur"],
                )
                .map_err(|error| RoadJunctionError::Connection(error.to_string()))?;
            let connector_end = graph
                .add_port(
                    connector_object,
                    "end",
                    (last.x, last.y.saturating_add(1), last.z),
                    Some(end_facing),
                    "road",
                    port_width,
                    ["route", "endpoint", "junction_spur"],
                )
                .map_err(|error| RoadJunctionError::Connection(error.to_string()))?;

            let junction_name = format!(
                "junction_{}_{}_{}",
                entrance.id.get(),
                candidate.projection.point.x,
                candidate.projection.point.z
            );
            let junction_port = graph
                .add_port(
                    candidate.segment.object,
                    junction_name,
                    (
                        candidate.projection.point.x,
                        candidate.projection.point.y.saturating_add(1),
                        candidate.projection.point.z,
                    ),
                    Some(direction_facing(candidate.projection.tangent)),
                    "road",
                    port_width,
                    ["route", "junction", "interior"],
                )
                .map_err(|error| RoadJunctionError::Connection(error.to_string()))?;

            graph
                .connect(
                    entrance.id,
                    connector_start,
                    "pedestrian",
                    ["automatic", "road_junction"],
                )
                .map_err(|error| RoadJunctionError::Connection(error.to_string()))?;
            graph
                .connect(
                    connector_end,
                    junction_port,
                    "road_network",
                    ["automatic", "road_junction", "interior_branch"],
                )
                .map_err(|error| RoadJunctionError::Connection(error.to_string()))?;

            if let Some(segment) = RoadSegment::new(connector_object, retained_points, port_width) {
                segments.push(segment);
            }

            report.junctions_built += 1;
            connected = true;
            break;
        }

        if !connected {
            report.unreachable_entrances += 1;
        }
    }

    Ok(report)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum HubKind {
    TurnFillet,
    Merge,
    YJunction,
    TJunction,
    Crossroad,
}

#[derive(Clone, Debug)]
struct HubArm {
    dir: (f64, f64),
    width: i32,
    base_y: i32,
    material: String,
    is_bridge: bool,
}

#[derive(Clone, Debug)]
struct RawHub {
    x: i32,
    z: i32,
    kind: HubKind,
    segment_indices: BTreeSet<usize>,
    branch_dir: Option<(f64, f64)>,
    arms: Vec<HubArm>,
    base_y_sum: i64,
    base_y_count: usize,
    bridge_y_sum: i64,
    bridge_y_count: usize,
    max_width: i32,
    materials: BTreeMap<String, usize>,
}

impl RawHub {
    fn from_kind(x: i32, z: i32, kind: HubKind) -> Self {
        Self {
            x,
            z,
            kind,
            segment_indices: BTreeSet::new(),
            branch_dir: None,
            arms: Vec::new(),
            base_y_sum: 0,
            base_y_count: 0,
            bridge_y_sum: 0,
            bridge_y_count: 0,
            max_width: 1,
            materials: BTreeMap::new(),
        }
    }

    fn record_segment(
        &mut self,
        seg_idx: usize,
        width: i32,
        base_y: i32,
        is_bridge: bool,
        mat: &str,
    ) {
        self.segment_indices.insert(seg_idx);
        self.max_width = self.max_width.max(width.max(1));
        if is_bridge {
            self.bridge_y_sum += base_y as i64;
            self.bridge_y_count += 1;
        } else {
            self.base_y_sum += base_y as i64;
            self.base_y_count += 1;
            *self.materials.entry(mat.to_string()).or_insert(0) += width.max(1) as usize;
        }
    }

    fn radius_hint(&self) -> f64 {
        let half_w = (self.max_width.max(1) as f64 - 1.0) * 0.5;
        match self.kind {
            HubKind::Crossroad => (half_w + 1.0) * std::f64::consts::SQRT_2 + 0.05,
            HubKind::TJunction => (half_w + 1.0) * std::f64::consts::SQRT_2 + 0.05,
            HubKind::YJunction => (half_w + 1.0) * std::f64::consts::SQRT_2 + 0.15,
            HubKind::Merge => half_w + 0.35,
            HubKind::TurnFillet => half_w + 0.3,
        }
    }
}

#[derive(Clone, Debug)]
struct MergedHub {
    x: i32,
    z: i32,
    kind: HubKind,
    segment_indices: BTreeSet<usize>,
    branch_dir: Option<(f64, f64)>,
    arms: Vec<HubArm>,
    base_y: i32,
    width: i32,
    material: String,
}

#[derive(Clone, Debug)]
struct PlacedCell {
    base_y: i32,
    material: String,
    is_core: bool,
    allow_planks: bool,
}

pub fn build_road_geometry(
    grid: &mut VoxelGrid,
    spatial: &mut SpatialMemory,
    graph: &ConnectionGraph,
    segments: &[RoadSegment],
    config: RoadGeometryConfig,
) -> Result<RoadGeometryReport, RoadJunctionError> {
    let mut report = RoadGeometryReport::default();
    if segments.is_empty() {
        return Ok(report);
    }

    let cleaned: Vec<Vec<RoadPoint>> = segments
        .iter()
        .map(|segment| dedup_points(&segment.points))
        .collect();
    let aabbs: Vec<(i32, i32, i32, i32)> = cleaned
        .iter()
        .map(|points| segment_aabb(points))
        .collect();
    let materials: Vec<String> = segments
        .iter()
        .zip(cleaned.iter())
        .map(|(segment, points)| {
            if segment.is_bridge {
                "minecraft:cobblestone".to_string()
            } else {
                let sample_pts: Vec<(i32, i32)> = points.iter().map(|p| (p.x, p.z)).collect();
                sample_road_material(grid, &sample_pts, "minecraft:cobblestone")
            }
        })
        .collect();

    let mut protected_bridge_cells: BTreeSet<(i32, i32)> = BTreeSet::new();
    for (segment, points) in segments.iter().zip(cleaned.iter()) {
        if !segment.is_bridge {
            continue;
        }
        let half = ((i32::from(segment.width).max(1) as f64) - 1.0) * 0.5;
        for pair in points.windows(2) {
            rasterize_capsule_2d(
                pair[0].x as f64,
                pair[0].z as f64,
                pair[1].x as f64,
                pair[1].z as f64,
                half,
                |x, z| {
                    protected_bridge_cells.insert((x, z));
                },
            );
        }
        if points.len() == 1 {
            let p = points[0];
            rasterize_disk_2d(p.x as f64, p.z as f64, half, |x, z| {
                protected_bridge_cells.insert((x, z));
            });
        }
    }

    let seg_by_object: BTreeMap<ObjectId, usize> = segments
        .iter()
        .enumerate()
        .map(|(idx, seg)| (seg.object, idx))
        .collect();

    let snap_dist = config.max_junction_snap_distance.clamp(0, 8) as f64;
    let merge_dist = config.max_endpoint_merge_distance.clamp(0, 8) as f64;
    let max_dy = config.max_vertical_delta.max(0) as i64;
    let min_turn_deg = config.min_turn_angle_deg.clamp(5, 175) as f64;

    let mut raw_hubs: Vec<RawHub> = Vec::new();

    // 1. Pairwise crossings (X-crossroads and touching branches).
    for i in 0..segments.len() {
        let pts_i = &cleaned[i];
        if pts_i.len() < 2 {
            continue;
        }
        for j in (i + 1)..segments.len() {
            let pts_j = &cleaned[j];
            if pts_j.len() < 2 {
                continue;
            }
            let margin = ((i32::from(segments[i].width) + i32::from(segments[j].width)) / 2)
                .saturating_add(config.max_junction_snap_distance.max(0));
            if !aabbs_overlap(aabbs[i], aabbs[j], margin) {
                continue;
            }
            let mut pair_hits: Vec<(i32, i32)> = Vec::new();
            for pair_a in pts_i.windows(2) {
                for pair_b in pts_j.windows(2) {
                    let Some((ix, iz, y_i, y_j, _, _)) =
                        segment_intersection_2d(pair_a[0], pair_a[1], pair_b[0], pair_b[1])
                    else {
                        continue;
                    };
                    if (y_i as i64 - y_j as i64).abs() > max_dy {
                        continue;
                    }
                    if pair_hits
                        .iter()
                        .any(|&(px, pz)| (px - ix).abs() <= 2 && (pz - iz).abs() <= 2)
                    {
                        continue;
                    }
                    pair_hits.push((ix, iz));

                    let i_end = is_near_endpoint(pts_i, ix, iz, 1.5);
                    let j_end = is_near_endpoint(pts_j, ix, iz, 1.5);
                    let dir_i = unit_vec(
                        (pair_a[1].x - pair_a[0].x) as f64,
                        (pair_a[1].z - pair_a[0].z) as f64,
                    );
                    let dir_j = unit_vec(
                        (pair_b[1].x - pair_b[0].x) as f64,
                        (pair_b[1].z - pair_b[0].z) as f64,
                    );

                    let (kind, branch_dir) = match (i_end, j_end) {
                        (false, false) => (HubKind::Crossroad, None),
                        (true, true) => (HubKind::Merge, None),
                        (true, false) => {
                            let outward_i = arm_outward_from_end(pts_i, ix, iz).or(dir_i);
                            match (dir_j, outward_i) {
                                (Some(main_d), Some(br_d)) => {
                                    (classify_branch_angle(main_d, br_d), Some(br_d))
                                }
                                _ => (HubKind::TJunction, outward_i),
                            }
                        }
                        (false, true) => {
                            let outward_j = arm_outward_from_end(pts_j, ix, iz).or(dir_j);
                            match (dir_i, outward_j) {
                                (Some(main_d), Some(br_d)) => {
                                    (classify_branch_angle(main_d, br_d), Some(br_d))
                                }
                                _ => (HubKind::TJunction, outward_j),
                            }
                        }
                    };

                    let mut hub = RawHub::from_kind(ix, iz, kind);
                    hub.branch_dir = branch_dir;
                    hub.record_segment(
                        i,
                        i32::from(segments[i].width),
                        y_i,
                        segments[i].is_bridge,
                        &materials[i],
                    );
                    hub.record_segment(
                        j,
                        i32::from(segments[j].width),
                        y_j,
                        segments[j].is_bridge,
                        &materials[j],
                    );
                    hub.arms.extend(arms_for_segment_at(
                        &segments[i],
                        pts_i,
                        ix,
                        iz,
                        &materials[i],
                    ));
                    hub.arms.extend(arms_for_segment_at(
                        &segments[j],
                        pts_j,
                        ix,
                        iz,
                        &materials[j],
                    ));
                    raw_hubs.push(hub);
                }
            }
        }
    }

    // 2. Endpoint-to-interior proximity (T- and Y-branches with a small gap).
    for i in 0..segments.len() {
        let pts_i = &cleaned[i];
        if pts_i.len() < 2 {
            continue;
        }
        let endpoints = [
            (pts_i[0], 0usize, true),
            (pts_i[pts_i.len() - 1], pts_i.len() - 1, false),
        ];
        for (ep, ep_idx, is_start) in endpoints {
            let outward = windowed_arm_dir(pts_i, ep_idx, is_start);
            for j in 0..segments.len() {
                if i == j {
                    continue;
                }
                let pts_j = &cleaned[j];
                if pts_j.len() < 2 {
                    continue;
                }
                let snap = snap_dist
                    + (i32::from(segments[i].width) + i32::from(segments[j].width)) as f64 * 0.25;
                let Some((px, pz, py, tangent_j)) = project_to_polyline(pts_j, ep.x, ep.z) else {
                    continue;
                };
                if is_near_endpoint(pts_j, px, pz, 1.5) {
                    continue;
                }
                let dist = (((ep.x - px) as f64).powi(2) + ((ep.z - pz) as f64).powi(2)).sqrt();
                if dist > snap || (ep.y as i64 - py as i64).abs() > max_dy {
                    continue;
                }
                let (kind, branch_dir) = match (tangent_j, outward) {
                    (Some(main_d), Some(br_d)) => (classify_branch_angle(main_d, br_d), Some(br_d)),
                    _ => (HubKind::TJunction, outward),
                };
                let mut hub = RawHub::from_kind(px, pz, kind);
                hub.branch_dir = branch_dir;
                hub.record_segment(
                    i,
                    i32::from(segments[i].width),
                    ep.y,
                    segments[i].is_bridge,
                    &materials[i],
                );
                hub.record_segment(
                    j,
                    i32::from(segments[j].width),
                    py,
                    segments[j].is_bridge,
                    &materials[j],
                );
                if let Some(br_d) = outward {
                    hub.arms.push(HubArm {
                        dir: br_d,
                        width: i32::from(segments[i].width).max(1),
                        base_y: ep.y,
                        material: materials[i].clone(),
                        is_bridge: segments[i].is_bridge,
                    });
                }
                hub.arms.extend(arms_for_segment_at(
                    &segments[j],
                    pts_j,
                    px,
                    pz,
                    &materials[j],
                ));
                raw_hubs.push(hub);
            }
        }
    }

    // 3. Endpoint-to-endpoint merges (ConnectionGraph edges and nearby endpoints).
    let mut seen_endpoint_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for connection in graph.connections() {
        let Some(port_a) = graph.get_port(connection.from) else {
            continue;
        };
        let Some(port_b) = graph.get_port(connection.to) else {
            continue;
        };
        if !is_route_kind(&port_a.kind) || !is_route_kind(&port_b.kind) {
            continue;
        }
        let (Some(&idx_a), Some(&idx_b)) = (
            seg_by_object.get(&port_a.object),
            seg_by_object.get(&port_b.object),
        ) else {
            continue;
        };
        if idx_a == idx_b {
            continue;
        }
        let dist = (((port_a.position.0 - port_b.position.0) as f64).powi(2)
            + ((port_a.position.2 - port_b.position.2) as f64).powi(2))
            .sqrt();
        if dist > merge_dist {
            continue;
        }
        let ordered = if idx_a < idx_b {
            (idx_a, idx_b)
        } else {
            (idx_b, idx_a)
        };
        seen_endpoint_pairs.insert(ordered);
        push_endpoint_merge(
            &mut raw_hubs,
            idx_a,
            idx_b,
            (port_a.position.0, port_a.position.2),
            (port_b.position.0, port_b.position.2),
            segments,
            &cleaned,
            &materials,
            max_dy,
        );
    }

    for i in 0..segments.len() {
        let pts_i = &cleaned[i];
        if pts_i.len() < 2 {
            continue;
        }
        for j in (i + 1)..segments.len() {
            let pts_j = &cleaned[j];
            if pts_j.len() < 2 || seen_endpoint_pairs.contains(&(i, j)) {
                continue;
            }
            let ends_i = [pts_i[0], pts_i[pts_i.len() - 1]];
            let ends_j = [pts_j[0], pts_j[pts_j.len() - 1]];
            for ei in ends_i {
                for ej in ends_j {
                    let dist =
                        (((ei.x - ej.x) as f64).powi(2) + ((ei.z - ej.z) as f64).powi(2)).sqrt();
                    if dist <= merge_dist && (ei.y as i64 - ej.y as i64).abs() <= max_dy {
                        push_endpoint_merge(
                            &mut raw_hubs,
                            i,
                            j,
                            (ei.x, ei.z),
                            (ej.x, ej.z),
                            segments,
                            &cleaned,
                            &materials,
                            max_dy,
                        );
                    }
                }
            }
        }
    }

    // 4. True sharp turns within individual non-bridge segments (peak bend angle).
    for (seg_idx, (segment, points)) in segments.iter().zip(cleaned.iter()).enumerate() {
        if segment.is_bridge || points.len() < 3 {
            continue;
        }
        let mut bends: Vec<Option<(f64, (f64, f64), (f64, f64))>> = vec![None; points.len()];
        for idx in 1..points.len() - 1 {
            let Some(back_dir) = windowed_arm_dir(points, idx, false) else {
                continue;
            };
            let Some(fwd_dir) = windowed_arm_dir(points, idx, true) else {
                continue;
            };
            let dot = (-back_dir.0 * fwd_dir.0 - back_dir.1 * fwd_dir.1).clamp(-1.0, 1.0);
            let bend_deg = dot.acos().to_degrees();
            if bend_deg >= min_turn_deg {
                bends[idx] = Some((bend_deg, back_dir, fwd_dir));
            }
        }

        let mut idx = 1usize;
        while idx < points.len() - 1 {
            if bends[idx].is_none() {
                idx += 1;
                continue;
            }
            let mut best_idx = idx;
            let mut best_deg = bends[idx].map_or(0.0, |(deg, ..)| deg);
            while idx < points.len() - 1 && bends[idx].is_some() {
                if let Some((deg, ..)) = bends[idx] {
                    if deg > best_deg + 1e-6 {
                        best_deg = deg;
                        best_idx = idx;
                    }
                }
                idx += 1;
            }
            let Some((_, back_dir, fwd_dir)) = bends[best_idx] else {
                continue;
            };
            let curr = points[best_idx];
            let mut hub = RawHub::from_kind(curr.x, curr.z, HubKind::TurnFillet);
            hub.record_segment(
                seg_idx,
                i32::from(segment.width),
                curr.y,
                false,
                &materials[seg_idx],
            );
            hub.arms.push(HubArm {
                dir: back_dir,
                width: i32::from(segment.width).max(1),
                base_y: curr.y,
                material: materials[seg_idx].clone(),
                is_bridge: false,
            });
            hub.arms.push(HubArm {
                dir: fwd_dir,
                width: i32::from(segment.width).max(1),
                base_y: curr.y,
                material: materials[seg_idx].clone(),
                is_bridge: false,
            });
            raw_hubs.push(hub);
        }
    }

    if raw_hubs.is_empty() {
        return Ok(report);
    }

    let merged_hubs = merge_hubs(raw_hubs, config.max_hubs.clamp(1, 512));
    let mut placed_cells: BTreeMap<(i32, i32), PlacedCell> = BTreeMap::new();
    let min_flare = config.min_flare_length.clamp(1, 12);
    let max_flare = config.max_flare_length.clamp(min_flare, 16);

    for (hub_idx, hub) in merged_hubs.iter().enumerate() {
        let mut hub_cells: BTreeMap<(i32, i32), PlacedCell> = BTreeMap::new();
        if hub
            .segment_indices
            .iter()
            .all(|&idx| segments[idx].is_bridge)
        {
            continue;
        }
        let half_w = (hub.width.max(1) as f64 - 1.0) * 0.5;
        let apron_r = match hub.kind {
            HubKind::Crossroad => {
                (half_w + 1.0) * std::f64::consts::SQRT_2
                    + 0.05
                    + if hub.segment_indices.len() >= 3 {
                    0.5
                } else {
                    0.0
                }
            }
            HubKind::TJunction => (half_w + 1.0) * std::f64::consts::SQRT_2 + 0.05,
            HubKind::YJunction => (half_w + 1.0) * std::f64::consts::SQRT_2 + 0.15,
            HubKind::Merge => half_w + 0.35,
            HubKind::TurnFillet => half_w + 0.3,
        };
        let allow_planks = hub.material.ends_with("_planks");
        let core_radius_only_center = matches!(hub.kind, HubKind::Merge | HubKind::TurnFillet);

        rasterize_disk_2d(hub.x as f64, hub.z as f64, apron_r, |x, z| {
            let dx = (x - hub.x) as f64;
            let dz = (z - hub.z) as f64;
            if let Some((bx, bz)) = hub.branch_dir {
                let dot = dx * bx + dz * bz;
                match hub.kind {
                    HubKind::TJunction if dot < -0.5 => return,
                    HubKind::YJunction
                    if dot < -0.5 && (dx * dx + dz * dz) > (half_w + 0.5).powi(2) =>
                        {
                            return;
                        }
                    _ => {}
                }
            }
            let is_core = if core_radius_only_center {
                x == hub.x && z == hub.z
            } else {
                true
            };
            insert_placed_cell(
                &mut hub_cells,
                grid,
                x,
                z,
                PlacedCell {
                    base_y: hub.base_y,
                    material: hub.material.clone(),
                    is_core,
                    allow_planks,
                },
            );
        });

        for arm in &hub.arms {
            if arm.is_bridge {
                continue;
            }
            let dy = (arm.base_y as i64 - hub.base_y as i64).abs() as i32;
            let dw = (hub.width - arm.width).abs();
            if arm.width != hub.width {
                report.width_transitions_built += 1;
            }
            if arm.base_y != hub.base_y {
                report.height_transitions_built += 1;
            }
            let base_flare = match hub.kind {
                HubKind::Crossroad => 3,
                HubKind::TJunction => 3,
                HubKind::YJunction => 4,
                HubKind::Merge => 2,
                HubKind::TurnFillet => 2,
            };
            let flare_len = base_flare
                .max(dw + 1)
                .max(dy + 2)
                .clamp(min_flare, max_flare);
            let start_w = if matches!(hub.kind, HubKind::TurnFillet) {
                arm.width as f64
            } else if matches!(
                hub.kind,
                HubKind::Crossroad | HubKind::TJunction | HubKind::YJunction
            ) {
                hub.width as f64 + 0.2
            } else {
                hub.width as f64
            };
            let arm_allow_planks = arm.material.ends_with("_planks") || allow_planks;
            let steps = flare_len * 2;
            for step in 0..=steps {
                let s = step as f64 * 0.5;
                let t = (s / flare_len as f64).clamp(0.0, 1.0);
                let st = t * t * (3.0 - 2.0 * t);
                let w = start_w + (arm.width as f64 - start_w) * st;
                let r = ((w - 1.0) * 0.5).max(0.0) + if w >= 2.0 { 0.15 } else { 0.0 };
                let cx = hub.x as f64 + arm.dir.0 * s;
                let cz = hub.z as f64 + arm.dir.1 * s;
                let is_core = s == 0.0 && !core_radius_only_center;

                rasterize_disk_2d(cx, cz, r, |x, z| {
                    let proj = ((x - hub.x) as f64 * arm.dir.0 + (z - hub.z) as f64 * arm.dir.1)
                        .clamp(0.0, flare_len as f64);
                    let cell_t = (proj / flare_len as f64).clamp(0.0, 1.0);
                    let cell_t_h = if proj <= 1.0 {
                        0.0
                    } else {
                        ((proj - 1.0) / (flare_len as f64 - 1.0).max(1.0)).clamp(0.0, 1.0)
                    };
                    let cell_y = (hub.base_y as f64 + (arm.base_y - hub.base_y) as f64 * cell_t_h)
                        .round() as i32;
                    let material = blend_road_material(&hub.material, &arm.material, cell_t, x, z);
                    insert_placed_cell(
                        &mut hub_cells,
                        grid,
                        x,
                        z,
                        PlacedCell {
                            base_y: cell_y,
                            material,
                            is_core,
                            allow_planks: arm_allow_planks,
                        },
                    );
                });
            }
        }

        let mut built_this_hub = 0usize;
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        let mut min_z = i32::MAX;
        let mut max_z = i32::MIN;

        for (coord, cell) in hub_cells {
            if protected_bridge_cells.contains(&coord)
                || grid.water_level_at(coord.0, coord.1).is_some()
            {
                report.bridge_cells_preserved += 1;
                continue;
            }
            if !can_edit_road_column(grid, coord.0, coord.1, &protected_bridge_cells) {
                continue;
            }
            min_x = min_x.min(coord.0);
            max_x = max_x.max(coord.0);
            min_y = min_y.min(cell.base_y);
            max_y = max_y.max(cell.base_y.saturating_add(1));
            min_z = min_z.min(coord.1);
            max_z = max_z.max(coord.1);
            insert_placed_cell(&mut placed_cells, grid, coord.0, coord.1, cell);
            built_this_hub += 1;
        }

        if built_this_hub > 0 {
            match hub.kind {
                HubKind::Crossroad => report.crossroads_built += 1,
                HubKind::TJunction => report.t_junctions_built += 1,
                HubKind::YJunction => report.y_junctions_built += 1,
                HubKind::Merge => report.merges_built += 1,
                HubKind::TurnFillet => report.turns_smoothed += 1,
            }
            if matches!(
                hub.kind,
                HubKind::Crossroad | HubKind::TJunction | HubKind::YJunction
            ) {
                let kind_label = match hub.kind {
                    HubKind::Crossroad => "road_crossroad",
                    HubKind::TJunction => "road_t_junction",
                    HubKind::YJunction => "road_y_junction",
                    _ => "road_junction",
                };
                let bounds = Bounds::new((min_x, min_y, min_z), (max_x, max_y, max_z));
                spatial
                    .register(
                        format!("{kind_label}_{hub_idx}_{}_{}", hub.x, hub.z),
                        kind_label,
                        bounds,
                        None,
                        ["infrastructure", "route", "road_intersection"],
                    )
                    .map_err(|error| RoadJunctionError::Spatial(error.to_string()))?;
            }
        }
    }

    let max_grade = config.max_grade_delta.clamp(0, 6);
    let mut committed_cells: BTreeMap<(i32, i32), PlacedCell> = BTreeMap::new();
    for (coord, cell) in placed_cells {
        if apply_placed_cell(grid, coord.0, coord.1, &cell, &protected_bridge_cells, max_grade) {
            report.cells_updated += 1;
            committed_cells.insert(coord, cell);
        }
    }

    place_ramp_stairs(grid, &committed_cells, &protected_bridge_cells);

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn push_endpoint_merge(
    raw_hubs: &mut Vec<RawHub>,
    idx_a: usize,
    idx_b: usize,
    pos_a: (i32, i32),
    pos_b: (i32, i32),
    segments: &[RoadSegment],
    cleaned: &[Vec<RoadPoint>],
    materials: &[String],
    max_dy: i64,
) {
    let ya = nearest_polyline_y(&cleaned[idx_a], pos_a.0, pos_a.1);
    let yb = nearest_polyline_y(&cleaned[idx_b], pos_b.0, pos_b.1);
    if (ya as i64 - yb as i64).abs() > max_dy {
        return;
    }
    let mx = ((pos_a.0 as f64 + pos_b.0 as f64) * 0.5).round() as i32;
    let mz = ((pos_a.1 as f64 + pos_b.1 as f64) * 0.5).round() as i32;
    let mut hub = RawHub::from_kind(mx, mz, HubKind::Merge);
    hub.record_segment(
        idx_a,
        i32::from(segments[idx_a].width),
        ya,
        segments[idx_a].is_bridge,
        &materials[idx_a],
    );
    hub.record_segment(
        idx_b,
        i32::from(segments[idx_b].width),
        yb,
        segments[idx_b].is_bridge,
        &materials[idx_b],
    );
    hub.arms.extend(arms_for_segment_at(
        &segments[idx_a],
        &cleaned[idx_a],
        mx,
        mz,
        &materials[idx_a],
    ));
    hub.arms.extend(arms_for_segment_at(
        &segments[idx_b],
        &cleaned[idx_b],
        mx,
        mz,
        &materials[idx_b],
    ));
    raw_hubs.push(hub);
}

fn dedup_points(points: &[RoadPoint]) -> Vec<RoadPoint> {
    let mut result = Vec::with_capacity(points.len());
    for &point in points {
        if result
            .last()
            .is_some_and(|prev: &RoadPoint| prev.x == point.x && prev.z == point.z)
        {
            continue;
        }
        result.push(point);
    }
    result
}

fn segment_aabb(points: &[RoadPoint]) -> (i32, i32, i32, i32) {
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    for p in points {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_z = min_z.min(p.z);
        max_z = max_z.max(p.z);
    }
    (min_x, min_z, max_x, max_z)
}

fn aabbs_overlap(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32), margin: i32) -> bool {
    a.0.saturating_sub(margin) <= b.2
        && a.2.saturating_add(margin) >= b.0
        && a.1.saturating_sub(margin) <= b.3
        && a.3.saturating_add(margin) >= b.1
}

fn segment_intersection_2d(
    a1: RoadPoint,
    a2: RoadPoint,
    b1: RoadPoint,
    b2: RoadPoint,
) -> Option<(i32, i32, i32, i32, f64, f64)> {
    let dax = (a2.x - a1.x) as f64;
    let daz = (a2.z - a1.z) as f64;
    let dbx = (b2.x - b1.x) as f64;
    let dbz = (b2.z - b1.z) as f64;
    let denom = dax * dbz - daz * dbx;
    if denom.abs() <= 1e-6 {
        return None;
    }
    let rx = (b1.x - a1.x) as f64;
    let rz = (b1.z - a1.z) as f64;
    let t = (rx * dbz - rz * dbx) / denom;
    let u = (rx * daz - rz * dax) / denom;
    if !(-0.05..=1.05).contains(&t) || !(-0.05..=1.05).contains(&u) {
        return None;
    }
    let tc = t.clamp(0.0, 1.0);
    let uc = u.clamp(0.0, 1.0);
    let ix = (a1.x as f64 + dax * tc).round() as i32;
    let iz = (a1.z as f64 + daz * tc).round() as i32;
    let y_a = (a1.y as f64 + (a2.y - a1.y) as f64 * tc).round() as i32;
    let y_b = (b1.y as f64 + (b2.y - b1.y) as f64 * uc).round() as i32;
    Some((ix, iz, y_a, y_b, tc, uc))
}

fn project_to_polyline(
    points: &[RoadPoint],
    qx: i32,
    qz: i32,
) -> Option<(i32, i32, i32, Option<(f64, f64)>)> {
    let mut best: Option<(f64, i32, i32, i32, Option<(f64, f64)>)> = None;
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = (b.x - a.x) as f64;
        let dz = (b.z - a.z) as f64;
        let len_sq = dx * dx + dz * dz;
        if len_sq <= f64::EPSILON {
            continue;
        }
        let t = (((qx - a.x) as f64 * dx + (qz - a.z) as f64 * dz) / len_sq).clamp(0.0, 1.0);
        let px = a.x as f64 + dx * t;
        let pz = a.z as f64 + dz * t;
        let d_sq = (qx as f64 - px).powi(2) + (qz as f64 - pz).powi(2);
        let py = (a.y as f64 + (b.y - a.y) as f64 * t).round() as i32;
        if best.is_none_or(|(best_d, ..)| d_sq < best_d) {
            best = Some((
                d_sq,
                px.round() as i32,
                pz.round() as i32,
                py,
                unit_vec(dx, dz),
            ));
        }
    }
    best.map(|(_, px, pz, py, tangent)| (px, pz, py, tangent))
}

fn nearest_polyline_index(points: &[RoadPoint], qx: i32, qz: i32) -> usize {
    let mut best_idx = 0usize;
    let mut best_d = u64::MAX;
    for (idx, p) in points.iter().enumerate() {
        let dx = (p.x - qx) as i64;
        let dz = (p.z - qz) as i64;
        let d = (dx * dx + dz * dz) as u64;
        if d < best_d {
            best_d = d;
            best_idx = idx;
        }
    }
    best_idx
}

fn nearest_polyline_y(points: &[RoadPoint], qx: i32, qz: i32) -> i32 {
    points[nearest_polyline_index(points, qx, qz)].y
}

fn is_near_endpoint(points: &[RoadPoint], x: i32, z: i32, tolerance: f64) -> bool {
    let Some(first) = points.first() else {
        return false;
    };
    let Some(last) = points.last() else {
        return false;
    };
    let d_first = (((x - first.x) as f64).powi(2) + ((z - first.z) as f64).powi(2)).sqrt();
    let d_last = (((x - last.x) as f64).powi(2) + ((z - last.z) as f64).powi(2)).sqrt();
    d_first <= tolerance || d_last <= tolerance
}

fn unit_vec(dx: f64, dz: f64) -> Option<(f64, f64)> {
    let len = (dx * dx + dz * dz).sqrt();
    (len > 1e-6).then_some((dx / len, dz / len))
}

fn windowed_arm_dir(points: &[RoadPoint], anchor_idx: usize, forward: bool) -> Option<(f64, f64)> {
    let anchor = points[anchor_idx];
    let mut chosen = anchor;
    if forward {
        for p in points.iter().skip(anchor_idx + 1) {
            chosen = *p;
            let dist =
                (((p.x - anchor.x) as f64).powi(2) + ((p.z - anchor.z) as f64).powi(2)).sqrt();
            if dist >= 3.0 {
                break;
            }
        }
    } else {
        for p in points[..anchor_idx].iter().rev() {
            chosen = *p;
            let dist =
                (((p.x - anchor.x) as f64).powi(2) + ((p.z - anchor.z) as f64).powi(2)).sqrt();
            if dist >= 3.0 {
                break;
            }
        }
    }
    unit_vec((chosen.x - anchor.x) as f64, (chosen.z - anchor.z) as f64)
}

fn arm_outward_from_end(points: &[RoadPoint], x: i32, z: i32) -> Option<(f64, f64)> {
    let first = points.first()?;
    let last = points.last()?;
    let d_first = (x - first.x).pow(2) + (z - first.z).pow(2);
    let d_last = (x - last.x).pow(2) + (z - last.z).pow(2);
    if d_first <= d_last {
        windowed_arm_dir(points, 0, true)
    } else {
        windowed_arm_dir(points, points.len() - 1, false)
    }
}

fn sample_arm_target_y(points: &[RoadPoint], anchor_idx: usize, forward: bool) -> i32 {
    let anchor = points[anchor_idx];
    let mut target = anchor.y;
    if forward {
        for p in points.iter().skip(anchor_idx + 1) {
            target = p.y;
            let dist =
                (((p.x - anchor.x) as f64).powi(2) + ((p.z - anchor.z) as f64).powi(2)).sqrt();
            if dist >= 3.0 {
                break;
            }
        }
    } else {
        for p in points[..anchor_idx].iter().rev() {
            target = p.y;
            let dist =
                (((p.x - anchor.x) as f64).powi(2) + ((p.z - anchor.z) as f64).powi(2)).sqrt();
            if dist >= 3.0 {
                break;
            }
        }
    }
    target
}

fn arms_for_segment_at(
    segment: &RoadSegment,
    points: &[RoadPoint],
    hx: i32,
    hz: i32,
    material: &str,
) -> Vec<HubArm> {
    let mut arms = Vec::new();
    let idx = nearest_polyline_index(points, hx, hz);
    let width = i32::from(segment.width).max(1);
    if idx > 0 {
        if let Some(dir) = windowed_arm_dir(points, idx, false) {
            arms.push(HubArm {
                dir,
                width,
                base_y: sample_arm_target_y(points, idx, false),
                material: material.to_string(),
                is_bridge: segment.is_bridge,
            });
        }
    }
    if idx + 1 < points.len() {
        if let Some(dir) = windowed_arm_dir(points, idx, true) {
            arms.push(HubArm {
                dir,
                width,
                base_y: sample_arm_target_y(points, idx, true),
                material: material.to_string(),
                is_bridge: segment.is_bridge,
            });
        }
    }
    arms
}

fn classify_branch_angle(main_dir: (f64, f64), branch_dir: (f64, f64)) -> HubKind {
    let cos_abs = (main_dir.0 * branch_dir.0 + main_dir.1 * branch_dir.1)
        .abs()
        .clamp(0.0, 1.0);
    let angle_deg = cos_abs.acos().to_degrees();
    if angle_deg >= 65.0 {
        HubKind::TJunction
    } else if angle_deg >= 15.0 {
        HubKind::YJunction
    } else {
        HubKind::Merge
    }
}

fn merge_hubs(mut raw_hubs: Vec<RawHub>, max_hubs: usize) -> Vec<MergedHub> {
    raw_hubs.sort_by_key(|hub| (hub.z, hub.x, std::cmp::Reverse(hub.kind)));
    let mut clusters: Vec<RawHub> = Vec::new();

    for incoming in raw_hubs {
        let incoming_r = incoming.radius_hint();
        let target_idx = clusters.iter().position(|existing| {
            let merge_r = existing.radius_hint().max(incoming_r).max(1.5);
            let dist = (((existing.x - incoming.x) as f64).powi(2)
                + ((existing.z - incoming.z) as f64).powi(2))
                .sqrt();
            dist <= merge_r
        });

        if let Some(idx) = target_idx {
            let existing = &mut clusters[idx];
            let w_existing = existing.segment_indices.len().max(1) as f64;
            let w_incoming = incoming.segment_indices.len().max(1) as f64;
            if incoming.kind > existing.kind {
                existing.x = ((existing.x as f64 * w_existing + incoming.x as f64 * w_incoming)
                    / (w_existing + w_incoming))
                    .round() as i32;
                existing.z = ((existing.z as f64 * w_existing + incoming.z as f64 * w_incoming)
                    / (w_existing + w_incoming))
                    .round() as i32;
                existing.kind = incoming.kind;
                existing.branch_dir = incoming.branch_dir;
            } else if incoming.kind == existing.kind
                && matches!(existing.kind, HubKind::TJunction | HubKind::YJunction)
            {
                if let (Some(a), Some(b)) = (existing.branch_dir, incoming.branch_dir) {
                    if a.0 * b.0 + a.1 * b.1 < -0.5 {
                        existing.kind = HubKind::Crossroad;
                        existing.branch_dir = None;
                    }
                }
            }
            existing.segment_indices.extend(incoming.segment_indices);
            existing.max_width = existing.max_width.max(incoming.max_width);
            existing.base_y_sum += incoming.base_y_sum;
            existing.base_y_count += incoming.base_y_count;
            existing.bridge_y_sum += incoming.bridge_y_sum;
            existing.bridge_y_count += incoming.bridge_y_count;
            for (mat, count) in incoming.materials {
                *existing.materials.entry(mat).or_insert(0) += count;
            }
            for arm in incoming.arms {
                let duplicate = existing.arms.iter().any(|known| {
                    known.is_bridge == arm.is_bridge
                        && (known.dir.0 * arm.dir.0 + known.dir.1 * arm.dir.1) > 0.92
                });
                if !duplicate {
                    existing.arms.push(arm);
                }
            }
            if existing.segment_indices.len() >= 3
                && existing.arms.len() >= 4
                && existing.kind != HubKind::Crossroad
            {
                existing.kind = HubKind::Crossroad;
                existing.branch_dir = None;
            }
        } else {
            clusters.push(incoming);
        }
    }

    clusters.sort_by_key(|hub| (hub.z, hub.x));
    clusters.truncate(max_hubs);
    clusters
        .into_iter()
        .map(|hub| {
            let base_y = if hub.bridge_y_count > 0 {
                (hub.bridge_y_sum as f64 / hub.bridge_y_count as f64).round() as i32
            } else if hub.base_y_count > 0 {
                (hub.base_y_sum as f64 / hub.base_y_count as f64).round() as i32
            } else {
                0
            };
            let material = hub
                .materials
                .into_iter()
                .max_by(|(name_a, count_a), (name_b, count_b)| {
                    count_a.cmp(count_b).then_with(|| name_b.cmp(name_a))
                })
                .map(|(name, _)| name)
                .unwrap_or_else(|| "minecraft:cobblestone".to_string());
            MergedHub {
                x: hub.x,
                z: hub.z,
                kind: hub.kind,
                segment_indices: hub.segment_indices,
                branch_dir: hub.branch_dir,
                arms: hub.arms,
                base_y,
                width: hub.max_width.max(1),
                material,
            }
        })
        .collect()
}

fn rasterize_disk_2d(cx: f64, cz: f64, radius: f64, mut f: impl FnMut(i32, i32)) {
    let reach = radius.ceil() as i32;
    let r_sq = radius * radius + 1e-6;
    let min_x = cx.floor() as i32 - reach;
    let max_x = cx.ceil() as i32 + reach;
    let min_z = cz.floor() as i32 - reach;
    let max_z = cz.ceil() as i32 + reach;
    for z in min_z..=max_z {
        for x in min_x..=max_x {
            let dx = x as f64 - cx;
            let dz = z as f64 - cz;
            if dx * dx + dz * dz <= r_sq {
                f(x, z);
            }
        }
    }
}

fn rasterize_capsule_2d(
    ax: f64,
    az: f64,
    bx: f64,
    bz: f64,
    radius: f64,
    mut f: impl FnMut(i32, i32),
) {
    let dx = bx - ax;
    let dz = bz - az;
    let len = (dx * dx + dz * dz).sqrt();
    let steps = (len * 2.0).ceil().max(1.0) as usize;
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        rasterize_disk_2d(ax + dx * t, az + dz * t, radius, |x, z| f(x, z));
    }
}

fn deterministic_blend_01(x: i32, z: i32) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (z as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    (h as f64) / (u64::MAX as f64)
}

fn blend_road_material(hub_mat: &str, arm_mat: &str, t: f64, x: i32, z: i32) -> String {
    if hub_mat == arm_mat || t <= 0.35 {
        return hub_mat.to_string();
    }
    if t >= 0.75 {
        return arm_mat.to_string();
    }
    let ratio = (t - 0.35) / 0.40;
    if deterministic_blend_01(x, z) < ratio {
        arm_mat.to_string()
    } else {
        hub_mat.to_string()
    }
}

fn insert_placed_cell(
    cells: &mut BTreeMap<(i32, i32), PlacedCell>,
    grid: &VoxelGrid,
    x: i32,
    z: i32,
    candidate: PlacedCell,
) {
    cells
        .entry((x, z))
        .and_modify(|existing| {
            if candidate.is_core && !existing.is_core {
                *existing = candidate.clone();
                return;
            }
            if existing.is_core && !candidate.is_core {
                return;
            }
            if let Some(ground_y) = grid.height_at_opt(x, z) {
                let existing_dist = (existing.base_y as i64 - ground_y as i64).unsigned_abs();
                let cand_dist = (candidate.base_y as i64 - ground_y as i64).unsigned_abs();
                if cand_dist < existing_dist
                    || (cand_dist == existing_dist && candidate.base_y < existing.base_y)
                {
                    *existing = candidate.clone();
                }
            } else if candidate.base_y < existing.base_y {
                *existing = candidate.clone();
            }
        })
        .or_insert(candidate);
}

fn can_edit_road_column(
    grid: &VoxelGrid,
    x: i32,
    z: i32,
    protected_bridge_cells: &BTreeSet<(i32, i32)>,
) -> bool {
    !protected_bridge_cells.contains(&(x, z))
        && grid.water_level_at(x, z).is_none()
        && !grid.is_building_col(x, z)
}

fn is_replaceable_for_geometry(block: &str, allow_planks: bool) -> bool {
    let base = base_block_id(block);
    if base == "minecraft:air"
        || is_clearable_road_vegetation(block)
        || is_natural_terrain_block(block)
    {
        return true;
    }
    if base.ends_with("_planks") {
        return allow_planks;
    }
    is_paved_road_block(block)
}

fn can_clear_headroom(grid: &VoxelGrid, x: i32, z: i32, road_y: i32, allow_planks: bool) -> bool {
    for offset in 1..=3 {
        let y = road_y.saturating_add(offset);
        if grid.is_reserved(x, y, z) || grid.is_stairwell(x, y, z) {
            return false;
        }
        let block = grid.get(x, y, z);
        if base_block_id(block) == "minecraft:air" || is_clearable_road_vegetation(block) {
            continue;
        }
        if offset == 1 && is_replaceable_for_geometry(block, allow_planks) {
            let above = grid.get(x, y.saturating_add(1), z);
            if base_block_id(above) == "minecraft:air" || is_clearable_road_vegetation(above) {
                continue;
            }
        }
        return false;
    }
    true
}

fn ensure_junction_support(grid: &mut VoxelGrid, x: i32, z: i32, base_y: i32, max_depth: i32) {
    let (grid_min_y, _) = grid.y_bounds();
    let limit = base_y.saturating_sub(max_depth.max(0)).max(grid_min_y);
    for y in (limit..=base_y).rev() {
        if !grid.is_air(x, y, z) && !is_clearable_road_vegetation(grid.get(x, y, z)) {
            break;
        }
        grid.set(x, y, z, "minecraft:dirt");
    }
}

fn apply_placed_cell(
    grid: &mut VoxelGrid,
    x: i32,
    z: i32,
    cell: &PlacedCell,
    protected_bridge_cells: &BTreeSet<(i32, i32)>,
    max_grade_delta: i32,
) -> bool {
    if !can_edit_road_column(grid, x, z, protected_bridge_cells) {
        return false;
    }
    let Some(ground_y) = grid.height_at_opt(x, z) else {
        return false;
    };
    let delta = cell.base_y as i64 - ground_y as i64;
    if delta.abs() > max_grade_delta as i64 {
        return false;
    }

    let road_y = cell.base_y.saturating_add(1);
    if grid.is_reserved(x, road_y, z) || grid.is_stairwell(x, road_y, z) {
        return false;
    }
    if !is_replaceable_for_geometry(grid.get(x, road_y, z), cell.allow_planks) {
        return false;
    }
    if !can_clear_headroom(grid, x, z, road_y, cell.allow_planks) {
        return false;
    }

    if ground_y < cell.base_y {
        for y in ground_y.saturating_add(1)..=cell.base_y {
            if !is_replaceable_for_geometry(grid.get(x, y, z), cell.allow_planks) {
                return false;
            }
        }
        for y in ground_y.saturating_add(1)..=cell.base_y {
            grid.set(x, y, z, "minecraft:dirt");
        }
    } else if ground_y > cell.base_y {
        for y in cell.base_y.saturating_add(1)..=ground_y {
            if !is_replaceable_for_geometry(grid.get(x, y, z), cell.allow_planks) {
                return false;
            }
        }
        for y in cell.base_y.saturating_add(1)..=ground_y {
            grid.clear(x, y, z);
        }
    }

    ensure_junction_support(grid, x, z, cell.base_y, 4);
    for offset in 1..=3 {
        grid.clear(x, road_y.saturating_add(offset), z);
    }
    grid.set(x, road_y, z, &cell.material);
    true
}

fn place_ramp_stairs(
    grid: &mut VoxelGrid,
    committed: &BTreeMap<(i32, i32), PlacedCell>,
    protected_bridge_cells: &BTreeSet<(i32, i32)>,
) {
    let mut updates: Vec<(i32, i32, i32, String)> = Vec::new();

    for (&(x, z), cell) in committed {
        if cell.is_core {
            continue;
        }
        let mut higher_dirs = Vec::new();
        for dir in Facing::ALL {
            let (dx, dz) = dir.normal();
            let nx = x.saturating_add(dx);
            let nz = z.saturating_add(dz);
            let neighbor_base_y = if let Some(neighbor) = committed.get(&(nx, nz)) {
                Some(neighbor.base_y)
            } else if can_edit_road_column(grid, nx, nz, protected_bridge_cells) {
                let candidate_road_y = cell.base_y.saturating_add(2);
                let above_y = candidate_road_y.saturating_add(1);
                if is_paved_road_block(grid.get(nx, candidate_road_y, nz))
                    && (grid.is_air(nx, above_y, nz)
                    || is_clearable_road_vegetation(grid.get(nx, above_y, nz)))
                {
                    Some(cell.base_y.saturating_add(1))
                } else {
                    None
                }
            } else {
                None
            };
            if neighbor_base_y == Some(cell.base_y.saturating_add(1)) {
                higher_dirs.push(dir);
            }
        }
        if higher_dirs.len() == 1 {
            if let Some(stair) = solid_to_stair(&cell.material) {
                let oriented = orient_stair(&stair, higher_dirs[0], false);
                updates.push((x, cell.base_y.saturating_add(1), z, oriented));
            }
        }
    }

    for (x, y, z, state) in updates {
        grid.set(x, y, z, &state);
    }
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

fn route_bounds(points: &[RoadPoint], width: i32) -> Bounds {
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    for point in points {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y.saturating_add(1));
        max_y = max_y.max(point.y.saturating_add(1));
        min_z = min_z.min(point.z);
        max_z = max_z.max(point.z);
    }
    let padding = (width.max(1) + 1) / 2;
    Bounds::new(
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
    )
}

fn project_to_segment_interior(
    points: &[RoadPoint],
    query: (i32, i32),
    endpoint_clearance: f64,
) -> Option<Projection> {
    if points.len() < 2 {
        return None;
    }
    let lengths: Vec<f64> = points
        .windows(2)
        .map(|pair| {
            let dx = pair[1].x as f64 - pair[0].x as f64;
            let dz = pair[1].z as f64 - pair[0].z as f64;
            (dx * dx + dz * dz).sqrt()
        })
        .collect();
    let total: f64 = lengths.iter().sum();
    if total < endpoint_clearance * 2.0 + 0.01 {
        return None;
    }

    let mut traversed = 0.0;
    let mut best: Option<Projection> = None;
    for (index, pair) in points.windows(2).enumerate() {
        let a = pair[0];
        let b = pair[1];
        let dx = b.x as f64 - a.x as f64;
        let dz = b.z as f64 - a.z as f64;
        let length = lengths[index];
        if length <= f64::EPSILON {
            continue;
        }
        let length_sq = dx * dx + dz * dz;
        let t = (((query.0 as f64 - a.x as f64) * dx + (query.1 as f64 - a.z as f64) * dz)
            / length_sq)
            .clamp(0.0, 1.0);
        let along = traversed + t * length;
        if along < endpoint_clearance || total - along < endpoint_clearance {
            traversed += length;
            continue;
        }
        let projected_x = (a.x as f64 + dx * t).round() as i32;
        let projected_z = (a.z as f64 + dz * t).round() as i32;
        let projected_y = (a.y as f64 + (b.y as f64 - a.y as f64) * t).round() as i32;
        let qdx = query.0 as i64 - projected_x as i64;
        let qdz = query.1 as i64 - projected_z as i64;
        let distance_sq =
            (qdx as i128 * qdx as i128 + qdz as i128 * qdz as i128).min(u64::MAX as i128) as u64;
        let candidate = Projection {
            point: RoadPoint {
                x: projected_x,
                y: projected_y,
                z: projected_z,
            },
            distance_sq,
            along,
            total,
            tangent: (dx.signum() as i32, dz.signum() as i32),
        };
        let replace = match best {
            None => true,
            Some(current) => {
                candidate.distance_sq < current.distance_sq
                    || (candidate.distance_sq == current.distance_sq
                    && candidate.along < current.along)
            }
        };
        if replace {
            best = Some(candidate);
        }
        traversed += length;
    }
    best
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

fn direction_facing(direction: (i32, i32)) -> Facing {
    if direction.0.abs() >= direction.1.abs() {
        if direction.0 >= 0 {
            Facing::East
        } else {
            Facing::West
        }
    } else if direction.1 >= 0 {
        Facing::South
    } else {
        Facing::North
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RoadJunctionConfig, RoadPoint, RoadSegment, connect_entrances_to_route_interiors,
        project_to_segment_interior,
    };
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Facing, Region, VoxelGrid};

    fn flat_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -8..=24 {
            for x in -12..=12 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        grid
    }

    #[test]
    fn projection_selects_an_interior_point_not_an_endpoint() {
        let points = vec![
            RoadPoint { x: 0, y: 0, z: 10 },
            RoadPoint { x: 10, y: 0, z: 10 },
        ];
        let projection = project_to_segment_interior(&points, (5, 2), 2.0).unwrap();
        assert_eq!((projection.point.x, projection.point.z), (5, 10));
        assert!(projection.along >= 2.0);
        assert!(projection.total - projection.along >= 2.0);
    }

    #[test]
    fn projection_interpolates_height_on_a_sloped_centerline() {
        let points = vec![
            RoadPoint { x: 0, y: 0, z: 10 },
            RoadPoint { x: 10, y: 4, z: 10 },
        ];
        let projection = project_to_segment_interior(&points, (5, 9), 1.0).unwrap();
        assert_eq!(projection.point.x, 5);
        assert_eq!(projection.point.y, 2);
    }

    #[test]
    fn very_short_segments_do_not_create_midpoint_junctions() {
        let points = vec![
            RoadPoint { x: 0, y: 0, z: 0 },
            RoadPoint { x: 3, y: 0, z: 0 },
        ];
        assert!(project_to_segment_interior(&points, (1, 2), 2.0).is_none());
    }

    #[test]
    fn physically_connects_entrance_to_the_middle_of_a_road() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((3, 0, -2), (7, 4, 0)));
        for x in -8..=8 {
            grid.set(x, 1, 12, "minecraft:cobblestone");
        }
        let mut spatial = SpatialMemory::new();
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((3, 0, -2), (7, 4, 0)),
                None,
                ["building"],
            )
            .unwrap();
        let road = spatial
            .register(
                "main_road",
                "road",
                Bounds::new((-8, 0, 12), (8, 2, 12)),
                None,
                ["route"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        let entrance = graph
            .add_port(
                house,
                "front_door",
                (5, 1, 0),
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
                (-8, 1, 12),
                Some(Facing::East),
                "road",
                3,
                ["route"],
            )
            .unwrap();
        graph
            .add_port(
                road,
                "end",
                (8, 1, 12),
                Some(Facing::West),
                "road",
                3,
                ["route"],
            )
            .unwrap();
        let segment = RoadSegment::new(
            road,
            (-8..=8).map(|x| RoadPoint { x, y: 0, z: 12 }).collect(),
            3,
        )
            .unwrap();
        let mut segments = vec![segment];

        let report = connect_entrances_to_route_interiors(
            &mut grid,
            &mut spatial,
            &mut graph,
            &mut segments,
            RoadJunctionConfig::default(),
        )
            .unwrap();
        assert_eq!(report.junctions_built, 1);
        assert_eq!(report.unreachable_entrances, 0);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(graph.connection_count(), 2);
        assert!(graph.ports_for_object(road).len() >= 3);
        assert!(graph.validate_index());
        assert!(spatial.find_by_tag("junction_spur").count() == 1);

        let second = connect_entrances_to_route_interiors(
            &mut grid,
            &mut spatial,
            &mut graph,
            &mut segments,
            RoadJunctionConfig::default(),
        )
            .unwrap();
        assert_eq!(second.junctions_built, 0);
        assert_eq!(second.entrances_considered, 0);
    }
}

#[cfg(test)]
mod bridge_junction_tests {
    use super::{RoadJunctionConfig, RoadPoint, RoadSegment, connect_entrances_to_route_interiors};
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
        let mut segments = Vec::new();
        let report = connect_entrances_to_route_interiors(
            &mut grid,
            &mut spatial,
            &mut graph,
            &mut segments,
            RoadJunctionConfig::default(),
        )
            .unwrap();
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
        let house = spatial
            .register(
                "house",
                "building",
                Bounds::new((3, 0, -2), (7, 4, 0)),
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
                (5, 1, 0),
                Some(Facing::South),
                "entrance",
                2,
                ["access"],
            )
            .unwrap();
        graph
            .add_port(
                bridge,
                "start",
                (-8, 1, 12),
                Some(Facing::East),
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
        let segment = RoadSegment::new_bridge(
            bridge,
            (-8..=8).map(|x| RoadPoint { x, y: 0, z: 12 }).collect(),
            3,
        )
            .unwrap();
        let mut segments = vec![segment];

        let report = connect_entrances_to_route_interiors(
            &mut grid,
            &mut spatial,
            &mut graph,
            &mut segments,
            RoadJunctionConfig::default(),
        )
            .unwrap();
        assert_eq!(report.junctions_built, 1);
        assert_eq!(graph.connections_for_port(entrance).len(), 1);
        assert_eq!(grid.get(5, 1, 12), "minecraft:spruce_planks");
        assert!(graph.validate_index());
    }
}

#[cfg(test)]
mod road_geometry_tests {
    use super::{RoadGeometryConfig, RoadPoint, RoadSegment, build_road_geometry};
    use crate::core::connection::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};
    use crate::core::voxel::{Region, VoxelGrid};

    fn flat_grid() -> VoxelGrid {
        let mut grid = VoxelGrid::new();
        for z in -14..=14 {
            for x in -14..=14 {
                grid.set(x, 0, z, "minecraft:grass_block");
            }
        }
        grid
    }

    fn register_road(spatial: &mut SpatialMemory, name: &str) -> crate::core::spatial::ObjectId {
        spatial
            .register(name, "road", Bounds::new((0, 0, 0), (0, 0, 0)), None, ["route"])
            .unwrap()
    }

    fn paint_strip_x(grid: &mut VoxelGrid, x0: i32, x1: i32, z: i32, y: i32, w: i32, block: &str) {
        let start = -((w - 1) / 2);
        for x in x0..=x1 {
            for lane in 0..w {
                grid.set(x, y, z + start + lane, block);
            }
        }
    }

    fn paint_strip_z(grid: &mut VoxelGrid, z0: i32, z1: i32, x: i32, y: i32, w: i32, block: &str) {
        let start = -((w - 1) / 2);
        for z in z0..=z1 {
            for lane in 0..w {
                grid.set(x + start + lane, y, z, block);
            }
        }
    }

    #[test]
    fn connects_two_roads_smoothly_without_gaps() {
        let mut grid = flat_grid();
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        paint_strip_x(&mut grid, -8, -1, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_x(&mut grid, 1, 8, 0, 1, 3, "minecraft:cobblestone");
        let a = register_road(&mut spatial, "road_a");
        let b = register_road(&mut spatial, "road_b");
        let segments = vec![
            RoadSegment::new(a, (-8..=-1).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(b, (1..=8).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3).unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert_eq!(report.merges_built, 1);
        assert_eq!(grid.get(0, 1, 0), "minecraft:cobblestone");
        assert_eq!(grid.get(0, 1, -1), "minecraft:cobblestone");
        assert_eq!(grid.get(0, 1, 1), "minecraft:cobblestone");
    }

    #[test]
    fn builds_flared_t_junction_without_back_side_bulge() {
        let mut grid = flat_grid();
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        paint_strip_x(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_z(&mut grid, 0, 10, 0, 1, 3, "minecraft:cobblestone");
        let main = register_road(&mut spatial, "main");
        let branch = register_road(&mut spatial, "branch");
        let segments = vec![
            RoadSegment::new(main, (-10..=10).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(branch, (0..=10).map(|z| RoadPoint { x: 0, y: 0, z }).collect(), 3)
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert_eq!(report.t_junctions_built, 1);
        assert_eq!(grid.get(-2, 1, 2), "minecraft:cobblestone");
        assert_eq!(grid.get(2, 1, 2), "minecraft:cobblestone");
        assert!(grid.is_air(0, 1, -2));
    }

    #[test]
    fn builds_unified_crossroad_for_multiple_intersecting_roads() {
        let mut grid = flat_grid();
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        paint_strip_x(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_z(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");
        let ew = register_road(&mut spatial, "ew");
        let ns = register_road(&mut spatial, "ns");
        let diag = register_road(&mut spatial, "diag");
        let segments = vec![
            RoadSegment::new(ew, (-10..=10).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(ns, (-10..=10).map(|z| RoadPoint { x: 0, y: 0, z }).collect(), 3)
                .unwrap(),
            RoadSegment::new(
                diag,
                (-8..=8).map(|i| RoadPoint { x: i, y: 0, z: i }).collect(),
                3,
            )
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert_eq!(report.crossroads_built, 1);
        assert_eq!(grid.get(-2, 1, -2), "minecraft:cobblestone");
        assert_eq!(grid.get(2, 1, -2), "minecraft:cobblestone");
        assert_eq!(grid.get(-2, 1, 2), "minecraft:cobblestone");
        assert_eq!(grid.get(2, 1, 2), "minecraft:cobblestone");
        assert_eq!(spatial.find_by_tag("road_intersection").count(), 1);
    }

    #[test]
    fn builds_y_junction_filling_oblique_wedge() {
        let mut grid = flat_grid();
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        paint_strip_x(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");
        let main = register_road(&mut spatial, "main");
        let branch = register_road(&mut spatial, "branch");
        let segments = vec![
            RoadSegment::new(main, (-10..=10).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(
                branch,
                (0..=9).map(|i| RoadPoint { x: i, y: 0, z: i }).collect(),
                3,
            )
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert_eq!(report.y_junctions_built, 1);
        assert_eq!(grid.get(2, 1, 1), "minecraft:cobblestone");
        assert_eq!(grid.get(2, 1, 2), "minecraft:cobblestone");
    }

    #[test]
    fn tapers_width_smoothly_between_different_width_roads() {
        let mut grid = flat_grid();
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        paint_strip_x(&mut grid, -8, 0, 0, 1, 5, "minecraft:cobblestone");
        paint_strip_x(&mut grid, 0, 8, 0, 1, 2, "minecraft:cobblestone");
        let wide = register_road(&mut spatial, "wide");
        let narrow = register_road(&mut spatial, "narrow");
        let segments = vec![
            RoadSegment::new(wide, (-8..=0).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 5)
                .unwrap(),
            RoadSegment::new(narrow, (0..=8).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 2)
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert!(report.width_transitions_built >= 1);
        assert_eq!(grid.get(1, 1, -1), "minecraft:cobblestone");
        assert_eq!(grid.get(1, 1, 0), "minecraft:cobblestone");
        assert_eq!(grid.get(1, 1, 1), "minecraft:cobblestone");
    }

    #[test]
    fn smooths_height_transition_between_roads_and_places_stairs() {
        let mut grid = flat_grid();
        for z in -14..=14 {
            for x in 0..=14 {
                grid.set(x, 1, z, "minecraft:grass_block");
                grid.set(x, 2, z, "minecraft:grass_block");
            }
        }
        paint_strip_x(&mut grid, -8, -1, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_x(&mut grid, 0, 8, 0, 3, 3, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let low = register_road(&mut spatial, "low");
        let high = register_road(&mut spatial, "high");
        let segments = vec![
            RoadSegment::new(low, (-8..=0).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(high, (0..=8).map(|x| RoadPoint { x, y: 2, z: 0 }).collect(), 3)
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert!(report.height_transitions_built >= 1);
        assert_eq!(grid.get(0, 2, 0), "minecraft:cobblestone");
        assert!(grid.get(-3, 1, 0).starts_with("minecraft:cobblestone_stairs"));
        assert!(grid.get(1, 2, 0).starts_with("minecraft:cobblestone_stairs"));
    }

    #[test]
    fn preserves_bridge_deck_and_ramps_approaching_road() {
        let mut grid = flat_grid();
        for z in -14..=14 {
            for x in 1..=10 {
                grid.set(x, 0, z, "minecraft:water");
                if (-1..=1).contains(&z) {
                    grid.set(x, 2, z, "minecraft:spruce_planks");
                }
            }
        }
        paint_strip_x(&mut grid, -8, 0, 0, 1, 3, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let road = register_road(&mut spatial, "road");
        let bridge = spatial
            .register("bridge", "bridge", Bounds::new((1, 0, -1), (10, 2, 1)), None, ["bridge"])
            .unwrap();
        let segments = vec![
            RoadSegment::new(road, (-8..=0).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new_bridge(bridge, (1..=10).map(|x| RoadPoint { x, y: 1, z: 0 }).collect(), 3)
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert!(report.bridge_cells_preserved > 0);
        for x in 1..=10 {
            for z in -1..=1 {
                assert_eq!(grid.get(x, 2, z), "minecraft:spruce_planks");
            }
        }
    }

    #[test]
    fn avoids_buildings_and_keeps_connected_coverage_deterministic() {
        let mut grid = flat_grid();
        grid.mark_building(Region::from_corners((2, 0, 2), (4, 4, 4)));
        paint_strip_x(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_z(&mut grid, -10, 10, 0, 1, 3, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let ew = register_road(&mut spatial, "ew");
        let ns = register_road(&mut spatial, "ns");
        let segments = vec![
            RoadSegment::new(ew, (-10..=10).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(ns, (-10..=10).map(|z| RoadPoint { x: 0, y: 0, z }).collect(), 3)
                .unwrap(),
        ];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert_eq!(report.crossroads_built, 1);
        assert!(grid.is_air(2, 1, 2));
        assert_eq!(grid.get(-2, 1, -2), "minecraft:cobblestone");
    }

    #[test]
    fn unifies_materials_at_junction_core() {
        let mut grid = flat_grid();
        paint_strip_x(&mut grid, -10, 10, 0, 1, 5, "minecraft:stone_bricks");
        paint_strip_z(&mut grid, 0, 10, 0, 1, 3, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let main = register_road(&mut spatial, "main");
        let branch = register_road(&mut spatial, "branch");
        let segments = vec![
            RoadSegment::new(main, (-10..=10).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 5)
                .unwrap(),
            RoadSegment::new(branch, (0..=10).map(|z| RoadPoint { x: 0, y: 0, z }).collect(), 3)
                .unwrap(),
        ];

        build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
            .unwrap();
        assert_eq!(grid.get(0, 1, 0), "minecraft:stone_bricks");
        assert_eq!(grid.get(0, 1, 1), "minecraft:stone_bricks");
    }

    #[test]
    fn smooths_sharp_turn_corner_on_wide_road() {
        let mut grid = flat_grid();
        paint_strip_x(&mut grid, -8, 0, 0, 1, 5, "minecraft:cobblestone");
        paint_strip_z(&mut grid, 0, 8, 0, 1, 5, "minecraft:cobblestone");

        let mut points: Vec<RoadPoint> = (-8..=0).map(|x| RoadPoint { x, y: 0, z: 0 }).collect();
        points.extend((1..=8).map(|z| RoadPoint { x: 0, y: 0, z }));
        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let turning = register_road(&mut spatial, "turning");
        let segments = vec![RoadSegment::new(turning, points, 5).unwrap()];

        let report =
            build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
                .unwrap();
        assert!(report.turns_smoothed >= 1);
        assert_eq!(grid.get(2, 1, -1), "minecraft:cobblestone");
    }

    #[test]
    fn junction_fills_shallow_void_beneath_raised_pad() {
        let mut grid = VoxelGrid::new();
        for z in -10..=10 {
            for x in -10..=10 {
                let y = if x == 0 && z == 0 { -2 } else { 0 };
                grid.set(x, y, z, "minecraft:grass_block");
            }
        }
        paint_strip_x(&mut grid, -8, -1, 0, 1, 3, "minecraft:cobblestone");
        paint_strip_x(&mut grid, 1, 8, 0, 1, 3, "minecraft:cobblestone");

        let mut spatial = SpatialMemory::new();
        let graph = ConnectionGraph::new();
        let a = register_road(&mut spatial, "road_a");
        let b = register_road(&mut spatial, "road_b");
        let segments = vec![
            RoadSegment::new(a, (-8..=-1).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3)
                .unwrap(),
            RoadSegment::new(b, (1..=8).map(|x| RoadPoint { x, y: 0, z: 0 }).collect(), 3).unwrap(),
        ];

        build_road_geometry(&mut grid, &mut spatial, &graph, &segments, RoadGeometryConfig::default())
            .unwrap();
        assert_eq!(grid.get(0, 1, 0), "minecraft:cobblestone");
        assert!(!grid.is_air(0, 0, 0));
        assert!(!grid.is_air(0, -1, 0));
    }
}