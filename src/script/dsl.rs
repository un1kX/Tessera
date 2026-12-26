#![allow(unused_braces)]

use std::cell::RefCell;
use std::sync::mpsc::Sender;

use starlark::any::ProvidesStaticType;
use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::float::StarlarkFloat;
use starlark::values::none::{NoneOr, NoneType};
use starlark::values::structs::AllocStruct;
use starlark::values::{Heap, Value, ValueLike};

use crate::core::connection::ConnectionGraph;
use crate::core::connection_planner::auto_connect_compatible_ports;
use crate::core::noise::{fbm2, hash2_f64};
use crate::core::palette::Palette;
use crate::core::postprocess;
use crate::core::primitives;
use crate::core::road_junction::{
    RoadGeometryConfig, RoadJunctionConfig, RoadPoint, RoadSegment, build_road_geometry,
    connect_entrances_to_route_interiors,
};
use crate::core::road_network::{RoadNetworkConfig, connect_unconnected_entrances_recording};
use crate::core::road_planner::RoadRoute;
use crate::core::spatial::{Bounds, ObjectId, SpatialMemory};
use crate::core::validation;
use crate::core::voxel::{Axis, Facing, Region, VoxelGrid, base_block_id};
use crate::world::{architecture, landscape};

struct BuildState {
    grid: VoxelGrid,
    palettes: Vec<Palette>,
    logs: Vec<String>,
    spatial: SpatialMemory,
    connection_graph: ConnectionGraph,
    road_segments: Vec<RoadSegment>,
}

impl BuildState {
    fn new() -> Self {
        Self {
            grid: VoxelGrid::new(),
            palettes: Vec::new(),
            logs: Vec::new(),
            spatial: SpatialMemory::new(),
            connection_graph: ConnectionGraph::new(),
            road_segments: Vec::new(),
        }
    }

    fn register_palette(&mut self, pal: Palette) -> String {
        let idx = self.palettes.len();
        self.palettes.push(pal);
        format!("@pal:{idx}")
    }

    fn resolve_mat(&self, v: Value) -> starlark::Result<Palette> {
        if let Some(s) = v.unpack_str() {
            if let Some(raw) = s.strip_prefix("@pal:") {
                return raw
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| self.palettes.get(i))
                    .cloned()
                    .ok_or_else(|| dsl_err(format!("Unknown palette handle {s}")));
            }
            return Ok(Palette::single(s));
        }
        if DictRef::from_value(v).is_some() {
            let entries = unpack_weights(v)?;
            return Ok(Palette::Mix {
                entries,
                scale: 0.25,
                seed: 42,
            });
        }
        Err(dsl_err(format!(
            "Expected block string, palette handle, or block-weight dict, got {}",
            v.get_type()
        )))
    }

    fn remember_region(
        &mut self,
        kind: &str,
        region: Region,
        tags: &[&str],
    ) -> starlark::Result<ObjectId> {
        let bounds = Bounds::from_min_max(
            region.min_x,
            region.min_y,
            region.min_z,
            region.max_x,
            region.max_y,
            region.max_z,
        );
        self.remember_bounds(kind, bounds, tags)
    }

    fn remember_bounds(
        &mut self,
        kind: &str,
        bounds: Bounds,
        tags: &[&str],
    ) -> starlark::Result<ObjectId> {
        let name = format!(
            "{kind}#{}@{},{},{}",
            self.spatial.len() + 1,
            bounds.min_x,
            bounds.min_y,
            bounds.min_z
        );
        self.spatial
            .register(name, kind, bounds, None, tags.iter().copied())
            .map_err(|error| dsl_err(format!("Spatial registry error: {error}")))
    }

    fn remember_door(
        &mut self,
        kind: &str,
        x: i32,
        y: i32,
        z: i32,
        facing: Facing,
        width: u16,
    ) -> starlark::Result<()> {
        let span = i32::from(width.saturating_sub(1));
        let (rx, rz) = facing.opposite().rotate_right().normal();
        let (end_x, end_z) = (x.saturating_add(rx * span), z.saturating_add(rz * span));
        let bounds = Bounds::new((x, y, z), (end_x, y.saturating_add(1), end_z));
        let object_id = self.remember_bounds(kind, bounds, &["structure", "access", "door"])?;
        self.connection_graph
            .add_port(
                object_id,
                "entrance",
                (x, y, z),
                Some(facing),
                "entrance",
                width.max(1),
                ["access", "pedestrian"],
            )
            .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
        Ok(())
    }

    fn remember_room_door(
        &mut self,
        region: Region,
        facing: Facing,
        offset: i32,
        width: u16,
    ) -> starlark::Result<()> {
        let (x, z) = architecture::room_door_position(region, facing, offset, width == 2);
        let span = i32::from(width.saturating_sub(1));
        let (rx, rz) = facing.opposite().rotate_right().normal();
        let (end_x, end_z) = (x.saturating_add(rx * span), z.saturating_add(rz * span));
        let bounds = Bounds::new(
            (x, region.min_y.saturating_add(1), z),
            (end_x, region.min_y.saturating_add(2), end_z),
        );
        let object_id =
            self.remember_bounds("room_door", bounds, &["structure", "interior", "door"])?;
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

    fn route_facing(start: (i32, i32), end: (i32, i32)) -> Option<Facing> {
        let dx = end.0 as i64 - start.0 as i64;
        let dz = end.1 as i64 - start.1 as i64;
        if dx == 0 && dz == 0 {
            return None;
        }
        if dx.abs() >= dz.abs() {
            Some(if dx >= 0 { Facing::East } else { Facing::West })
        } else {
            Some(if dz >= 0 {
                Facing::South
            } else {
                Facing::North
            })
        }
    }

    fn add_route_ports(
        &mut self,
        object_id: ObjectId,
        start: (i32, i32),
        end: (i32, i32),
        start_y: Option<i32>,
        end_y: Option<i32>,
        width: u16,
        port_kind: &str,
    ) -> starlark::Result<()> {
        let start_height = start_y.unwrap_or_else(|| self.grid.height_at(start.0, start.1));
        let end_height = end_y.unwrap_or_else(|| self.grid.height_at(end.0, end.1));
        let start_facing = Self::route_facing(start, end);
        let end_facing = Self::route_facing(end, start);
        self.connection_graph
            .add_port(
                object_id,
                "start",
                (start.0, start_height, start.1),
                start_facing,
                port_kind,
                width.max(1),
                ["route", "endpoint"],
            )
            .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
        self.connection_graph
            .add_port(
                object_id,
                "end",
                (end.0, end_height, end.1),
                end_facing,
                port_kind,
                width.max(1),
                ["route", "endpoint"],
            )
            .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
        Ok(())
    }

    fn remember_planned_route(
        &mut self,
        kind: &str,
        route: &RoadRoute,
        width: i32,
    ) -> starlark::Result<Region> {
        let Some(first) = route.points.first().copied() else {
            return Err(dsl_err("Cannot register an empty planned road"));
        };
        let mut min_x = first.x;
        let mut max_x = first.x;
        let mut min_z = first.z;
        let mut max_z = first.z;
        let mut min_y = first.y.saturating_add(1);
        let mut max_y = min_y;
        for point in &route.points {
            min_x = min_x.min(point.x);
            max_x = max_x.max(point.x);
            min_z = min_z.min(point.z);
            max_z = max_z.max(point.z);
            min_y = min_y.min(point.y.saturating_add(1));
            max_y = max_y.max(point.y.saturating_add(1));
        }
        let padding = (width.max(1) + 1) / 2;
        let region = Region {
            min_x: min_x.saturating_sub(padding),
            max_x: max_x.saturating_add(padding),
            min_y: min_y.saturating_sub(1),
            max_y: max_y.saturating_add(1),
            min_z: min_z.saturating_sub(padding),
            max_z: max_z.saturating_add(padding),
        };
        let object_id =
            self.remember_region(kind, region, &["infrastructure", "route", "planned"])?;

        let retained_points: Vec<RoadPoint> = route
            .points
            .iter()
            .map(|point| RoadPoint {
                x: point.x,
                y: point.y,
                z: point.z,
            })
            .collect();
        if let Some(segment) = RoadSegment::new(
            object_id,
            retained_points,
            width.clamp(1, u16::MAX as i32) as u16,
        ) {
            self.road_segments.push(segment);
        }

        if let Some(last) = route.points.last().copied() {
            if route.points.len() >= 2 {
                self.add_route_ports(
                    object_id,
                    (first.x, first.z),
                    (last.x, last.z),
                    Some(first.y.saturating_add(1)),
                    Some(last.y.saturating_add(1)),
                    width.clamp(1, u16::MAX as i32) as u16,
                    "road",
                )?;
            }
        }
        Ok(region)
    }

    /// Registers semantic metadata and endpoint ports for terrain-embedded
    /// Catmull-Rom routes (`path`, `road`, `build_path`, legacy `build_road`).
    ///
    /// These routes are intentionally NOT pushed into `road_segments`: they are
    /// carved into the terrain at `y` along a smooth spline rather than paved on
    /// top at `y + 1`, so running `build_road_geometry` over their sparse control
    /// points would stamp floating cobblestone blobs off the spline.
    fn remember_route(
        &mut self,
        kind: &str,
        points: &[(i32, i32)],
        width: f64,
        fixed_y: Option<i32>,
    ) -> starlark::Result<()> {
        if points.len() < 2 {
            return Ok(());
        }
        let padding = (width.max(1.0) * 0.5).ceil().min(i32::MAX as f64) as i32;
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_z = i32::MAX;
        let mut max_z = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for &(x, z) in points {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
            let y = fixed_y.unwrap_or_else(|| self.grid.height_at(x, z));
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        let region = Region {
            min_x: min_x.saturating_sub(padding),
            max_x: max_x.saturating_add(padding),
            min_y: min_y.saturating_sub(1),
            max_y: max_y.saturating_add(1),
            min_z: min_z.saturating_sub(padding),
            max_z: max_z.saturating_add(padding),
        };
        let tags: &[&str] = if kind.eq_ignore_ascii_case("path") {
            &["infrastructure", "route", "path"]
        } else {
            &["infrastructure", "route", "road"]
        };
        let object_id = self.remember_region(kind, region, tags)?;
        let port_width = width.ceil().clamp(1.0, u16::MAX as f64) as u16;
        let start = points[0];
        let end = points[points.len() - 1];
        self.add_route_ports(object_id, start, end, fixed_y, fixed_y, port_width, "road")?;
        Ok(())
    }
}

#[derive(ProvidesStaticType)]
struct BuildCtx(RefCell<BuildState>);

pub struct CompileOutput {
    pub grid: VoxelGrid,
    pub logs: Vec<String>,
    pub validation_errors: Vec<String>,
}

fn has_road_block_at_base(grid: &VoxelGrid, point: RoadPoint) -> bool {
    let surface_y = point.y.saturating_add(1);
    let above_y = surface_y.saturating_add(1);
    primitives::is_paved_road_block(grid.get(point.x, surface_y, point.z))
        && (base_block_id(grid.get(point.x, above_y, point.z)) == "minecraft:air"
            || primitives::is_clearable_road_vegetation(grid.get(point.x, above_y, point.z)))
}

pub fn eval_script(
    code: &str,
    progress_sender: Option<&Sender<f32>>,
) -> Result<CompileOutput, String> {
    let send_progress = |p: f32| {
        if let Some(sender) = progress_sender {
            let _ = sender.send(p);
        }
    };

    send_progress(0.05);
    let ast = AstModule::parse("build.star", code.to_owned(), &Dialect::Extended)
        .map_err(|e| e.to_string())?;

    send_progress(0.10);
    let globals =
        GlobalsBuilder::extended_by(&[LibraryExtension::StructType, LibraryExtension::Print])
            .with(register_dsl)
            .build();

    let module = Module::new();
    let ctx = BuildCtx(RefCell::new(BuildState::new()));

    send_progress(0.15);
    let eval_result = {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&ctx);
        match eval.eval_module(ast, &globals) {
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    };

    if let Err(e) = eval_result {
        return Err(format!("Script execution error: {e}"));
    }

    send_progress(0.55);
    let mut state = ctx.0.into_inner();

    if state.grid.is_empty_or_trivial() {
        return Err("Generated schematic is empty. Check your script coordinates.".to_string());
    }

    postprocess::auto_connect(&mut state.grid);
    for segment in &mut state.road_segments {
        if segment.is_bridge {
            continue;
        }
        for point in &mut segment.points {
            if has_road_block_at_base(&state.grid, *point) {
                continue;
            }
            if let Some(surface_y) = primitives::road_surface_y(&state.grid, point.x, point.z) {
                point.y = surface_y;
            }
        }
        let first = segment.points.first().copied();
        let last = segment.points.last().copied();
        let start_port = state
            .connection_graph
            .ports_for_object(segment.object)
            .into_iter()
            .find(|port| port.name == "start")
            .map(|port| port.id);
        let end_port = state
            .connection_graph
            .ports_for_object(segment.object)
            .into_iter()
            .find(|port| port.name == "end")
            .map(|port| port.id);
        if let (Some(port_id), Some(point)) = (start_port, first) {
            state
                .connection_graph
                .set_port_position(port_id, (point.x, point.y.saturating_add(1), point.z))
                .map_err(|error| format!("Road endpoint height refresh failed: {error}"))?;
        }
        if let (Some(port_id), Some(point)) = (end_port, last) {
            state
                .connection_graph
                .set_port_position(port_id, (point.x, point.y.saturating_add(1), point.z))
                .map_err(|error| format!("Road endpoint height refresh failed: {error}"))?;
        }
    }

    let linked =
        crate::core::connection_planner::link_doorsteps(&state.grid, &mut state.connection_graph);
    if linked > 0 {
        state
            .logs
            .push(format!("Existing doorstep connections: {linked}"));
    }
    let junction_report = connect_entrances_to_route_interiors(
        &mut state.grid,
        &mut state.spatial,
        &mut state.connection_graph,
        &mut state.road_segments,
        RoadJunctionConfig {
            max_connection_distance: 24,
            max_vertical_distance: 2,
            ..RoadJunctionConfig::default()
        },
    )
    .map_err(|error| format!("Automatic road junction planning failed: {error}"))?;
    state.logs.push(format!(
        "Road junction: {} mid-road branches from {} entrances; {} unreachable; {} candidate segments tested",
        junction_report.junctions_built,
        junction_report.entrances_considered,
        junction_report.unreachable_entrances,
        junction_report.candidate_segments_tested,
    ));

    let road_network_report = connect_unconnected_entrances_recording(
        &mut state.grid,
        &mut state.spatial,
        &mut state.connection_graph,
        &mut state.road_segments,
        RoadNetworkConfig {
            max_connection_distance: 24,
            max_vertical_port_distance: 2,
            ..RoadNetworkConfig::default()
        },
    )
    .map_err(|error| format!("Automatic road network planning failed: {error}"))?;
    state.logs.push(format!(
        "Road network: {} connectors built from {} unconnected entrances; {} unreachable; {} route candidates tested",
        road_network_report.connectors_built,
        road_network_report.entrances_considered,
        road_network_report.unreachable_entrances,
        road_network_report.candidate_routes_tested,
    ));

    let connection_report = auto_connect_compatible_ports(&mut state.connection_graph, 2, 1);
    state.logs.push(format!(
        "Connection planner: {} automatic links from {} candidates",
        connection_report.created.len(),
        connection_report.candidate_pairs,
    ));

    let geometry_report = build_road_geometry(
        &mut state.grid,
        &mut state.spatial,
        &state.connection_graph,
        &state.road_segments,
        RoadGeometryConfig::default(),
    )
    .map_err(|error| format!("Road geometry refinement failed: {error}"))?;
    state.logs.push(format!(
        "Road geometry: {} crossroads, {} T-junctions, {} Y-junctions, {} merges, {} turns smoothed, {} width transitions, {} grade transitions, {} cells updated, {} bridge cells preserved",
        geometry_report.crossroads_built,
        geometry_report.t_junctions_built,
        geometry_report.y_junctions_built,
        geometry_report.merges_built,
        geometry_report.turns_smoothed,
        geometry_report.width_transitions_built,
        geometry_report.height_transitions_built,
        geometry_report.cells_updated,
        geometry_report.bridge_cells_preserved,
    ));

    if junction_report.junctions_built > 0
        || road_network_report.connectors_built > 0
        || geometry_report.cells_updated > 0
    {
        postprocess::auto_connect(&mut state.grid);
    }

    if state.grid.is_empty_or_trivial() {
        return Err(
            "No blocks survived postprocessing. Check supports for plants, lights and decorations."
                .into(),
        );
    }
    if !state.connection_graph.validate_index() {
        return Err("Connection graph index validation failed".to_string());
    }
    state.logs.push(format!(
        "Spatial memory: {} objects registered",
        state.spatial.len()
    ));

    send_progress(0.85);
    let mut validation_errors: Vec<String> = validation::validate_schematic(&state.grid)
        .into_iter()
        .map(|p| p.to_string())
        .collect();

    validation_errors.extend(crate::core::registry::issues(&state.grid));
    send_progress(0.98);
    Ok(CompileOutput {
        grid: state.grid,
        logs: state.logs,
        validation_errors,
    })
}

fn dsl_err(msg: impl Into<String>) -> starlark::Error {
    starlark::Error::new_other(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        msg.into(),
    ))
}

fn with_state<R>(
    eval: &Evaluator<'_, '_>,
    f: impl FnOnce(&mut BuildState) -> R,
) -> starlark::Result<R> {
    let ctx = eval
        .extra
        .and_then(|e| e.downcast_ref::<BuildCtx>())
        .ok_or_else(|| dsl_err("Internal error: BuildCtx missing"))?;
    let mut state = ctx.0.borrow_mut();
    Ok(f(&mut state))
}

fn try_with_state<R>(
    eval: &Evaluator<'_, '_>,
    f: impl FnOnce(&mut BuildState) -> starlark::Result<R>,
) -> starlark::Result<R> {
    let ctx = eval
        .extra
        .and_then(|e| e.downcast_ref::<BuildCtx>())
        .ok_or_else(|| dsl_err("Internal error: BuildCtx missing"))?;
    let mut state = ctx.0.borrow_mut();
    f(&mut state)
}

fn unpack_f64(v: Value) -> starlark::Result<f64> {
    if let Some(i) = v.unpack_i32() {
        return Ok(i as f64);
    }
    if let Some(f) = v.downcast_ref::<StarlarkFloat>() {
        if !f.0.is_finite() {
            return Err(dsl_err("Expected finite number"));
        }
        return Ok(f.0);
    }
    Err(dsl_err(format!("Expected number, got {}", v.get_type())))
}

fn unpack_i32_flex(v: Value) -> starlark::Result<i32> {
    if let Some(i) = v.unpack_i32() {
        return Ok(i);
    }
    if let Some(f) = v.downcast_ref::<StarlarkFloat>() {
        if !f.0.is_finite() {
            return Err(dsl_err("Expected finite number"));
        }
        let rounded = f.0.round();
        if !(i32::MIN as f64..=i32::MAX as f64).contains(&rounded) {
            return Err(dsl_err("Number outside i32 range"));
        }
        return Ok(rounded as i32);
    }
    Err(dsl_err(format!("Expected number, got {}", v.get_type())))
}

fn opt_f64(v: NoneOr<Value>, default: f64) -> starlark::Result<f64> {
    match v.into_option() {
        Some(val) => unpack_f64(val),
        None => Ok(default),
    }
}

fn opt_i32_flex(v: NoneOr<Value>, default: i32) -> starlark::Result<i32> {
    match v.into_option() {
        Some(val) => unpack_i32_flex(val),
        None => Ok(default),
    }
}

fn opt_i32_none(v: NoneOr<Value>) -> starlark::Result<Option<i32>> {
    match v.into_option() {
        Some(val) => Ok(Some(unpack_i32_flex(val)?)),
        None => Ok(None),
    }
}

fn parse_axis(s: &str) -> starlark::Result<Axis> {
    match s.trim().to_ascii_lowercase().as_str() {
        "x" => Ok(Axis::X),
        "y" => Ok(Axis::Y),
        "z" => Ok(Axis::Z),
        _ => Err(dsl_err(format!(
            "Invalid axis '{s}', expected 'x', 'y', or 'z'"
        ))),
    }
}

fn parse_facing(s: &str) -> starlark::Result<Facing> {
    Facing::parse_lenient(s).ok_or_else(|| {
        dsl_err(format!(
            "Invalid facing '{s}', expected 'north', 'south', 'east', or 'west'"
        ))
    })
}

fn parse_opt_facing(s: &str) -> starlark::Result<Option<Facing>> {
    if s.trim().eq_ignore_ascii_case("auto") || s.trim().is_empty() {
        return Ok(None);
    }
    parse_facing(s).map(Some)
}

fn checked_region(x: i32, y: i32, z: i32, w: i32, h: i32, d: i32) -> starlark::Result<Region> {
    if [x, y, z].iter().any(|v| v.unsigned_abs() > 30_000_000) {
        return Err(dsl_err("Coordinates must be within +/-30,000,000"));
    }
    if [w, h, d].iter().any(|v| !(1..=32767).contains(v))
        || i64::from(w) * i64::from(h) * i64::from(d) > 32 * 1024 * 1024
    {
        return Err(dsl_err(format!(
            "Invalid size {w}x{h}x{d}. Use positive dimensions up to 32767 and at most 33554432 cells"
        )));
    }
    Ok(Region::from_size(x, y, z, w, h, d))
}

fn alloc_region<'v>(heap: &'v Heap, r: Region) -> Value<'v> {
    let in_min_x = (r.min_x + 1).min(r.max_x);
    let in_max_x = (r.max_x - 1).max(r.min_x);
    let in_min_z = (r.min_z + 1).min(r.max_z);
    let in_max_z = (r.max_z - 1).max(r.min_z);

    heap.alloc(AllocStruct([
        ("min_x", heap.alloc(r.min_x)),
        ("max_x", heap.alloc(r.max_x)),
        ("min_y", heap.alloc(r.min_y)),
        ("max_y", heap.alloc(r.max_y)),
        ("min_z", heap.alloc(r.min_z)),
        ("max_z", heap.alloc(r.max_z)),
        ("w", heap.alloc(r.width())),
        ("h", heap.alloc(r.height())),
        ("d", heap.alloc(r.depth())),
        ("cx", heap.alloc(r.center_x())),
        ("cy", heap.alloc(r.center_y())),
        ("cz", heap.alloc(r.center_z())),
        ("top_y", heap.alloc(r.max_y + 1)),
        ("bottom_y", heap.alloc(r.min_y - 1)),
        ("floor_y", heap.alloc(r.min_y + 1)),
        ("ceil_y", heap.alloc((r.max_y - 1).max(r.min_y + 1))),
        ("in_min_x", heap.alloc(in_min_x)),
        ("in_max_x", heap.alloc(in_max_x)),
        ("in_min_z", heap.alloc(in_min_z)),
        ("in_max_z", heap.alloc(in_max_z)),
        ("in_w", heap.alloc((r.width() - 2).max(1))),
        ("in_d", heap.alloc((r.depth() - 2).max(1))),
    ]))
}

fn unpack_region<'v>(v: Value<'v>, heap: &'v Heap) -> starlark::Result<Region> {
    let field = |name: &str| -> starlark::Result<i32> {
        let attr = v
            .get_attr(name, heap)?
            .ok_or_else(|| dsl_err(format!("Region missing field '{name}'")))?;
        unpack_i32_flex(attr)
    };
    Ok(Region {
        min_x: field("min_x")?,
        max_x: field("max_x")?,
        min_y: field("min_y")?,
        max_y: field("max_y")?,
        min_z: field("min_z")?,
        max_z: field("max_z")?,
    }
    .normalized())
}

fn unpack_weights(v: Value) -> starlark::Result<Vec<(String, u32)>> {
    let dict =
        DictRef::from_value(v).ok_or_else(|| dsl_err("Expected dict of {block_id: weight}"))?;
    let mut raw_entries: Vec<(String, f64)> = Vec::with_capacity(dict.len());
    let mut largest = 0.0_f64;

    for (k, val) in dict.iter() {
        let block = k
            .unpack_str()
            .ok_or_else(|| dsl_err("Palette keys must be block ID strings"))?;
        let w = unpack_f64(val)?;
        largest = largest.max(w);
        if w < 0.0 {
            return Err(dsl_err(format!(
                "Palette weight for '{block}' cannot be negative"
            )));
        }
        raw_entries.push((block.to_string(), w));
    }

    let mut entries = Vec::with_capacity(raw_entries.len());
    for (block, weight) in raw_entries {
        if weight > 0.0 {
            let scaled = ((weight / largest) * u32::MAX as f64).round().max(1.0);
            entries.push((block, scaled as u32));
        }
    }
    if entries.is_empty() {
        return Err(dsl_err(
            "Palette must contain at least one block with a positive weight",
        ));
    }
    Ok(entries)
}

fn unpack_points_2d<'v>(v: Value<'v>, heap: &'v Heap) -> starlark::Result<Vec<(i32, i32)>> {
    let mut pts = Vec::new();
    for item in v.iterate(heap)? {
        let mut coords = item.iterate(heap)?;
        let x_val = coords
            .next()
            .ok_or_else(|| dsl_err("Each point must be a (x, z) pair of numbers"))?;
        let z_val = coords
            .next()
            .ok_or_else(|| dsl_err("Each point must be a (x, z) pair of numbers"))?;
        if coords.next().is_some() {
            return Err(dsl_err("Expected exactly (x, z), without a Y coordinate"));
        }
        pts.push((unpack_i32_flex(x_val)?, unpack_i32_flex(z_val)?));
    }
    if pts.len() < 2 {
        return Err(dsl_err("Expected at least two (x, z) points"));
    }
    Ok(pts)
}

#[starlark_module]
fn register_dsl(builder: &mut GlobalsBuilder) {
    const PI: f64 = std::f64::consts::PI;

    fn sin(x: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(x)?.sin())
    }
    fn cos(x: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(x)?.cos())
    }
    fn atan2(y: Value, x: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(y)?.atan2(unpack_f64(x)?))
    }
    fn sqrt(x: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(x)?.max(0.0).sqrt())
    }
    fn pow(a: Value, b: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(a)?.powf(unpack_f64(b)?))
    }
    fn floor(x: Value) -> starlark::Result<i32> {
        Ok(unpack_f64(x)?.floor() as i32)
    }
    fn ceil(x: Value) -> starlark::Result<i32> {
        Ok(unpack_f64(x)?.ceil() as i32)
    }
    fn round(x: Value) -> starlark::Result<i32> {
        Ok(unpack_f64(x)?.round() as i32)
    }
    fn clamp(x: Value, lo: Value, hi: Value) -> starlark::Result<f64> {
        let (v, a, b) = (unpack_f64(x)?, unpack_f64(lo)?, unpack_f64(hi)?);
        Ok(v.clamp(a.min(b), a.max(b)))
    }
    fn lerp(a: Value, b: Value, t: Value) -> starlark::Result<f64> {
        let (av, bv, tv) = (unpack_f64(a)?, unpack_f64(b)?, unpack_f64(t)?);
        Ok(av + (bv - av) * tv)
    }
    fn radians(deg: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(deg)?.to_radians())
    }
    fn degrees(rad: Value) -> starlark::Result<f64> {
        Ok(unpack_f64(rad)?.to_degrees())
    }
    fn noise2<'v>(
        x: Value<'v>,
        z: Value<'v>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
    ) -> starlark::Result<f64> {
        Ok(fbm2(
            unpack_f64(x)?,
            unpack_f64(z)?,
            opt_i32_flex(seed, 42)? as u32,
        ))
    }
    fn rand<'v>(
        x: Value<'v>,
        z: Value<'v>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
    ) -> starlark::Result<f64> {
        Ok(hash2_f64(
            unpack_i32_flex(x)?,
            unpack_i32_flex(z)?,
            opt_i32_flex(seed, 42)? as u32,
        ))
    }
    fn log<'v>(msg: &str, eval: &mut Evaluator<'v, '_>) -> starlark::Result<NoneType> {
        with_state(eval, |s| s.logs.push(msg.to_string()))?;
        Ok(NoneType)
    }

    fn palette_mix<'v>(
        blocks: Value<'v>,
        #[starlark(default = NoneOr::None)] scale: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<String> {
        let sc = opt_f64(scale, 0.25)?;
        let sd = opt_i32_flex(seed, 42)? as u32;
        let entries = unpack_weights(blocks)?;
        let pal = Palette::Mix {
            entries,
            scale: sc,
            seed: sd,
        };
        with_state(eval, |s| s.register_palette(pal))
    }
    fn palette_gradient<'v>(
        bottom: Value<'v>,
        middle: Value<'v>,
        top: Value<'v>,
        #[starlark(default = NoneOr::None)] scale: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<String> {
        let sc = opt_f64(scale, 0.22)?;
        let sd = opt_i32_flex(seed, 42)? as u32;
        let pal = Palette::Gradient {
            bottom: unpack_weights(bottom)?,
            middle: unpack_weights(middle)?,
            top: unpack_weights(top)?,
            scale: sc,
            seed: sd,
        };
        with_state(eval, |s| s.register_palette(pal))
    }

    fn region<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        h: Value<'v>,
        d: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = checked_region(
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            unpack_i32_flex(d)?,
        )?;
        Ok(alloc_region(eval.heap(), r))
    }

    // Tangent matches room_door/window offsets, including even and negative lots.
    fn wall_point<'v>(
        target: Value<'v>,
        wall: &str,
        #[starlark(default = 0)] offset: i32,
        #[starlark(default = 0)] out: i32,
        #[starlark(default = 0)] rise: i32,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<(i32, i32, i32)> {
        let r = unpack_region(target, eval.heap())?;
        let side = parse_facing(wall)?;
        let (nx, nz) = side.normal();
        let (tx, tz) = side.tangent();
        let x = match side {
            Facing::East => r.max_x,
            Facing::West => r.min_x,
            _ => r.center_x(),
        };
        let z = match side {
            Facing::South => r.max_z,
            Facing::North => r.min_z,
            _ => r.center_z(),
        };
        let x = x.saturating_add(tx * offset);
        let z = z.saturating_add(tz * offset);
        if !(r.min_x..=r.max_x).contains(&x) || !(r.min_z..=r.max_z).contains(&z) {
            return Err(dsl_err(format!("Offset {offset} outside {wall} wall")));
        }
        let x = x.saturating_add(nx.saturating_mul(out));
        let z = z.saturating_add(nz.saturating_mul(out));
        let y = r.min_y.saturating_add(rise);
        checked_region(x, y, z, 1, 1, 1)?;
        Ok((x, y, z))
    }

    fn footprints_overlap<'v>(
        a: Value<'v>,
        b: Value<'v>,
        #[starlark(default = 0)] gap: i32,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<bool> {
        if gap < 0 {
            return Err(dsl_err("gap must be non-negative"));
        }
        let a = unpack_region(a, eval.heap())?;
        let b = unpack_region(b, eval.heap())?;
        Ok(a.max_x.saturating_add(gap) >= b.min_x
            && b.max_x.saturating_add(gap) >= a.min_x
            && a.max_z.saturating_add(gap) >= b.min_z
            && b.max_z.saturating_add(gap) >= a.min_z)
    }

    fn space_free<'v>(target: Value<'v>, eval: &mut Evaluator<'v, '_>) -> starlark::Result<bool> {
        let r = unpack_region(target, eval.heap())?;
        checked_region(r.min_x, r.min_y, r.min_z, r.width(), r.height(), r.depth())?;
        with_state(eval, |s| {
            for y in r.min_y..=r.max_y {
                for x in r.min_x..=r.max_x {
                    for z in r.min_z..=r.max_z {
                        if !s.grid.is_air(x, y, z) || s.grid.is_reserved(x, y, z) {
                            return false;
                        }
                    }
                }
            }
            true
        })
    }

    fn spatial_count<'v>(eval: &mut Evaluator<'v, '_>) -> starlark::Result<i32> {
        with_state(eval, |s| s.spatial.len().min(i32::MAX as usize) as i32)
    }

    fn spatial_overlap_count<'v>(
        target: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let region = unpack_region(target, eval.heap())?;
        let bounds = Bounds::from_min_max(
            region.min_x,
            region.min_y,
            region.min_z,
            region.max_x,
            region.max_y,
            region.max_z,
        );
        with_state(eval, |s| {
            s.spatial
                .overlaps(bounds, None)
                .len()
                .min(i32::MAX as usize) as i32
        })
    }

    fn spatial_register<'v>(
        name: &str,
        kind: &str,
        target: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let region = unpack_region(target, eval.heap())?;
        try_with_state(eval, |s| {
            let bounds = Bounds::from_min_max(
                region.min_x,
                region.min_y,
                region.min_z,
                region.max_x,
                region.max_y,
                region.max_z,
            );
            let id = s
                .spatial
                .register(name, kind, bounds, None, [] as [&str; 0])
                .map_err(|error| dsl_err(format!("Spatial registry error: {error}")))?;
            i32::try_from(id.get())
                .map_err(|_| dsl_err("Spatial object ID exceeds the DSL integer range"))
        })
    }

    fn spatial_last_id<'v>(eval: &mut Evaluator<'v, '_>) -> starlark::Result<i32> {
        try_with_state(eval, |s| {
            let id = s
                .spatial
                .iter()
                .last()
                .map(|object| object.id)
                .ok_or_else(|| dsl_err("No spatial objects have been registered yet"))?;
            i32::try_from(id.get())
                .map_err(|_| dsl_err("Spatial object ID exceeds the DSL integer range"))
        })
    }

    fn connection_port<'v>(
        object_id: Value<'v>,
        name: &str,
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        kind: &str,
        facing: &str,
        width: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let object_num = unpack_i32_flex(object_id)?;
        let position = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let width_num = unpack_i32_flex(width)?;
        let width = u16::try_from(width_num)
            .map_err(|_| dsl_err("Connection port width must be between 1 and 65535"))?;
        if object_num < 0 {
            return Err(dsl_err("Spatial object ID cannot be negative"));
        }
        if width == 0 {
            return Err(dsl_err("Connection port width must be at least one block"));
        }
        let facing = parse_opt_facing(facing)?;

        try_with_state(eval, |s| {
            let object_id = s
                .spatial
                .iter()
                .find(|object| object.id.get() == object_num as u64)
                .map(|object| object.id)
                .ok_or_else(|| dsl_err(format!("Spatial object {object_num} does not exist")))?;
            let port_id = s
                .connection_graph
                .add_port(
                    object_id,
                    name,
                    position,
                    facing,
                    kind,
                    width,
                    [] as [&str; 0],
                )
                .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
            i32::try_from(port_id.get())
                .map_err(|_| dsl_err("Connection port ID exceeds the DSL integer range"))
        })
    }

    fn connect_ports<'v>(
        from: Value<'v>,
        to: Value<'v>,
        kind: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let from_num = unpack_i32_flex(from)?;
        let to_num = unpack_i32_flex(to)?;
        if from_num < 0 || to_num < 0 {
            return Err(dsl_err("Connection port IDs cannot be negative"));
        }

        try_with_state(eval, |s| {
            let from_id = s
                .connection_graph
                .ports()
                .find(|port| port.id.get() == from_num as u64)
                .map(|port| port.id)
                .ok_or_else(|| dsl_err(format!("Connection port {from_num} does not exist")))?;
            let to_id = s
                .connection_graph
                .ports()
                .find(|port| port.id.get() == to_num as u64)
                .map(|port| port.id)
                .ok_or_else(|| dsl_err(format!("Connection port {to_num} does not exist")))?;
            let connection_id = s
                .connection_graph
                .connect(from_id, to_id, kind, [] as [&str; 0])
                .map_err(|error| dsl_err(format!("Connection graph error: {error}")))?;
            i32::try_from(connection_id.get())
                .map_err(|_| dsl_err("Connection ID exceeds the DSL integer range"))
        })
    }

    fn connection_port_count<'v>(eval: &mut Evaluator<'v, '_>) -> starlark::Result<i32> {
        with_state(eval, |s| {
            s.connection_graph.port_count().min(i32::MAX as usize) as i32
        })
    }

    fn connection_count<'v>(eval: &mut Evaluator<'v, '_>) -> starlark::Result<i32> {
        with_state(eval, |s| {
            s.connection_graph.connection_count().min(i32::MAX as usize) as i32
        })
    }

    fn connected_object_count<'v>(
        object_id: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let object_num = unpack_i32_flex(object_id)?;
        if object_num < 0 {
            return Err(dsl_err("Spatial object ID cannot be negative"));
        }
        with_state(eval, |s| {
            let object_id = s
                .spatial
                .iter()
                .find(|object| object.id.get() == object_num as u64)
                .map(|object| object.id);
            object_id.map_or(0, |id| {
                s.connection_graph
                    .connected_objects(id)
                    .len()
                    .min(i32::MAX as usize) as i32
            })
        })
    }

    fn auto_connect_ports<'v>(
        #[starlark(default = NoneOr::None)] max_horizontal_distance: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] max_vertical_distance: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let horizontal = opt_i32_flex(max_horizontal_distance, 2)?.max(0);
        let vertical = opt_i32_flex(max_vertical_distance, 1)?.max(0);
        try_with_state(eval, |s| {
            let report =
                auto_connect_compatible_ports(&mut s.connection_graph, horizontal, vertical);
            let created = report.created.len().min(i32::MAX as usize) as i32;
            s.logs.push(format!(
                "Connection planner: {} automatic links from {} candidates",
                report.created.len(),
                report.candidate_pairs,
            ));
            Ok(created)
        })
    }

    fn connection_graph_valid<'v>(eval: &mut Evaluator<'v, '_>) -> starlark::Result<bool> {
        with_state(eval, |s| s.connection_graph.validate_index())
    }

    fn ice_crystal<'v>(
        x: i32,
        y: i32,
        z: i32,
        #[starlark(default = "up")] facing: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        checked_region(x, y, z, 1, 1, 1)?;
        try_with_state(eval, |s| {
            crate::world::decor::crystal(&mut s.grid, (x, y, z), facing).map_err(dsl_err)
        })?;
        Ok(NoneType)
    }

    fn icicle<'v>(
        x: i32,
        y: i32,
        z: i32,
        #[starlark(default = 3)] length: i32,
        #[starlark(default = "down")] direction: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        checked_region(x, y, z, 1, 1, 1)?;
        try_with_state(eval, |s| {
            crate::world::decor::icicle(&mut s.grid, (x, y, z), length, direction).map_err(dsl_err)
        })?;
        Ok(NoneType)
    }

    fn pendant<'v>(
        x: i32,
        y: i32,
        z: i32,
        #[starlark(default = 2)] length: i32,
        #[starlark(default = "copper")] metal: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        checked_region(x, y, z, 1, 1, 1)?;
        try_with_state(eval, |s| {
            crate::world::decor::pendant(&mut s.grid, (x, y, z), length, metal).map_err(dsl_err)
        })?;
        Ok(NoneType)
    }

    fn snow_cover<'v>(
        target: Value<'v>,
        #[starlark(default = NoneOr::None)] density: NoneOr<Value<'v>>,
        #[starlark(default = 3)] layers: i32,
        #[starlark(default = 42)] seed: i32,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let r = unpack_region(target, eval.heap())?;
        let amount = opt_f64(density, 0.85)?;
        try_with_state(eval, |s| {
            crate::world::decor::snow_cover(&mut s.grid, r, amount, layers, seed as u32)
                .map_err(dsl_err)
        })
    }

    fn set_block<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        mat: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            checked_region(xi, yi, zi, 1, 1, 1)?;
            let b = pal.sample(xi, yi, zi, yi, yi).to_string();
            s.grid.set(xi, yi, zi, &b);
            Ok(())
        })?;
        Ok(NoneType)
    }
    fn place<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        block: &str,
        #[starlark(default = "auto")] facing: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let f_opt = parse_opt_facing(facing)?;
        with_state(eval, |s| {
            architecture::place(&mut s.grid, xi, yi, zi, block, f_opt)
        })?;
        Ok(NoneType)
    }
    fn slab<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        mat: &str,
        #[starlark(default = "bottom")] half: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        with_state(eval, |s| {
            architecture::slab(&mut s.grid, xi, yi, zi, mat, half)
        })?;
        Ok(NoneType)
    }
    fn stair<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        mat: &str,
        #[starlark(default = "auto")] facing: &str,
        #[starlark(default = "bottom")] half: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let f_opt = parse_opt_facing(facing)?;
        with_state(eval, |s| {
            architecture::stair(&mut s.grid, xi, yi, zi, mat, f_opt, half)
        })?;
        Ok(NoneType)
    }
    fn fill_box<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        h: Value<'v>,
        d: Value<'v>,
        mat: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let reg = checked_region(
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            unpack_i32_flex(d)?,
        )?;
        let r = try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            Ok(architecture::fill_box(&mut s.grid, reg, &pal))
        })?;
        Ok(alloc_region(eval.heap(), r))
    }
    fn clear_box<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        h: Value<'v>,
        d: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let reg = checked_region(
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            unpack_i32_flex(d)?,
        )?;
        let r = with_state(eval, |s| architecture::clear_box(&mut s.grid, reg))?;
        Ok(alloc_region(eval.heap(), r))
    }
    #[allow(clippy::too_many_arguments)]
    fn walls<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        h: Value<'v>,
        d: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] thickness: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let reg = checked_region(
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            unpack_i32_flex(d)?,
        )?;
        let t = opt_i32_flex(thickness, 1)?;
        let r = try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            Ok(architecture::walls(&mut s.grid, reg, &pal, t))
        })?;
        Ok(alloc_region(eval.heap(), r))
    }
    #[allow(clippy::too_many_arguments)]
    fn foundation<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        d: Value<'v>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let (wi, di, hi) = (
            unpack_i32_flex(w)?,
            unpack_i32_flex(d)?,
            opt_i32_flex(h, 2)?,
        );
        let r = try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(m) => s.resolve_mat(m)?,
                None => Palette::single("stone_bricks"),
            };
            checked_region(xi, yi, zi, wi, hi, di)?;
            let built = architecture::foundation(&mut s.grid, xi, yi, zi, wi, di, hi, &pal);
            s.remember_region("foundation", built, &["structure", "foundation"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), r))
    }
    fn find_site<'v>(
        x: i32,
        z: i32,
        w: i32,
        d: i32,
        #[starlark(default = 8)] search: i32,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let site = try_with_state(eval, |s| {
            crate::world::housing::find_site(&s.grid, x, z, w, d, search).map_err(dsl_err)
        })?;
        Ok(alloc_region(eval.heap(), site))
    }

    #[allow(clippy::too_many_arguments)]
    fn house<'v>(
        x: i32,
        z: i32,
        #[starlark(default = 13)] w: i32,
        #[starlark(default = 11)] d: i32,
        #[starlark(default = 2)] floors: i32,
        #[starlark(default = "south")] facing: &str,
        #[starlark(default = "spruce")] wood: &str,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] roof: NoneOr<Value<'v>>,
        #[starlark(default = "gable")] style: &str,
        #[starlark(default = 0)] search: i32,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let front = parse_facing(facing)?;
        if !(1..=3).contains(&floors) || !matches!(style, "gable" | "hip") {
            return Err(dsl_err(
                "house expects floors=1..3 and style='gable' or 'hip'",
            ));
        }
        if architecture::normalize_wood_prefix(wood) != wood
            || matches!(wood, "crimson" | "warped" | "bamboo")
        {
            return Err(dsl_err(
                "house expects a wood species with logs, e.g. oak or spruce",
            ));
        }
        let first = try_with_state(eval, |s| {
            let plan = crate::world::housing::House {
                floors,
                front,
                wood: wood.to_owned(),
                hip: style == "hip",
                walls: match mat.into_option() {
                    Some(v) => s.resolve_mat(v)?,
                    None => Palette::single("calcite"),
                },
                roof: match roof.into_option() {
                    Some(v) => s.resolve_mat(v)?,
                    None => Palette::single("deepslate_tile_stairs"),
                },
            };
            let site =
                crate::world::housing::find_site(&s.grid, x, z, w, d, search).map_err(dsl_err)?;
            let first = plan.build(&mut s.grid, site);
            let (dx, dz) = architecture::room_door_position(first, front, 0, false);
            s.remember_door("house_door", dx, first.min_y + 1, dz, front, 1)?;
            for i in 0..floors {
                let r = Region::from_size(site.min_x, first.min_y + i * 4, site.min_z, w, 5, d);
                s.remember_region("room", r, &["structure", "house"])?;
            }
            s.logs.push(format!(
                "House: {floors} floor(s), entrance ({dx}, {}, {dz})",
                first.min_y + 1
            ));
            Ok(first)
        })?;
        Ok(alloc_region(eval.heap(), first))
    }

    #[allow(clippy::too_many_arguments)]
    fn room<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        h: Value<'v>,
        d: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] floor: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] ceiling: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let reg = checked_region(
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            unpack_i32_flex(d)?,
        )?;
        let r = try_with_state(eval, |s| {
            let wp = s.resolve_mat(mat)?;
            let fp = match floor.into_option() {
                Some(f) => s.resolve_mat(f)?,
                None => Palette::single("spruce_planks"),
            };
            let cp = match ceiling.into_option() {
                Some(c) => Some(s.resolve_mat(c)?),
                None => None,
            };
            let built = architecture::room(&mut s.grid, reg, &wp, &fp, cp.as_ref());
            s.remember_region("room", built, &["structure", "interior", "room"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), r))
    }
    fn frame<'v>(
        target: Value<'v>,
        mat: &str,
        #[starlark(default = true)] corbels: bool,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        with_state(eval, |s| architecture::frame(&mut s.grid, r, mat, corbels))?;
        Ok(NoneType)
    }
    fn trim_ledge<'v>(
        target: Value<'v>,
        #[starlark(default = "spruce_stairs")] mat: &str,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = "cornice")] style: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let yi = opt_i32_none(y)?;
        with_state(eval, |s| {
            architecture::trim_ledge(&mut s.grid, r, mat, yi, style)
        })?;
        Ok(NoneType)
    }
    fn buttress<'v>(
        target: Value<'v>,
        wall: &str,
        #[starlark(default = NoneOr::None)] offset: NoneOr<Value<'v>>,
        #[starlark(default = "stone_bricks")] mat: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let w = parse_facing(wall)?;
        let off = opt_i32_flex(offset, 0)?;
        with_state(eval, |s| {
            architecture::buttress(&mut s.grid, r, w, off, mat)
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn cylinder<'v>(
        cx: Value<'v>,
        y: Value<'v>,
        cz: Value<'v>,
        r: Value<'v>,
        h: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = true)] hollow: bool,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, yi, czi) = (
            unpack_i32_flex(cx)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(cz)?,
        );
        let (rad, hi) = (unpack_f64(r)?, unpack_i32_flex(h)?);
        let reg = try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            Ok(architecture::cylinder(
                &mut s.grid,
                cxi,
                yi,
                czi,
                rad,
                hi,
                &pal,
                hollow,
            ))
        })?;
        Ok(alloc_region(eval.heap(), reg))
    }
    #[allow(clippy::too_many_arguments)]
    fn tower<'v>(
        cx: Value<'v>,
        cz: Value<'v>,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] r: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = "stone_bricks")] trim: &str,
        #[starlark(default = NoneOr::None)] roof: NoneOr<Value<'v>>,
        #[starlark(default = "spire")] style: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, czi) = (unpack_i32_flex(cx)?, unpack_i32_flex(cz)?);
        let yi = opt_i32_none(y)?;
        let rad = opt_f64(r, 4.0)?;
        let hi = opt_i32_flex(h, 16)?;
        let reg = try_with_state(eval, |s| {
            let wall_pal = match mat.into_option() {
                Some(m) => s.resolve_mat(m)?,
                None => Palette::single("stone_bricks"),
            };
            let roof_pal = match roof.into_option() {
                Some(rf) => Some(s.resolve_mat(rf)?),
                None => None,
            };
            let built = architecture::tower(
                &mut s.grid,
                cxi,
                yi,
                czi,
                rad,
                hi,
                &wall_pal,
                trim,
                roof_pal.as_ref(),
                style,
            );
            s.remember_region("tower", built, &["structure", "tower"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), reg))
    }
    #[allow(clippy::too_many_arguments)]
    fn balcony<'v>(
        target: Value<'v>,
        wall: &str,
        #[starlark(default = NoneOr::None)] offset: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] w: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] depth: NoneOr<Value<'v>>,
        #[starlark(default = "spruce_planks")] mat: &str,
        #[starlark(default = "spruce_fence")] rail: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = unpack_region(target, eval.heap())?;
        let wl = parse_facing(wall)?;
        let off = opt_i32_flex(offset, 0)?;
        let wi = opt_i32_flex(w, 5)?;
        let d = opt_i32_flex(depth, 2)?;
        let res = try_with_state(eval, |s| {
            let built = architecture::balcony(&mut s.grid, r, wl, off, wi, d, mat, rail);
            s.remember_region("balcony", built, &["structure", "extension", "balcony"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn gable_roof<'v>(
        base: Value<'v>,
        #[starlark(default = "x")] axis: &str,
        #[starlark(default = NoneOr::None)] overhang: NoneOr<Value<'v>>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] trim: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] gable: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = unpack_region(base, eval.heap())?;
        let ax = parse_axis(axis)?;
        let oh = opt_i32_flex(overhang, 1)?.clamp(0, 6);
        let res = try_with_state(eval, |s| {
            let roof_pal = s.resolve_mat(mat)?;
            let gable_pal = match gable.into_option() {
                Some(g) => Some(s.resolve_mat(g)?),
                None => None,
            };
            Ok(architecture::gable_roof(
                &mut s.grid,
                r,
                ax,
                oh,
                &roof_pal,
                trim.into_option(),
                gable_pal.as_ref(),
            ))
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    fn hip_roof<'v>(
        base: Value<'v>,
        #[starlark(default = NoneOr::None)] overhang: NoneOr<Value<'v>>,
        mat: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = unpack_region(base, eval.heap())?;
        let oh = opt_i32_flex(overhang, 1)?.clamp(0, 6);
        let res = try_with_state(eval, |s| {
            let roof_pal = s.resolve_mat(mat)?;
            Ok(architecture::hip_roof(&mut s.grid, r, oh, &roof_pal))
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn cone_roof<'v>(
        cx: Value<'v>,
        y: Value<'v>,
        cz: Value<'v>,
        r: Value<'v>,
        h: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] curve: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, yi, czi) = (
            unpack_i32_flex(cx)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(cz)?,
        );
        let (rad, hi, cv) = (unpack_f64(r)?, unpack_i32_flex(h)?, opt_f64(curve, 1.2)?);
        let res = try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            Ok(architecture::cone_roof(
                &mut s.grid,
                cxi,
                yi,
                czi,
                rad,
                hi,
                cv,
                &pal,
            ))
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn arch<'v>(
        cx: Value<'v>,
        y: Value<'v>,
        cz: Value<'v>,
        facing: &str,
        w: Value<'v>,
        h: Value<'v>,
        #[starlark(default = NoneOr::None)] depth: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (cxi, yi, czi) = (
            unpack_i32_flex(cx)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(cz)?,
        );
        let (wi, hi, di) = (
            unpack_i32_flex(w)?,
            unpack_i32_flex(h)?,
            opt_i32_flex(depth, 1)?,
        );
        let f = parse_facing(facing)?;
        try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(m) => Some(s.resolve_mat(m)?),
                None => None,
            };
            architecture::arch(&mut s.grid, cxi, yi, czi, f, wi, hi, di, pal.as_ref());
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn staircase<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        facing: &str,
        steps: Value<'v>,
        #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
        #[starlark(default = "spruce_stairs")] mat: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let (st, w) = (
            unpack_i32_flex(steps)?.max(1),
            opt_i32_flex(width, 1)?.max(1),
        );
        let f = parse_facing(facing)?;
        let r = with_state(eval, |s| {
            architecture::staircase(&mut s.grid, xi, yi, zi, f, st, w, mat)
        })?;
        Ok(alloc_region(eval.heap(), r))
    }
    fn room_staircase<'v>(
        target: Value<'v>,
        #[starlark(default = "spruce_stairs")] mat: &str,
        #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] wall: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = unpack_region(target, eval.heap())?;
        let w = opt_i32_flex(width, 2)?;
        let w_opt = match wall.into_option() {
            Some(s) => parse_opt_facing(s)?,
            None => None,
        };
        let res = with_state(eval, |s| {
            architecture::room_staircase(&mut s.grid, r, mat, w, w_opt)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn room_door<'v>(
        target: Value<'v>,
        wall: &str,
        #[starlark(default = NoneOr::None)] offset: NoneOr<Value<'v>>,
        #[starlark(default = "spruce_door")] mat: &str,
        #[starlark(default = NoneOr::None)] frame: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] steps: NoneOr<&str>,
        #[starlark(default = false)] double: bool,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let w = parse_facing(wall)?;
        let off = opt_i32_flex(offset, 0)?;
        try_with_state(eval, |s| {
            architecture::room_door(
                &mut s.grid,
                r,
                w,
                off,
                mat,
                frame.into_option(),
                steps.into_option(),
                double,
            );
            s.remember_room_door(r, w, off, if double { 2 } else { 1 })?;
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn room_window<'v>(
        target: Value<'v>,
        wall: &str,
        #[starlark(default = NoneOr::None)] offset: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] w: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = "glass_pane")] glass: &str,
        #[starlark(default = NoneOr::None)] sill: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] shutter: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] flower: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let wl = parse_facing(wall)?;
        let off = opt_i32_flex(offset, 0)?;
        let (wi, hi) = (opt_i32_flex(w, 3)?, opt_i32_flex(h, 2)?);
        with_state(eval, |s| {
            architecture::room_window(
                &mut s.grid,
                r,
                wl,
                off,
                wi,
                hi,
                glass,
                sill.into_option(),
                shutter.into_option(),
                flower.into_option(),
            );
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn door<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        facing: &str,
        mat: &str,
        #[starlark(default = NoneOr::None)] frame: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] steps: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let f = parse_facing(facing)?;
        try_with_state(eval, |s| {
            architecture::door(
                &mut s.grid,
                xi,
                yi,
                zi,
                f,
                mat,
                frame.into_option(),
                steps.into_option(),
            );
            s.remember_door("door", xi, yi, zi, f, 1)?;
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn double_door<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        facing: &str,
        mat: &str,
        #[starlark(default = NoneOr::None)] frame: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] steps: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let f = parse_facing(facing)?;
        try_with_state(eval, |s| {
            architecture::double_door(
                &mut s.grid,
                xi,
                yi,
                zi,
                f,
                mat,
                frame.into_option(),
                steps.into_option(),
            );
            s.remember_door("double_door", xi, yi, zi, f, 2)?;
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn window<'v>(
        cx: Value<'v>,
        y: Value<'v>,
        cz: Value<'v>,
        facing: &str,
        #[starlark(default = NoneOr::None)] w: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = "glass_pane")] glass: &str,
        #[starlark(default = NoneOr::None)] sill: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] shutter: NoneOr<&str>,
        #[starlark(default = NoneOr::None)] flower: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (cxi, yi, czi) = (
            unpack_i32_flex(cx)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(cz)?,
        );
        let (wi, hi) = (opt_i32_flex(w, 3)?, opt_i32_flex(h, 2)?);
        let f = parse_facing(facing)?;
        with_state(eval, |s| {
            architecture::window(
                &mut s.grid,
                cxi,
                yi,
                czi,
                f,
                wi,
                hi,
                glass,
                sill.into_option(),
                shutter.into_option(),
                flower.into_option(),
            );
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn porch<'v>(
        base: Value<'v>,
        facing: &str,
        #[starlark(default = NoneOr::None)] depth: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = "spruce_fence")] rail: &str,
        #[starlark(default = "spruce_slab")] roof: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let r = unpack_region(base, eval.heap())?;
        let f = parse_facing(facing)?;
        let d = opt_i32_flex(depth, 3)?;
        let res = try_with_state(eval, |s| {
            let deck_pal = match mat.into_option() {
                Some(m) => s.resolve_mat(m)?,
                None => Palette::single("spruce_planks"),
            };
            let built = architecture::porch(&mut s.grid, r, f, d, &deck_pal, rail, roof);
            s.remember_region("porch", built, &["structure", "extension", "porch"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn chimney<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        h: Value<'v>,
        #[starlark(default = NoneOr::None)] size: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = true)] smoke: bool,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (xi, yi, zi, hi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(h)?.max(3),
        );
        let sz = opt_i32_flex(size, 2)?;
        let res = try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(m) => s.resolve_mat(m)?,
                None => Palette::single("cobblestone"),
            };
            Ok(architecture::chimney(
                &mut s.grid,
                xi,
                yi,
                zi,
                hi,
                sz,
                &pal,
                smoke,
            ))
        })?;
        Ok(alloc_region(eval.heap(), res))
    }

    fn bed<'v>(
        x: Value<'v>,
        y: Value<'v>,
        z: Value<'v>,
        #[starlark(default = "south")] facing: &str,
        #[starlark(default = "red")] color: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, yi, zi) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(y)?,
            unpack_i32_flex(z)?,
        );
        let f = parse_facing(facing)?;
        with_state(eval, |s| {
            architecture::bed(&mut s.grid, xi, yi, zi, f, color)
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn furnish_wall<'v>(
        target: Value<'v>,
        wall: &str,
        item: &str,
        #[starlark(default = NoneOr::None)] offset: NoneOr<Value<'v>>,
        #[starlark(default = "spruce")] wood: &str,
        #[starlark(default = "red")] accent: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let w = parse_facing(wall)?;
        let off = opt_i32_flex(offset, 0)?;
        with_state(eval, |s| {
            architecture::furnish_wall(&mut s.grid, r, w, off, item, wood, accent);
        })?;
        Ok(NoneType)
    }
    fn furnish_center<'v>(
        target: Value<'v>,
        item: &str,
        #[starlark(default = "spruce")] wood: &str,
        #[starlark(default = "red")] accent: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        with_state(eval, |s| {
            architecture::furnish_center(&mut s.grid, r, item, wood, accent);
        })?;
        Ok(NoneType)
    }

    #[allow(clippy::too_many_arguments)]
    fn terrain<'v>(
        x: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        d: Value<'v>,
        #[starlark(default = NoneOr::None)] base_y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] amp: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] scale: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] water_level: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] surface: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] sub: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] stone: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] beach: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (xi, zi, wi, di) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(d)?,
        );
        let by = opt_i32_flex(base_y, 0)?;
        let a = opt_f64(amp, 4.0)?.max(0.0);
        let sc = opt_f64(scale, 0.045)?;
        let sd = opt_i32_flex(seed, 42)? as u32;
        let wl = opt_i32_none(water_level)?;
        let relief = a.ceil() as i32;
        let above = wl.unwrap_or(by).saturating_sub(by).max(relief);
        let height = relief.saturating_add(above).saturating_add(6);
        checked_region(xi, by, zi, wi, height, di)?;
        let res = try_with_state(eval, |s| {
            let surf_p = match surface.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("grass_block"),
            };
            let sub_p = match sub.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("dirt"),
            };
            let stone_p = match stone.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("stone"),
            };
            let beach_p = match beach.into_option() {
                Some(v) => Some(s.resolve_mat(v)?),
                None => None,
            };
            let built = landscape::terrain(
                &mut s.grid,
                xi,
                zi,
                wi,
                di,
                by,
                a,
                sc,
                sd,
                wl,
                &surf_p,
                &sub_p,
                &stone_p,
                beach_p.as_ref(),
            );
            s.remember_region("terrain", built, &["landscape", "terrain"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn flatten_pad<'v>(
        x: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        d: Value<'v>,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] margin: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] surface: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] sub: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] stone: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (xi, zi, wi, di) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(w)?,
            unpack_i32_flex(d)?,
        );
        let ty = opt_i32_none(y)?;
        let m = opt_i32_flex(margin, 4)?.max(2);
        checked_region(xi, ty.unwrap_or(0), zi, wi, 1, di)?;
        let extra = m.saturating_mul(2);
        checked_region(
            xi,
            0,
            zi,
            wi.saturating_add(extra),
            1,
            di.saturating_add(extra),
        )?;
        let res = try_with_state(eval, |s| {
            let surf_p = match surface.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("grass_block"),
            };
            let sub_p = match sub.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("dirt"),
            };
            let stone_p = match stone.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("stone"),
            };
            let built = landscape::flatten_pad(
                &mut s.grid,
                xi,
                zi,
                wi,
                di,
                ty,
                m,
                &surf_p,
                &sub_p,
                &stone_p,
            );
            s.remember_region("flatten_pad", built, &["landscape", "terrain", "build_pad"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn plaza<'v>(
        cx: Value<'v>,
        cz: Value<'v>,
        #[starlark(default = NoneOr::None)] r: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] margin: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] border: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, czi) = (unpack_i32_flex(cx)?, unpack_i32_flex(cz)?);
        let rad = opt_f64(r, 6.0)?.max(2.0);
        let ty = opt_i32_none(y)?;
        let m = opt_i32_flex(margin, 3)?.max(2);
        let res = try_with_state(eval, |s| {
            let mat_p = match mat.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("cobblestone"),
            };
            let border_p = match border.into_option() {
                Some(v) => Some(s.resolve_mat(v)?),
                None => None,
            };
            let built =
                landscape::plaza(&mut s.grid, cxi, czi, rad, ty, m, &mat_p, border_p.as_ref());
            s.remember_region(
                "plaza",
                built,
                &["landscape", "infrastructure", "public_space"],
            )?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn river<'v>(
        points: Value<'v>,
        #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] depth: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] water_y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] bed: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] bank: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let pts = unpack_points_2d(points, eval.heap())?;
        let w = opt_f64(width, 6.0)?.max(2.0);
        let d = opt_i32_flex(depth, 3)?.max(1);
        let wy = opt_i32_flex(water_y, 1)?;
        let sd = opt_i32_flex(seed, 41)? as u32;
        try_with_state(eval, |s| {
            let bed_p = match bed.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("sand"),
            };
            let bank_p = match bank.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("gravel"),
            };
            landscape::river(&mut s.grid, &pts, w, d, wy, &bed_p, &bank_p, sd);
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn mountain<'v>(
        cx: Value<'v>,
        cz: Value<'v>,
        r: Value<'v>,
        #[starlark(default = NoneOr::None)] base_y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] peak_h: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] stone: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] surface: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] snow_y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, czi) = (unpack_i32_flex(cx)?, unpack_i32_flex(cz)?);
        let rad = unpack_f64(r)?.max(1.0);
        let by = opt_i32_flex(base_y, 0)?;
        let ph = opt_f64(peak_h, 18.0)?.max(2.0);
        let sy = opt_i32_none(snow_y)?;
        let sd = opt_i32_flex(seed, 17)? as u32;
        let res = try_with_state(eval, |s| {
            let st_p = match stone.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("stone"),
            };
            let sf_p = match surface.into_option() {
                Some(v) => Some(s.resolve_mat(v)?),
                None => None,
            };
            let built = landscape::mountain(
                &mut s.grid,
                cxi,
                czi,
                rad,
                by,
                ph,
                &st_p,
                sf_p.as_ref(),
                sy,
                sd,
            );
            s.remember_region("mountain", built, &["landscape", "terrain", "landform"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    #[allow(clippy::too_many_arguments)]
    fn cave<'v>(
        x1: Value<'v>,
        y1: Value<'v>,
        z1: Value<'v>,
        x2: Value<'v>,
        y2: Value<'v>,
        z2: Value<'v>,
        #[starlark(default = NoneOr::None)] r: NoneOr<Value<'v>>,
        #[starlark(default = true)] flat_floor: bool,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] shell: NoneOr<Value<'v>>,
        #[starlark(default = true)] decorate: bool,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (ax, ay, az) = (
            unpack_i32_flex(x1)?,
            unpack_i32_flex(y1)?,
            unpack_i32_flex(z1)?,
        );
        let (bx, by, bz) = (
            unpack_i32_flex(x2)?,
            unpack_i32_flex(y2)?,
            unpack_i32_flex(z2)?,
        );
        let rad = opt_f64(r, 4.5)?.max(2.0);
        let sd = opt_i32_flex(seed, 29)? as u32;
        try_with_state(eval, |s| {
            let shell_p = match shell.into_option() {
                Some(v) => Some(s.resolve_mat(v)?),
                None => None,
            };
            landscape::cave(
                &mut s.grid,
                ax,
                ay,
                az,
                bx,
                by,
                bz,
                rad,
                flat_floor,
                sd,
                shell_p.as_ref(),
                decorate,
            );
            Ok(())
        })?;
        Ok(NoneType)
    }
    fn height_at<'v>(
        x: Value<'v>,
        z: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let (xi, zi) = (unpack_i32_flex(x)?, unpack_i32_flex(z)?);
        with_state(eval, |s| s.grid.height_at(xi, zi))
    }
    fn floor_at<'v>(
        x: Value<'v>,
        z: Value<'v>,
        max_y: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<i32> {
        let (xi, zi, my) = (
            unpack_i32_flex(x)?,
            unpack_i32_flex(z)?,
            unpack_i32_flex(max_y)?,
        );
        with_state(eval, |s| s.grid.floor_at(xi, zi, my))
    }
    #[allow(clippy::too_many_arguments)]
    fn rock<'v>(
        cx: Value<'v>,
        cy: Value<'v>,
        cz: Value<'v>,
        #[starlark(default = NoneOr::None)] rx: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] ry: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] rz: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (cxi, cyi, czi) = (
            unpack_i32_flex(cx)?,
            unpack_i32_flex(cy)?,
            unpack_i32_flex(cz)?,
        );
        let (x_r, y_r, z_r) = (
            opt_f64(rx, 3.0)?.max(0.5),
            opt_f64(ry, 2.5)?.max(0.5),
            opt_f64(rz, 3.0)?.max(0.5),
        );
        let sd = opt_i32_flex(seed, 11)? as u32;
        let res = try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("stone"),
            };
            let built = landscape::rock(&mut s.grid, cxi, cyi, czi, x_r, y_r, z_r, &pal, sd);
            s.remember_region("rock", built, &["landscape", "terrain", "rock"])?;
            Ok(built)
        })?;
        Ok(alloc_region(eval.heap(), res))
    }
    fn path<'v>(
        points: Value<'v>,
        #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let pts = unpack_points_2d(points, eval.heap())?;
        let w = opt_f64(width, 3.2)?.max(1.0);
        let sd = opt_i32_flex(seed, 23)? as u32;
        try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("cobblestone"),
            };
            landscape::path(&mut s.grid, &pts, w, &pal, sd);
            s.remember_route("path", &pts, w, None)?;
            Ok(())
        })?;
        Ok(NoneType)
    }
    fn road<'v>(
        points: Value<'v>,
        #[starlark(default = NoneOr::None)] width: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] mat: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let pts = unpack_points_2d(points, eval.heap())?;
        let w = opt_f64(width, 3.8)?.max(1.5);
        let sd = opt_i32_flex(seed, 29)? as u32;
        try_with_state(eval, |s| {
            let pal = match mat.into_option() {
                Some(v) => s.resolve_mat(v)?,
                None => Palette::single("cobblestone"),
            };
            landscape::path(&mut s.grid, &pts, w, &pal, sd);
            s.remember_route("road", &pts, w, None)?;
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn bridge<'v>(
        x1: Value<'v>,
        y1: NoneOr<Value<'v>>,
        z1: Value<'v>,
        x2: Value<'v>,
        y2: NoneOr<Value<'v>>,
        z2: Value<'v>,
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
                &mut s.grid,
                ax,
                ay,
                az,
                bx,
                by,
                bz,
                w,
                ah,
                &deck_palette,
                rail.into_option(),
                pillar_palette.as_ref(),
            );
            let bridge_id = s.remember_region(
                "bridge",
                built,
                &["infrastructure", "bridge", "connection", "route"],
            )?;

            let dx = bx as i64 - ax as i64;
            let dz = bz as i64 - az as i64;
            let steps = dx.abs().max(dz.abs()).max(1);
            if steps > 8192 {
                return Err(dsl_err(
                    "Bridge centerline is too long to retain (maximum 8192 blocks)",
                ));
            }
            let mut centerline = Vec::with_capacity(steps as usize + 1);
            for step in 0..=steps {
                let t = step as f64 / steps as f64;
                let x = (ax as f64 + dx as f64 * t).round() as i32;
                let z = (az as f64 + dz as f64 * t).round() as i32;
                let bridge_surface =
                    primitives::bridge_surface_y(&s.grid, x, z, built.min_y, built.max_y);
                let terrain_surface = bridge_surface.or_else(|| s.grid.height_at_opt(x, z));
                let mut base_y = terrain_surface.ok_or_else(|| {
                    dsl_err(format!(
                        "Could not determine bridge deck height at ({x}, {z})"
                    ))
                })?;
                if bridge_surface.is_none() {
                    if let (Some(start_deck_y), Some(end_deck_y)) = (ay, by) {
                        let start_base = start_deck_y.saturating_sub(1);
                        let end_base = end_deck_y.saturating_sub(1);
                        base_y = (start_base as f64 + (end_base as f64 - start_base as f64) * t)
                            .round() as i32;
                    } else if step == 0 {
                        if let Some(deck_y) = ay {
                            base_y = deck_y.saturating_sub(1);
                        }
                    } else if step == steps {
                        if let Some(deck_y) = by {
                            base_y = deck_y.saturating_sub(1);
                        }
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
            let start = centerline
                .first()
                .copied()
                .ok_or_else(|| dsl_err("Bridge centerline is empty"))?;
            let end = centerline
                .last()
                .copied()
                .ok_or_else(|| dsl_err("Bridge centerline is empty"))?;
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

    fn vines<'v>(
        target: Value<'v>,
        #[starlark(default = NoneOr::None)] density: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] max_len: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let d = opt_f64(density, 0.3)?;
        let ml = opt_i32_flex(max_len, 4)?;
        let sd = opt_i32_flex(seed, 17)? as u32;
        with_state(eval, |s| landscape::vines(&mut s.grid, r, d, ml, sd))?;
        Ok(NoneType)
    }
    fn scatter<'v>(
        target: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] density: NoneOr<Value<'v>>,
        #[starlark(default = true)] require_floor: bool,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let r = unpack_region(target, eval.heap())?;
        let d = opt_f64(density, 0.25)?;
        let sd = opt_i32_flex(seed, 31)? as u32;
        try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            landscape::scatter(&mut s.grid, r, &pal, d, require_floor, sd);
            Ok(())
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn tree<'v>(
        x: Value<'v>,
        y: NoneOr<Value<'v>>,
        z: Value<'v>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = "oak_log")] trunk: &str,
        #[starlark(default = "oak_leaves")] leaves: &str,
        #[starlark(default = "oak")] style: &str,
        #[starlark(default = NoneOr::None)] seed: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, zi) = (unpack_i32_flex(x)?, unpack_i32_flex(z)?);
        let yi = opt_i32_none(y)?;
        let hi = opt_i32_flex(h, 7)?.max(5);
        let sd = opt_i32_flex(seed, 7)? as u32;
        with_state(eval, |s| {
            landscape::tree(&mut s.grid, xi, yi, zi, hi, trunk, leaves, style, sd);
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn lamp_post<'v>(
        x: Value<'v>,
        z: Value<'v>,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] h: NoneOr<Value<'v>>,
        #[starlark(default = "spruce_fence")] post: &str,
        #[starlark(default = "tuff_brick_wall")] base: &str,
        #[starlark(default = "lantern")] lantern: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, zi) = (unpack_i32_flex(x)?, unpack_i32_flex(z)?);
        let yi = opt_i32_none(y)?;
        let hi = opt_i32_flex(h, 4)?;
        with_state(eval, |s| {
            landscape::lamp_post(&mut s.grid, xi, zi, yi, hi, post, base, lantern);
        })?;
        Ok(NoneType)
    }
    #[allow(clippy::too_many_arguments)]
    fn prop<'v>(
        x: Value<'v>,
        z: Value<'v>,
        kind: &str,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = "south")] facing: &str,
        #[starlark(default = "spruce")] wood: &str,
        #[starlark(default = "red")] accent: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let (xi, zi) = (unpack_i32_flex(x)?, unpack_i32_flex(z)?);
        let yi = opt_i32_none(y)?;
        let f = parse_facing(facing)?;
        with_state(eval, |s| {
            landscape::prop(&mut s.grid, xi, zi, kind, yi, f, wood, accent);
        })?;
        Ok(NoneType)
    }

    fn build_stairs_between<'v>(
        start_x: Value<'v>,
        start_y: Value<'v>,
        start_z: Value<'v>,
        end_x: Value<'v>,
        end_y: Value<'v>,
        end_z: Value<'v>,
        block: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let start = (
            unpack_i32_flex(start_x)?,
            unpack_i32_flex(start_y)?,
            unpack_i32_flex(start_z)?,
        );
        let end = (
            unpack_i32_flex(end_x)?,
            unpack_i32_flex(end_y)?,
            unpack_i32_flex(end_z)?,
        );
        try_with_state(eval, |s| {
            primitives::build_stairs_between(&mut s.grid, start, end, block)
                .map_err(|e| dsl_err(e.to_string()))
        })?;
        Ok(NoneType)
    }

    fn build_bridge_with_piers<'v>(
        start_x: Value<'v>,
        start_y: Value<'v>,
        start_z: Value<'v>,
        end_x: Value<'v>,
        end_y: Value<'v>,
        end_z: Value<'v>,
        deck_block: &str,
        pier_block: &str,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let start = (
            unpack_i32_flex(start_x)?,
            unpack_i32_flex(start_y)?,
            unpack_i32_flex(start_z)?,
        );
        let end = (
            unpack_i32_flex(end_x)?,
            unpack_i32_flex(end_y)?,
            unpack_i32_flex(end_z)?,
        );
        try_with_state(eval, |s| {
            primitives::build_bridge_with_piers(&mut s.grid, start, end, deck_block, pier_block)
                .map_err(|e| dsl_err(e.to_string()))
        })?;
        Ok(NoneType)
    }

    #[allow(clippy::too_many_arguments)]
    fn planned_road<'v>(
        start_x: Value<'v>,
        start_z: Value<'v>,
        end_x: Value<'v>,
        end_z: Value<'v>,
        width: Value<'v>,
        mat: Value<'v>,
        #[starlark(default = NoneOr::None)] search_margin: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] max_step_up: NoneOr<Value<'v>>,
        #[starlark(default = NoneOr::None)] max_step_down: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<Value<'v>> {
        let start = (unpack_i32_flex(start_x)?, unpack_i32_flex(start_z)?);
        let end = (unpack_i32_flex(end_x)?, unpack_i32_flex(end_z)?);
        let road_width = unpack_i32_flex(width)?.clamp(1, 32);
        let margin = opt_i32_flex(search_margin, 32)?.clamp(4, 256);
        let step_up = opt_i32_flex(max_step_up, 1)?.clamp(0, 1);
        let step_down = opt_i32_flex(max_step_down, 1)?.clamp(0, 1);

        let region = try_with_state(eval, |s| {
            let palette = s.resolve_mat(mat)?;
            let route = primitives::plan_road(&s.grid, start, end, margin, step_up, step_down)
                .map_err(|e| dsl_err(e.to_string()))?;
            primitives::build_road_route(&mut s.grid, &route, road_width, &palette)
                .map_err(|e| dsl_err(e.to_string()))?;
            let region = s.remember_planned_route("planned_road", &route, road_width)?;
            s.logs.push(format!(
                "Road planner: {} points, {} expanded nodes, cost {}",
                route.points.len(),
                route.expanded_nodes,
                route.total_cost,
            ));
            Ok(region)
        })?;
        Ok(alloc_region(eval.heap(), region))
    }

    fn build_road<'v>(
        start_x: Value<'v>,
        start_z: Value<'v>,
        end_x: Value<'v>,
        end_z: Value<'v>,
        width: Value<'v>,
        #[starlark(default = NoneOr::None)] y: NoneOr<Value<'v>>,
        #[starlark(default = true)] follow_terrain: bool,
        mat: Value<'v>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let start = (unpack_i32_flex(start_x)?, unpack_i32_flex(start_z)?);
        let end = (unpack_i32_flex(end_x)?, unpack_i32_flex(end_z)?);
        let w = unpack_i32_flex(width)?.max(1);
        let y_opt = opt_i32_none(y)?;
        try_with_state(eval, |s| {
            let pal = s.resolve_mat(mat)?;
            let has_surface = s.grid.height_at_opt(start.0, start.1).is_some()
                && s.grid.height_at_opt(end.0, end.1).is_some();
            if (follow_terrain || y_opt.is_none()) && has_surface {
                let route = primitives::plan_road(&s.grid, start, end, 32, 1, 1)
                    .map_err(|e| dsl_err(e.to_string()))?;
                primitives::build_road_route(&mut s.grid, &route, w, &pal)
                    .map_err(|e| dsl_err(e.to_string()))?;
                s.remember_planned_route("build_road", &route, w)?;
                s.logs.push(format!(
                    "Road planner: {} points, {} expanded nodes, cost {}",
                    route.points.len(),
                    route.expanded_nodes,
                    route.total_cost,
                ));
            } else {
                primitives::build_road(&mut s.grid, start, end, w, y_opt, follow_terrain, &pal)
                    .map_err(|e| dsl_err(e.to_string()))?;
                let route_points = [start, end];
                s.remember_route("build_road", &route_points, w as f64, y_opt)?;
            }
            Ok(())
        })?;
        Ok(NoneType)
    }

    fn build_path<'v>(
        points: Value<'v>,
        block: &str,
        #[starlark(default = NoneOr::None)] max_step: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let pts = unpack_points_2d(points, eval.heap())?;
        let ms = opt_i32_flex(max_step, 2)?.max(1);
        try_with_state(eval, |s| {
            primitives::build_path(&mut s.grid, &pts, block, ms)
                .map_err(|e| dsl_err(e.to_string()))?;
            s.remember_route("build_path", &pts, 1.0, None)?;
            Ok(())
        })?;
        Ok(NoneType)
    }

    fn level_area<'v>(
        x: Value<'v>,
        z: Value<'v>,
        w: Value<'v>,
        d: Value<'v>,
        target_y: Value<'v>,
        fill_block: &str,
        #[starlark(default = NoneOr::None)] max_delta: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_>,
    ) -> starlark::Result<NoneType> {
        let xi = unpack_i32_flex(x)?;
        let zi = unpack_i32_flex(z)?;
        let wi = unpack_i32_flex(w)?;
        let di = unpack_i32_flex(d)?;
        let ty = unpack_i32_flex(target_y)?;
        let md = opt_i32_flex(max_delta, 4)?;
        let reg = checked_region(xi, ty, zi, wi, 1, di)?;
        try_with_state(eval, |s| {
            primitives::level_area(&mut s.grid, reg, ty, fill_block, md)
                .map_err(|e| dsl_err(e.to_string()))
        })?;
        Ok(NoneType)
    }
}

#[cfg(test)]
mod dsl_road_integration_tests {
    use std::collections::BTreeMap;

    use super::eval_script;

    fn snapshot_grid(grid: &crate::core::voxel::VoxelGrid) -> BTreeMap<(i32, i32, i32), String> {
        let mut snap = BTreeMap::new();
        grid.for_each_block(|x, y, z, name| {
            snap.insert((x, y, z), name.to_string());
        });
        snap
    }

    #[test]
    fn eval_script_builds_chamfered_crossroad_and_valid_graph() {
        let script = r#"
for z in range(-12, 13):
    for x in range(-12, 13):
        set_block(x, 0, z, "grass_block")

planned_road(-10, 0, 10, 0, 3, "cobblestone")
planned_road(0, -10, 0, 10, 3, "cobblestone")
"#;
        let output = eval_script(script, None).unwrap();
        assert_eq!(output.grid.get(-2, 1, -2), "minecraft:cobblestone");
        assert_eq!(output.grid.get(2, 1, -2), "minecraft:cobblestone");
        assert_eq!(output.grid.get(-2, 1, 2), "minecraft:cobblestone");
        assert_eq!(output.grid.get(2, 1, 2), "minecraft:cobblestone");
        assert!(
            output
                .logs
                .iter()
                .any(|line| line.contains("Road geometry: 1 crossroads"))
        );
    }

    #[test]
    fn eval_script_is_deterministic_across_repeated_runs() {
        let script = r#"
for z in range(-12, 13):
    for x in range(-12, 13):
        set_block(x, 0, z, "grass_block")

planned_road(-10, 0, 10, 0, 3, "stone_bricks")
planned_road(0, 0, 8, 8, 3, "cobblestone")
"#;
        let first = eval_script(script, None).unwrap();
        let second = eval_script(script, None).unwrap();
        assert_eq!(first.grid.block_count(), second.grid.block_count());
        assert_eq!(snapshot_grid(&first.grid), snapshot_grid(&second.grid));
        assert_eq!(first.logs, second.logs);
    }

    #[test]
    fn eval_script_gravel_road_does_not_drift_upward() {
        let script = r#"
for z in range(-4, 5):
    for x in range(-8, 9):
        set_block(x, 0, z, "grass_block")

planned_road(-6, 0, 6, 0, 3, "gravel")
"#;
        let output = eval_script(script, None).unwrap();
        assert_eq!(output.grid.get(0, 1, 0), "minecraft:gravel");
        assert!(output.grid.is_air(0, 2, 0));
    }

    #[test]
    fn eval_script_diagonal_planned_road_is_smooth_and_connected() {
        let script = r#"
for z in range(-2, 11):
    for x in range(-2, 11):
        set_block(x, 0, z, "grass_block")

planned_road(0, 0, 8, 8, 2, "cobblestone")
"#;
        let output = eval_script(script, None).unwrap();
        assert_eq!(output.grid.get(4, 1, 4), "minecraft:cobblestone");
        assert!(
            output.grid.get(4, 1, 3) == "minecraft:cobblestone"
                || output.grid.get(3, 1, 4) == "minecraft:cobblestone"
        );
    }

    #[test]
    fn eval_script_path_does_not_get_floating_cobblestone_blobs() {
        let script = r#"
for z in range(-8, 9):
    for x in range(-12, 13):
        set_block(x, 0, z, "grass_block")

path([(-10, 0), (-4, 4), (4, -4), (10, 0)], width=3.0, mat="cobblestone", seed=7)
"#;
        let output = eval_script(script, None).unwrap();
        assert!(output.grid.is_air(-4, 1, 4));
        assert!(output.grid.is_air(4, 1, -4));
        assert!(output.logs.iter().any(|line| line.contains(
            "Road geometry: 0 crossroads, 0 T-junctions, 0 Y-junctions, 0 merges, 0 turns smoothed"
        )));
    }

    #[test]
    fn relative_layout_and_clearance() {
        let code = r#"
r = region(-10,3,-8,6,5,4)
for side, expected in [("north",(-7,4,-10)),("south",(-7,4,-3)),("west",(-12,4,-6)),("east",(-3,4,-6))]:
    if wall_point(r,side,offset=1,out=2,rise=1) != expected:
        fail(side)
a = region(-3,20,-7,3,1,1)
if footprints_overlap(r,a,gap=1) or not footprints_overlap(r,a,gap=2):
    fail("gap")
if not space_free(a):
    fail("empty")
set_block(-1,20,-7,"stone")
if space_free(a):
    fail("occupied")
"#;
        eval_script(code, None).unwrap();
        assert!(eval_script("wall_point(region(0,0,0,3,3,3),'north',offset=2)", None).is_err());
    }

    #[test]
    fn frostfall_scene() {
        let out = eval_script(crate::script::prompt::DEFAULT_SCRIPT, None).unwrap();
        assert!(
            out.validation_errors.is_empty(),
            "{:?}",
            out.validation_errors
        );
        for x in [-4, 4] {
            assert!(out.grid.is_air(x, 3, 6) && out.grid.is_air(x, 4, 6));
        }
        for z in 13..=17 {
            assert!(out.grid.is_air(0, 3, z) && out.grid.is_air(0, 4, z));
        }
        for id in [
            "ice_crystal",
            "snow",
            "waxed_oxidized_copper_lantern",
            "poplar_log",
            "calcite_pillar",
        ] {
            assert!(
                out.grid
                    .cells
                    .values()
                    .any(
                        |&v| crate::core::voxel::base_block_id(out.grid.block_name(v))
                            == format!("minecraft:{id}")
                    ),
                "{id}"
            );
        }
    }

    #[test]
    fn riverside_scene() {
        let out = eval_script(crate::script::prompt::RIVERSIDE_SCRIPT, None).unwrap();
        assert!(out.grid.cells.len() > 30000);
        assert_eq!(out.grid.bounds().unwrap().width(), 69);
        assert_eq!(out.grid.get(-10, 3, 22), "minecraft:water");
        let grid = &out.grid;
        assert!(grid.get(15, 5, -10).contains("spruce_door"));
        for z in -9..=-8 {
            assert!(grid.is_air(15, 5, z) && grid.is_air(15, 6, z));
        }
        // A ladder needs a continuous solid back and a hole through the top deck.
        for y in 5..=17 {
            assert!(grid.get(15, y, -15).contains("ladder"), "ladder at {y}");
            let back = grid.get(15, y, -16);
            assert!(!grid.is_air(15, y, -16) && !back.contains("bars"), "{back}");
        }
        for z in 0..=16 {
            let deck = (1..=5)
                .rev()
                .find(|&y| grid.get(0, y, z).contains("spruce_"))
                .unwrap();
            assert!(
                grid.is_air(0, deck + 1, z) && grid.is_air(0, deck + 2, z),
                "bridge at {z}"
            );
        }
        assert!(
            out.validation_errors.is_empty(),
            "{:?}",
            out.validation_errors
        );
    }

    #[test]
    fn houses_all_facings() {
        for facing in ["north", "south", "east", "west"] {
            for (w, d, floors, style) in
                [(9, 9, 3, "gable"), (12, 15, 2, "hip"), (13, 11, 1, "gable")]
            {
                let code = format!(
                    r#"
fill_box(-16,0,-16,32,1,32,"grass_block")
house(-8,-8,{w},{d},{floors},"{facing}",style="{style}")
"#
                );
                let out = eval_script(&code, None).unwrap();
                assert!(
                    out.validation_errors.is_empty(),
                    "{code} {:?}",
                    out.validation_errors
                );
                assert_eq!(out.grid.door_cells().len(), 1);
                assert_eq!(out.grid.stairwell_cells().len(), (floors - 1) * 4);
            }
        }
    }

    #[test]
    fn rejects_invalid_generated_inputs() {
        for (code, message) in [
            (r#"terrain(0,0,999999,999999)"#, "Invalid size"),
            (r#"fill_box(0,0,0,-1,2,3,"stone")"#, "Invalid size"),
            (r#"set_block(0,1,0,"@pal:8")"#, "Unknown palette"),
            (r#"path([(0,1,2),(4,1,6)])"#, "without a Y"),
            (r#"river([(0,1)])"#, "at least two"),
            (r#"house(0,0)"#, "No dry"),
        ] {
            let error = eval_script(code, None).err().unwrap();
            assert!(error.contains(message), "{error}");
        }
    }

    #[test]
    fn site_search_avoids_water_and_existing_houses() {
        let code = r#"
fill_box(-30,0,-20,60,1,40,"grass_block")
set_block(0,1,0,"water")
lot = find_site(-4,-4,9,9,search=10)
house(lot.min_x,lot.min_z,9,9)
house(-4,-4,9,9,search=20)
"#;
        let a = eval_script(code, None).unwrap();
        let b = eval_script(code, None).unwrap();
        assert_eq!(a.grid.door_cells().len(), 2);
        assert_eq!(a.grid.get(0, 1, 0), "minecraft:water");
        assert_eq!(snapshot_grid(&a.grid), snapshot_grid(&b.grid));
    }

    #[test]
    fn village_example() {
        let out = eval_script(crate::script::prompt::VILLAGE_SCRIPT, None).unwrap();
        assert!(
            out.validation_errors.is_empty(),
            "{:?}",
            out.validation_errors
        );
        assert_eq!(out.grid.door_cells().len(), 3);
        assert_eq!(out.grid.get(0, 3, 0), "minecraft:water");
        for x in [-13, 13] {
            assert!(out.grid.get(x, 3, 5).contains("barrel"));
        }
        for (x, z) in [(0, 4), (0, -4), (-4, 0), (4, 0)] {
            assert!(
                out.grid.is_air(x, 3, z) && out.grid.is_air(x, 4, z),
                "well path {x},{z}"
            );
        }
        assert!(
            out.logs
                .iter()
                .any(|s| s == "Existing doorstep connections: 3"),
            "{:?}",
            out.logs
        );
    }

    #[test]
    fn decor_and_supports_survive_postprocessing() {
        let out = eval_script(
            r#"
fill_box(0,0,0,11,1,11,"grass_block")
set_block(0,6,0,"stone")
icicle(0,6,0,4)
set_block(4,6,4,"calcite")
pendant(4,6,4,metal="copper")
ice_crystal(4,6,4,"north")
set_block(6,5,6,"sea_lantern")
set_block(8,5,8,"chain")
set_block(10,1,10,"wildflowers")
snow_cover(region(0,0,0,11,1,11),density=1)
"#,
            None,
        )
        .unwrap();
        let g = out.grid;
        assert!(
            out.validation_errors.is_empty(),
            "{:?}",
            out.validation_errors
        );
        for (dy, part) in ["base", "middle", "frustum", "tip"].iter().enumerate() {
            assert!(g.get(0, 5 - dy as i32, 0).contains(part));
        }
        assert_eq!(g.get(8, 5, 8), "minecraft:iron_chain");
        assert_eq!(g.get(10, 1, 10), "minecraft:wildflowers");
        assert_eq!(g.get(6, 5, 6), "minecraft:sea_lantern");
        assert!(g.is_air(4, 1, 4));
        assert!(g.get(3, 1, 3).contains("layers="));
        assert!(g.get(3, 0, 3).contains("snowy=true"));
        assert_eq!(g.get(4, 6, 3), "minecraft:ice_crystal[facing=north]");
        assert_eq!(
            g.get(4, 4, 4),
            "minecraft:waxed_copper_lantern[hanging=true]"
        );
    }

    #[test]
    fn decor_rejects_obstructions_and_missing_anchors() {
        for code in [
            "ice_crystal(0,0,0)",
            "set_block(0,4,0,'stone')\nset_block(0,2,0,'glass')\npendant(0,4,0)",
            "set_block(0,4,0,'stone')\nicicle(0,4,0,9)",
        ] {
            assert!(eval_script(code, None).is_err());
        }
    }

    #[test]
    fn registry_checks_only_final_states() {
        let out=eval_script("set_block(0,0,0,'oops')\nset_block(0,0,0,'calcite')\nset_block(1,0,0,'snow[layers=11]')",None).unwrap();
        assert_eq!(out.validation_errors.len(), 1);
        assert!(out.validation_errors[0].contains("layers=11"));
    }

    #[test]
    fn lost_crystal_anchor_is_reported() {
        let out = eval_script(
            "set_block(0,0,0,'stone')\nice_crystal(0,0,0)\nclear_box(0,0,0,1,1,1)",
            None,
        )
        .unwrap();
        assert!(
            out.validation_errors
                .iter()
                .any(|e| e.contains("has no support"))
        );
    }
}
