use super::voxel::VoxelGrid;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

// Minecraft Java 26.4 release, not a snapshot. Tab-separated ID and property domains.
// Source: https://github.com/misode/mcmeta/blob/26.4-summary/blocks/data.json
pub const DATA_VERSION: i32 = 5136;
static REGISTRY: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("data/java26_4.tsv")
        .lines()
        .map(|line| line.split_once('\t').unwrap())
        .collect()
});

pub fn validate_state(full: &str) -> Result<(), String> {
    let Some(state) = full.strip_prefix("minecraft:") else {
        return Ok(());
    };
    let (id, props) = state.split_once('[').unwrap_or((state, ""));
    let Some(spec) = REGISTRY.get(id) else {
        return Err(format!("Java 26.4: unknown block minecraft:{id}"));
    };
    for pair in props
        .trim_end_matches(']')
        .split(',')
        .filter(|p| !p.is_empty())
    {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let Some((_, options)) = spec
            .split_whitespace()
            .filter_map(|s| s.split_once('='))
            .find(|(k, _)| *k == key)
        else {
            return Err(format!("Java 26.4: {id} has no property '{key}'"));
        };
        if !options.split(',').any(|v| v == value) {
            return Err(format!("Java 26.4: {id}[{pair}] expected one of {options}"));
        }
    }
    Ok(())
}

// Check only states still in use after the repair passes. Keep a reproducible
// example position even when the voxel map is traversed in random order.
pub fn issues(grid: &VoxelGrid) -> Vec<String> {
    let mut positions = vec![None; grid.palette_slice().len()];
    let mut errors = BTreeSet::new();
    let attachments: Vec<_> = grid
        .palette_slice()
        .iter()
        .map(|state| {
            let (base, props) = state.split_once('[').unwrap_or((state, ""));
            let (key, default) = match base {
                "minecraft:ice_crystal" => ("facing=", "up"),
                "minecraft:icicle" => ("vertical_direction=", "up"),
                _ => return None,
            };
            let dir = props
                .trim_end_matches(']')
                .split(',')
                .find_map(|p| p.strip_prefix(key))
                .unwrap_or(default);
            Some((base, super::voxel::direction_vector(dir)?))
        })
        .collect();
    for (&pos, &id) in &grid.cells {
        if let Some((base, (dx, dy, dz))) = attachments[id as usize] {
            let (x, y, z) = pos;
            let support = grid.get(x - dx, y - dy, z - dz);
            if matches!(
                super::voxel::base_block_id(support),
                "minecraft:air" | "minecraft:water" | "minecraft:lava"
            ) {
                errors.insert(format!("{base} at {pos:?} has no support"));
            }
        }
        let slot = &mut positions[id as usize];
        *slot = Some(slot.unwrap_or(pos).min(pos));
    }
    for (state, pos) in grid.palette_slice().iter().zip(positions) {
        if let Some(pos) = pos {
            if let Err(e) = validate_state(state) {
                errors.insert(format!("{e} at {pos:?}"));
            }
        }
    }
    errors.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_registry() {
        assert_eq!(REGISTRY.len(), 1311);
        assert!(validate_state("minecraft:calcite_pillar[axis=y]").is_ok());
        assert!(validate_state("minecraft:ice_crystal[facing=down]").is_ok());
        assert!(validate_state("minecraft:snow[layers=9]").is_err());
        assert!(validate_state("minecraft:sea_lantern[hanging=true]").is_err());
        assert!(validate_state("minecraft:fake_bricks").is_err());
        assert!(validate_state("mod:example").is_ok());
    }
}
