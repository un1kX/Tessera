//! Deterministic spatial registry for semantic build objects.
//!
//! This module is intentionally in f `VoxelGrid` in the first
//! iteration. It can be wired into `BuildState` and the DSL without changing
//! existing voxel-writing functions.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::fmt;

/// Stable identifier assigned to a registered scene object.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ObjectId(u64);

impl ObjectId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Inclusive, axis-aligned bounds in block coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bounds {
    pub min_x: i32,
    pub min_y: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_y: i32,
    pub max_z: i32,
}

impl Bounds {
    /// Creates bounds from two corners, normalizing their order.
    pub const fn new(a: (i32, i32, i32), b: (i32, i32, i32)) -> Self {
        Self {
            min_x: if a.0 < b.0 { a.0 } else { b.0 },
            min_y: if a.1 < b.1 { a.1 } else { b.1 },
            min_z: if a.2 < b.2 { a.2 } else { b.2 },
            max_x: if a.0 > b.0 { a.0 } else { b.0 },
            max_y: if a.1 > b.1 { a.1 } else { b.1 },
            max_z: if a.2 > b.2 { a.2 } else { b.2 },
        }
    }

    pub const fn from_min_max(
        min_x: i32,
        min_y: i32,
        min_z: i32,
        max_x: i32,
        max_y: i32,
        max_z: i32,
    ) -> Self {
        Self::new((min_x, min_y, min_z), (max_x, max_y, max_z))
    }

    pub const fn contains_point(self, point: (i32, i32, i32)) -> bool {
        point.0 >= self.min_x
            && point.0 <= self.max_x
            && point.1 >= self.min_y
            && point.1 <= self.max_y
            && point.2 >= self.min_z
            && point.2 <= self.max_z
    }

    pub const fn contains(self, other: Self) -> bool {
        other.min_x >= self.min_x
            && other.max_x <= self.max_x
            && other.min_y >= self.min_y
            && other.max_y <= self.max_y
            && other.min_z >= self.min_z
            && other.max_z <= self.max_z
    }

    /// Touching faces, edges, and corners count as an intersection.
    pub const fn intersects(self, other: Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_y <= other.max_y
            && self.max_y >= other.min_y
            && self.min_z <= other.max_z
            && self.max_z >= other.min_z
    }

    pub const fn width(self) -> u64 {
        (self.max_x as i64 - self.min_x as i64 + 1) as u64
    }

    pub const fn height(self) -> u64 {
        (self.max_y as i64 - self.min_y as i64 + 1) as u64
    }

    pub const fn depth(self) -> u64 {
        (self.max_z as i64 - self.min_z as i64 + 1) as u64
    }

    pub const fn volume(self) -> u128 {
        self.width() as u128 * self.height() as u128 * self.depth() as u128
    }

    fn chunk_range(self) -> (i32, i32, i32, i32) {
        (
            self.min_x.div_euclid(CHUNK_SIZE),
            self.max_x.div_euclid(CHUNK_SIZE),
            self.min_z.div_euclid(CHUNK_SIZE),
            self.max_z.div_euclid(CHUNK_SIZE),
        )
    }

    fn chunk_count(self) -> u128 {
        let (min_cx, max_cx, min_cz, max_cz) = self.chunk_range();
        let width = (max_cx as i64 - min_cx as i64 + 1) as u128;
        let depth = (max_cz as i64 - min_cz as i64 + 1) as u128;
        width * depth
    }
}

/// Semantic object stored in the scene registry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpatialObject {
    pub id: ObjectId,
    pub name: String,
    pub kind: String,
    pub bounds: Bounds,
    pub parent: Option<ObjectId>,
    pub tags: BTreeSet<String>,
}

/// Errors returned by [`SpatialMemory`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpatialError {
    EmptyName,
    EmptyKind,
    ParentNotFound(ObjectId),
    ObjectNotFound(ObjectId),
}

impl fmt::Display for SpatialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "spatial object name cannot be empty"),
            Self::EmptyKind => write!(f, "spatial object kind cannot be empty"),
            Self::ParentNotFound(id) => write!(f, "parent object {} does not exist", id.get()),
            Self::ObjectNotFound(id) => write!(f, "spatial object {} does not exist", id.get()),
        }
    }
}

impl Error for SpatialError {}

const CHUNK_SIZE: i32 = 16;
/// Avoid allocating an excessive number of index entries for a single object.
const MAX_INDEXED_CHUNKS_PER_OBJECT: u128 = 4_096;
/// Very large queries fall back to scanning the object table.
const MAX_QUERY_CHUNKS: u128 = 65_536;

/// Scene-level memory with a deterministic object table and a 16x16 XZ index.
///
/// Negative block coordinates are handled with `div_euclid`, so chunk `-1`
/// correctly contains coordinates `-16 ... =-1`.
#[derive(Clone, Debug, Default)]
pub struct SpatialMemory {
    next_id: u64,
    objects: BTreeMap<ObjectId, SpatialObject>,
    chunk_index: HashMap<(i32, i32), BTreeSet<ObjectId>>,
    oversized_objects: BTreeSet<ObjectId>,
}

impl SpatialMemory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    pub fn get(&self, id: ObjectId) -> Option<&SpatialObject> {
        self.objects.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SpatialObject> {
        self.objects.values()
    }

    /// Registers an object and indexes its bounds.
    pub fn register<N, K, I, T>(
        &mut self,
        name: N,
        kind: K,
        bounds: Bounds,
        parent: Option<ObjectId>,
        tags: I,
    ) -> Result<ObjectId, SpatialError>
    where
        N: Into<String>,
        K: Into<String>,
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        let name = name.into();
        let kind = kind.into();
        if name.trim().is_empty() {
            return Err(SpatialError::EmptyName);
        }
        if kind.trim().is_empty() {
            return Err(SpatialError::EmptyKind);
        }
        if let Some(parent_id) = parent {
            if !self.objects.contains_key(&parent_id) {
                return Err(SpatialError::ParentNotFound(parent_id));
            }
        }

        let id = ObjectId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .expect("spatial object id overflow");

        let object = SpatialObject {
            id,
            name: name.trim().to_owned(),
            kind: kind.trim().to_owned(),
            bounds,
            parent,
            tags: tags
                .into_iter()
                .map(Into::into)
                .map(|tag: String| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect(),
        };

        self.objects.insert(id, object);
        self.add_to_index(id, bounds);
        Ok(id)
    }

    /// Changes an object's bounds and updates the spatial index atomically.
    pub fn update_bounds(&mut self, id: ObjectId, bounds: Bounds) -> Result<(), SpatialError> {
        let old_bounds = self
            .objects
            .get(&id)
            .map(|object| object.bounds)
            .ok_or(SpatialError::ObjectNotFound(id))?;

        self.remove_from_index(id, old_bounds);
        if let Some(object) = self.objects.get_mut(&id) {
            object.bounds = bounds;
        }
        self.add_to_index(id, bounds);
        Ok(())
    }

    /// Removes an object, detaches its children, and clears its index entries.
    pub fn remove(&mut self, id: ObjectId) -> Option<SpatialObject> {
        let object = self.objects.remove(&id)?;
        self.remove_from_index(id, object.bounds);

        for child in self.objects.values_mut() {
            if child.parent == Some(id) {
                child.parent = None;
            }
        }

        Some(object)
    }

    pub fn clear(&mut self) {
        self.objects.clear();
        self.chunk_index.clear();
        self.oversized_objects.clear();
        // Keep IDs monotonic even after clear, so stale handles are never reused.
    }

    /// Returns IDs of all objects intersecting `bounds`, in stable ID order.
    pub fn query_ids(&self, bounds: Bounds) -> Vec<ObjectId> {
        let mut candidates = BTreeSet::new();

        if bounds.chunk_count() > MAX_QUERY_CHUNKS {
            return self
                .objects
                .values()
                .filter(|object| object.bounds.intersects(bounds))
                .map(|object| object.id)
                .collect();
        }

        candidates.extend(self.oversized_objects.iter().copied());
        let (min_cx, max_cx, min_cz, max_cz) = bounds.chunk_range();
        for chunk_x in min_cx..=max_cx {
            for chunk_z in min_cz..=max_cz {
                if let Some(ids) = self.chunk_index.get(&(chunk_x, chunk_z)) {
                    candidates.extend(ids.iter().copied());
                }
            }
        }

        candidates
            .into_iter()
            .filter(|id| {
                self.objects
                    .get(id)
                    .is_some_and(|object| object.bounds.intersects(bounds))
            })
            .collect()
    }

    pub fn query(&self, bounds: Bounds) -> Vec<&SpatialObject> {
        self.query_ids(bounds)
            .into_iter()
            .filter_map(|id| self.objects.get(&id))
            .collect()
    }

    /// Returns intersecting objects except the optional object ID.
    pub fn overlaps(&self, bounds: Bounds, ignore: Option<ObjectId>) -> Vec<ObjectId> {
        self.query_ids(bounds)
            .into_iter()
            .filter(|id| Some(*id) != ignore)
            .collect()
    }

    pub fn find_by_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a SpatialObject> + 'a {
        self.objects
            .values()
            .filter(move |object| object.tags.contains(tag))
    }

    /// Checks that every object appears in exactly the expected index location.
    /// Useful in tests and debug assertions after more complex edits.
    pub fn validate_index(&self) -> bool {
        let mut expected_index: HashMap<(i32, i32), BTreeSet<ObjectId>> = HashMap::new();
        let mut expected_oversized = BTreeSet::new();

        for object in self.objects.values() {
            if object.bounds.chunk_count() > MAX_INDEXED_CHUNKS_PER_OBJECT {
                expected_oversized.insert(object.id);
                continue;
            }

            let (min_cx, max_cx, min_cz, max_cz) = object.bounds.chunk_range();
            for chunk_x in min_cx..=max_cx {
                for chunk_z in min_cz..=max_cz {
                    expected_index
                        .entry((chunk_x, chunk_z))
                        .or_default()
                        .insert(object.id);
                }
            }
        }

        expected_index == self.chunk_index && expected_oversized == self.oversized_objects
    }

    fn add_to_index(&mut self, id: ObjectId, bounds: Bounds) {
        if bounds.chunk_count() > MAX_INDEXED_CHUNKS_PER_OBJECT {
            self.oversized_objects.insert(id);
            return;
        }

        let (min_cx, max_cx, min_cz, max_cz) = bounds.chunk_range();
        for chunk_x in min_cx..=max_cx {
            for chunk_z in min_cz..=max_cz {
                self.chunk_index
                    .entry((chunk_x, chunk_z))
                    .or_default()
                    .insert(id);
            }
        }
    }

    fn remove_from_index(&mut self, id: ObjectId, bounds: Bounds) {
        if self.oversized_objects.remove(&id) {
            return;
        }

        let (min_cx, max_cx, min_cz, max_cz) = bounds.chunk_range();
        for chunk_x in min_cx..=max_cx {
            for chunk_z in min_cz..=max_cz {
                let key = (chunk_x, chunk_z);
                let remove_chunk = if let Some(ids) = self.chunk_index.get_mut(&key) {
                    ids.remove(&id);
                    ids.is_empty()
                } else {
                    false
                };
                if remove_chunk {
                    self.chunk_index.remove(&key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, ObjectId, SpatialError, SpatialMemory};

    fn bounds(min: (i32, i32, i32), max: (i32, i32, i32)) -> Bounds {
        Bounds::new(min, max)
    }

    #[test]
    fn bounds_normalize_corners_and_include_edges() {
        let area = bounds((5, 4, 3), (-2, -1, -6));
        assert_eq!(area.min_x, -2);
        assert_eq!(area.max_z, 3);
        assert!(area.contains_point((-2, -1, -6)));
        assert!(area.intersects(bounds((5, 4, 3), (8, 8, 8))));
    }

    #[test]
    fn query_works_across_negative_chunk_coordinates() {
        let mut memory = SpatialMemory::new();
        let id = memory
            .register(
                "west hut",
                "house",
                bounds((-20, 0, -20), (-2, 8, -2)),
                None,
                ["building"],
            )
            .unwrap();

        assert_eq!(
            memory.query_ids(bounds((-16, 0, -16), (-1, 8, -1))),
            vec![id]
        );
        assert!(memory.validate_index());
    }

    #[test]
    fn update_bounds_moves_object_between_index_cells() {
        let mut memory = SpatialMemory::new();
        let id = memory
            .register(
                "path",
                "road",
                bounds((0, 0, 0), (3, 0, 3)),
                None,
                ["route"],
            )
            .unwrap();

        memory
            .update_bounds(id, bounds((64, 0, 64), (70, 0, 70)))
            .unwrap();
        assert!(memory.query_ids(bounds((0, 0, 0), (3, 0, 3))).is_empty());
        assert_eq!(memory.query_ids(bounds((64, 0, 64), (70, 0, 70))), vec![id]);
        assert!(memory.validate_index());
    }

    #[test]
    fn removing_parent_detaches_children() {
        let mut memory = SpatialMemory::new();
        let parent = memory
            .register(
                "house",
                "building",
                bounds((0, 0, 0), (10, 8, 10)),
                None,
                ["building"],
            )
            .unwrap();
        let child = memory
            .register(
                "kitchen",
                "room",
                bounds((1, 1, 1), (4, 4, 4)),
                Some(parent),
                ["interior"],
            )
            .unwrap();

        assert!(memory.remove(parent).is_some());
        assert_eq!(memory.get(child).unwrap().parent, None);
        assert!(memory.validate_index());
    }

    #[test]
    fn oversized_objects_are_still_found_by_queries() {
        let mut memory = SpatialMemory::new();
        let id = memory
            .register(
                "large terrain region",
                "terrain",
                bounds((-10_000, -64, -10_000), (10_000, 320, 10_000)),
                None,
                ["terrain"],
            )
            .unwrap();

        assert_eq!(memory.query_ids(bounds((0, 0, 0), (1, 1, 1))), vec![id]);
        assert!(memory.validate_index());
    }

    #[test]
    fn rejects_missing_parent_and_empty_names() {
        let mut memory = SpatialMemory::new();
        assert_eq!(
            memory.register(
                "child",
                "room",
                bounds((0, 0, 0), (1, 1, 1)),
                Some(ObjectId(99)),
                [] as [&str; 0]
            ),
            Err(SpatialError::ParentNotFound(ObjectId(99)))
        );
        assert_eq!(
            memory.register(
                "  ",
                "room",
                bounds((0, 0, 0), (1, 1, 1)),
                None,
                [] as [&str; 0]
            ),
            Err(SpatialError::EmptyName)
        );
    }
}
