//! Deterministic graph of semantic connection points between scene objects.
//!
//! Ports belong to objects registered in `SpatialMemory`. This module stays
//! in f the voxel grid: it describes logical connectivity, not
//! the blocks used to render that connectivity.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::core::spatial::ObjectId;
use crate::core::voxel::Facing;

/// Stable identifier assigned to a connection port.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PortId(u64);

impl PortId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Stable identifier assigned to a graph edge.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ConnectionId(u64);

impl ConnectionId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A named connection point owned by a semantic scene object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Port {
    pub id: PortId,
    pub object: ObjectId,
    pub name: String,
    pub position: (i32, i32, i32),
    pub facing: Option<Facing>,
    pub kind: String,
    /// Clear width in blocks. Zero-width ports are invalid.
    pub width: u16,
    pub tags: BTreeSet<String>,
}

/// An undirected logical link between two ports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Connection {
    pub id: ConnectionId,
    pub from: PortId,
    pub to: PortId,
    pub kind: String,
    pub tags: BTreeSet<String>,
}

/// Errors returned by [`ConnectionGraph`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConnectionError {
    EmptyPortName,
    EmptyPortKind,
    EmptyConnectionKind,
    ZeroPortWidth,
    DuplicatePortName { object: ObjectId, name: String },
    PortNotFound(PortId),
    SamePort(PortId),
    DuplicateConnection { a: PortId, b: PortId, kind: String },
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPortName => write!(f, "connection port name cannot be empty"),
            Self::EmptyPortKind => write!(f, "connection port kind cannot be empty"),
            Self::EmptyConnectionKind => write!(f, "connection kind cannot be empty"),
            Self::ZeroPortWidth => write!(f, "connection port width must be at least one block"),
            Self::DuplicatePortName { object, name } => write!(
                f,
                "object {} already has a port named '{name}'",
                object.get()
            ),
            Self::PortNotFound(id) => write!(f, "connection port {} does not exist", id.get()),
            Self::SamePort(id) => write!(f, "cannot connect port {} to itself", id.get()),
            Self::DuplicateConnection { a, b, kind } => write!(
                f,
                "ports {} and {} already have a connection of kind '{kind}'",
                a.get(),
                b.get()
            ),
        }
    }
}

impl Error for ConnectionError {}

/// Deterministic semantic connection graph.
///
/// The graph does not own scene objects. Callers must verify that an
/// `ObjectId` exists in `SpatialMemory` before adding a port. Object and port
/// IDs are monotonic and are not reused after removals.
#[derive(Clone, Debug, Default)]
pub struct ConnectionGraph {
    next_port_id: u64,
    next_connection_id: u64,
    ports: BTreeMap<PortId, Port>,
    connections: BTreeMap<ConnectionId, Connection>,
    ports_by_object: BTreeMap<ObjectId, BTreeSet<PortId>>,
    connections_by_port: BTreeMap<PortId, BTreeSet<ConnectionId>>,
    pair_index: BTreeMap<(PortId, PortId, String), ConnectionId>,
}

impl ConnectionGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn port_count(&self) -> usize {
        self.ports.len()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ports.is_empty() && self.connections.is_empty()
    }

    pub fn get_port(&self, id: PortId) -> Option<&Port> {
        self.ports.get(&id)
    }

    /// Updates the world-space position of an existing port without changing graph indexes.
    pub fn set_port_position(
        &mut self,
        id: PortId,
        position: (i32, i32, i32),
    ) -> Result<(), ConnectionError> {
        let port = self
            .ports
            .get_mut(&id)
            .ok_or(ConnectionError::PortNotFound(id))?;
        port.position = position;
        Ok(())
    }

    pub fn get_connection(&self, id: ConnectionId) -> Option<&Connection> {
        self.connections.get(&id)
    }

    pub fn ports(&self) -> impl Iterator<Item = &Port> {
        self.ports.values()
    }

    pub fn connections(&self) -> impl Iterator<Item = &Connection> {
        self.connections.values()
    }

    /// Adds a named port to an already registered scene object.
    pub fn add_port<N, K, I, T>(
        &mut self,
        object: ObjectId,
        name: N,
        position: (i32, i32, i32),
        facing: Option<Facing>,
        kind: K,
        width: u16,
        tags: I,
    ) -> Result<PortId, ConnectionError>
    where
        N: Into<String>,
        K: Into<String>,
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        let name = name.into();
        let kind = kind.into();
        let name = name.trim().to_owned();
        let kind = kind.trim().to_owned();

        if name.is_empty() {
            return Err(ConnectionError::EmptyPortName);
        }
        if kind.is_empty() {
            return Err(ConnectionError::EmptyPortKind);
        }
        if width == 0 {
            return Err(ConnectionError::ZeroPortWidth);
        }
        if self
            .ports_by_object
            .get(&object)
            .into_iter()
            .flatten()
            .filter_map(|id| self.ports.get(id))
            .any(|port| port.name == name)
        {
            return Err(ConnectionError::DuplicatePortName { object, name });
        }

        let id = PortId(self.next_port_id);
        self.next_port_id = self
            .next_port_id
            .checked_add(1)
            .expect("connection port id overflow");

        let port = Port {
            id,
            object,
            name,
            position,
            facing,
            kind,
            width,
            tags: tags
                .into_iter()
                .map(Into::into)
                .map(|tag: String| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect(),
        };

        self.ports.insert(id, port);
        self.ports_by_object.entry(object).or_default().insert(id);
        self.connections_by_port.entry(id).or_default();
        Ok(id)
    }

    /// Connects two distinct ports. Connections are undirected; duplicate
    /// edges with the same endpoints and kind are rejected.
    pub fn connect<A, T>(
        &mut self,
        from: PortId,
        to: PortId,
        kind: A,
        tags: T,
    ) -> Result<ConnectionId, ConnectionError>
    where
        A: Into<String>,
        T: IntoIterator,
        T::Item: Into<String>,
    {
        if !self.ports.contains_key(&from) {
            return Err(ConnectionError::PortNotFound(from));
        }
        if !self.ports.contains_key(&to) {
            return Err(ConnectionError::PortNotFound(to));
        }
        if from == to {
            return Err(ConnectionError::SamePort(from));
        }

        let kind = kind.into().trim().to_owned();
        if kind.is_empty() {
            return Err(ConnectionError::EmptyConnectionKind);
        }

        let (a, b) = ordered_pair(from, to);
        let key = (a, b, kind.clone());
        if self.pair_index.contains_key(&key) {
            return Err(ConnectionError::DuplicateConnection { a, b, kind });
        }

        let id = ConnectionId(self.next_connection_id);
        self.next_connection_id = self
            .next_connection_id
            .checked_add(1)
            .expect("connection id overflow");

        let connection = Connection {
            id,
            from,
            to,
            kind: kind.clone(),
            tags: tags
                .into_iter()
                .map(Into::into)
                .map(|tag: String| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect(),
        };

        self.connections.insert(id, connection);
        self.connections_by_port.entry(from).or_default().insert(id);
        self.connections_by_port.entry(to).or_default().insert(id);
        self.pair_index.insert(key, id);
        Ok(id)
    }

    /// Returns all ports owned by an object in stable ID order.
    pub fn ports_for_object(&self, object: ObjectId) -> Vec<&Port> {
        self.ports_by_object
            .get(&object)
            .into_iter()
            .flatten()
            .filter_map(|id| self.ports.get(id))
            .collect()
    }

    /// Returns all connections incident to a port in stable ID order.
    pub fn connections_for_port(&self, port: PortId) -> Vec<&Connection> {
        self.connections_by_port
            .get(&port)
            .into_iter()
            .flatten()
            .filter_map(|id| self.connections.get(id))
            .collect()
    }

    /// Returns the distinct ports directly connected to `port`.
    pub fn connected_ports(&self, port: PortId) -> Vec<&Port> {
        let mut result = BTreeSet::new();
        for connection in self.connections_for_port(port) {
            let other = if connection.from == port {
                connection.to
            } else {
                connection.from
            };
            result.insert(other);
        }
        result
            .into_iter()
            .filter_map(|id| self.ports.get(&id))
            .collect()
    }

    /// Returns distinct objects directly connected to `object`.
    pub fn connected_objects(&self, object: ObjectId) -> BTreeSet<ObjectId> {
        let mut result = BTreeSet::new();
        for port in self.ports_for_object(object) {
            for connected in self.connected_ports(port.id) {
                if connected.object != object {
                    result.insert(connected.object);
                }
            }
        }
        result
    }

    /// Removes a port and every connection incident to it.
    pub fn remove_port(&mut self, id: PortId) -> Option<Port> {
        let port = self.ports.remove(&id)?;
        let incident: Vec<ConnectionId> = self
            .connections_by_port
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .collect();

        for connection_id in incident {
            self.remove_connection(connection_id);
        }

        let remove_owner_entry = if let Some(ids) = self.ports_by_object.get_mut(&port.object) {
            ids.remove(&id);
            ids.is_empty()
        } else {
            false
        };
        if remove_owner_entry {
            self.ports_by_object.remove(&port.object);
        }
        Some(port)
    }

    /// Removes every port owned by an object and all incident connections.
    /// Returns the number of removed ports.
    pub fn remove_object(&mut self, object: ObjectId) -> usize {
        let ids: Vec<PortId> = self
            .ports_by_object
            .get(&object)
            .map(|ids| ids.iter().copied().collect())
            .unwrap_or_default();
        for id in &ids {
            self.remove_port(*id);
        }
        ids.len()
    }

    /// Removes all graph data while keeping IDs monotonic.
    pub fn clear(&mut self) {
        self.ports.clear();
        self.connections.clear();
        self.ports_by_object.clear();
        self.connections_by_port.clear();
        self.pair_index.clear();
    }

    /// Checks that reverse indexes and the endpoint-pair index match the data.
    pub fn validate_index(&self) -> bool {
        let mut expected_ports_by_object: BTreeMap<ObjectId, BTreeSet<PortId>> = BTreeMap::new();
        let mut expected_connections_by_port: BTreeMap<PortId, BTreeSet<ConnectionId>> =
            BTreeMap::new();
        let mut expected_pair_index: BTreeMap<(PortId, PortId, String), ConnectionId> =
            BTreeMap::new();

        for port in self.ports.values() {
            expected_ports_by_object
                .entry(port.object)
                .or_default()
                .insert(port.id);
            expected_connections_by_port.entry(port.id).or_default();
        }

        for connection in self.connections.values() {
            if !self.ports.contains_key(&connection.from)
                || !self.ports.contains_key(&connection.to)
                || connection.from == connection.to
            {
                return false;
            }
            expected_connections_by_port
                .entry(connection.from)
                .or_default()
                .insert(connection.id);
            expected_connections_by_port
                .entry(connection.to)
                .or_default()
                .insert(connection.id);
            let (a, b) = ordered_pair(connection.from, connection.to);
            if expected_pair_index
                .insert((a, b, connection.kind.clone()), connection.id)
                .is_some()
            {
                return false;
            }
        }

        expected_ports_by_object == self.ports_by_object
            && expected_connections_by_port == self.connections_by_port
            && expected_pair_index == self.pair_index
    }

    fn remove_connection(&mut self, id: ConnectionId) -> Option<Connection> {
        let connection = self.connections.remove(&id)?;
        if let Some(ids) = self.connections_by_port.get_mut(&connection.from) {
            ids.remove(&id);
        }
        if let Some(ids) = self.connections_by_port.get_mut(&connection.to) {
            ids.remove(&id);
        }
        let (a, b) = ordered_pair(connection.from, connection.to);
        self.pair_index.remove(&(a, b, connection.kind.clone()));
        Some(connection)
    }
}

fn ordered_pair(a: PortId, b: PortId) -> (PortId, PortId) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionError, ConnectionGraph};
    use crate::core::spatial::{Bounds, ObjectId, SpatialMemory};
    use crate::core::voxel::Facing;

    fn test_objects(count: usize) -> Vec<ObjectId> {
        let mut memory = SpatialMemory::new();
        (0..count)
            .map(|index| {
                memory
                    .register(
                        format!("test-object-{index}"),
                        "test",
                        Bounds::new((0, 0, 0), (0, 0, 0)),
                        None,
                        [] as [&str; 0],
                    )
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn adds_ports_and_connects_objects() {
        let mut graph = ConnectionGraph::new();
        let ids = test_objects(2);
        let house = ids[0];
        let road = ids[1];
        let entrance = graph
            .add_port(
                house,
                "front_door",
                (0, 1, 4),
                Some(Facing::South),
                "entrance",
                2,
                ["public"],
            )
            .unwrap();
        let road_end = graph
            .add_port(
                road,
                "house_connection",
                (0, 0, 6),
                Some(Facing::North),
                "road",
                3,
                ["walkable"],
            )
            .unwrap();

        graph
            .connect(entrance, road_end, "pedestrian", ["front_access"])
            .unwrap();

        assert_eq!(graph.port_count(), 2);
        assert_eq!(graph.connection_count(), 1);
        assert_eq!(
            graph
                .connected_objects(house)
                .into_iter()
                .collect::<Vec<_>>(),
            vec![road]
        );
        assert!(graph.validate_index());
    }

    #[test]
    fn rejects_invalid_and_duplicate_ports() {
        let mut graph = ConnectionGraph::new();
        let owner = test_objects(1)[0];
        assert_eq!(
            graph.add_port(owner, " ", (0, 0, 0), None, "entrance", 1, [] as [&str; 0]),
            Err(ConnectionError::EmptyPortName)
        );
        assert_eq!(
            graph.add_port(
                owner,
                "door",
                (0, 0, 0),
                None,
                "entrance",
                0,
                [] as [&str; 0]
            ),
            Err(ConnectionError::ZeroPortWidth)
        );
        graph
            .add_port(
                owner,
                "door",
                (0, 0, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        assert_eq!(
            graph.add_port(
                owner,
                "door",
                (1, 0, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0]
            ),
            Err(ConnectionError::DuplicatePortName {
                object: owner,
                name: "door".to_owned()
            })
        );
    }

    #[test]
    fn rejects_missing_self_and_duplicate_connections() {
        let mut graph = ConnectionGraph::new();
        let a = graph
            .add_port(
                test_objects(1)[0],
                "a",
                (0, 0, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        let b = graph
            .add_port(
                test_objects(2)[1],
                "b",
                (1, 0, 0),
                None,
                "road",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        let missing = super::PortId(u64::MAX);

        assert_eq!(
            graph.connect(a, missing, "path", [] as [&str; 0]),
            Err(ConnectionError::PortNotFound(missing))
        );
        assert_eq!(
            graph.connect(a, a, "path", [] as [&str; 0]),
            Err(ConnectionError::SamePort(a))
        );
        graph.connect(a, b, "path", [] as [&str; 0]).unwrap();
        assert!(matches!(
            graph.connect(b, a, "path", [] as [&str; 0]),
            Err(ConnectionError::DuplicateConnection { .. })
        ));
        assert!(graph.validate_index());
    }

    #[test]
    fn removing_an_object_cascades_through_ports_and_edges() {
        let mut graph = ConnectionGraph::new();
        let ids = test_objects(2);
        let house = ids[0];
        let road = ids[1];
        let door = graph
            .add_port(
                house,
                "door",
                (0, 0, 0),
                None,
                "entrance",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        let road_port = graph
            .add_port(road, "road", (1, 0, 0), None, "road", 2, [] as [&str; 0])
            .unwrap();
        graph
            .connect(door, road_port, "pedestrian", [] as [&str; 0])
            .unwrap();

        assert_eq!(graph.remove_object(house), 1);
        assert_eq!(graph.port_count(), 1);
        assert_eq!(graph.connection_count(), 0);
        assert!(graph.validate_index());
    }

    #[test]
    fn ids_are_not_reused_after_removal_or_clear() {
        let mut graph = ConnectionGraph::new();
        let first = graph
            .add_port(
                test_objects(1)[0],
                "first",
                (0, 0, 0),
                None,
                "generic",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        graph.remove_port(first);
        graph.clear();
        let second = graph
            .add_port(
                test_objects(1)[0],
                "second",
                (0, 0, 0),
                None,
                "generic",
                1,
                [] as [&str; 0],
            )
            .unwrap();
        assert!(second.get() > first.get());
    }
}

#[cfg(test)]
mod port_position_tests {
    use super::ConnectionGraph;
    use crate::core::spatial::{Bounds, SpatialMemory};

    #[test]
    fn updates_port_position_without_corrupting_graph_indexes() {
        let mut spatial = SpatialMemory::new();
        let owner = spatial
            .register(
                "road",
                "road",
                Bounds::new((0, 0, 0), (0, 0, 0)),
                None,
                ["route"],
            )
            .unwrap();
        let mut graph = ConnectionGraph::new();
        let port = graph
            .add_port(owner, "start", (0, 1, 0), None, "road", 2, ["route"])
            .unwrap();
        graph.set_port_position(port, (4, 7, -2)).unwrap();
        assert_eq!(graph.get_port(port).unwrap().position, (4, 7, -2));
        assert!(graph.validate_index());
    }
}
