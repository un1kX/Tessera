use std::collections::{BTreeMap, HashMap, HashSet};

pub const AIR_ID: u32 = 0;
pub const WATER_ID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    North,
    South,
    East,
    West,
}

impl Facing {
    pub const ALL: [Self; 4] = [Self::North, Self::South, Self::East, Self::West];

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "north" | "n" => Some(Self::North),
            "south" | "s" => Some(Self::South),
            "east" | "e" => Some(Self::East),
            "west" | "w" => Some(Self::West),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::South => "south",
            Self::East => "east",
            Self::West => "west",
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::South => Self::North,
            Self::East => Self::West,
            Self::West => Self::East,
        }
    }

    pub fn rotate_left(self) -> Self {
        match self {
            Self::North => Self::West,
            Self::West => Self::South,
            Self::South => Self::East,
            Self::East => Self::North,
        }
    }

    pub fn rotate_right(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
        }
    }

    pub fn normal(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::South => (0, 1),
            Self::East => (1, 0),
            Self::West => (-1, 0),
        }
    }

    pub fn tangent(self) -> (i32, i32) {
        match self {
            Self::North | Self::South => (1, 0),
            Self::East | Self::West => (0, 1),
        }
    }

    pub fn parse_lenient(s: &str) -> Option<Self> {
        if let Some(f) = Self::from_str(s) {
            return Some(f);
        }
        match s
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '_', '-'], "")
            .as_str()
        {
            "towardsnorth" | "negz" | "minusz" | "nz" | "forward" | "front" => Some(Self::North),
            "towardssouth" | "posz" | "plusz" | "sz" | "back" => Some(Self::South),
            "towardseast" | "posx" | "plusx" | "ex" | "right" => Some(Self::East),
            "towardswest" | "negx" | "minusx" | "wx" | "left" => Some(Self::West),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Region {
    pub min_x: i32,
    pub max_x: i32,
    pub min_y: i32,
    pub max_y: i32,
    pub min_z: i32,
    pub max_z: i32,
}

impl Region {
    pub fn from_size(x: i32, y: i32, z: i32, w: i32, h: i32, d: i32) -> Self {
        Self {
            min_x: x,
            max_x: x + w.max(1) - 1,
            min_y: y,
            max_y: y + h.max(1) - 1,
            min_z: z,
            max_z: z + d.max(1) - 1,
        }
    }

    pub fn from_corners(a: (i32, i32, i32), b: (i32, i32, i32)) -> Self {
        Self {
            min_x: a.0.min(b.0),
            max_x: a.0.max(b.0),
            min_y: a.1.min(b.1),
            max_y: a.1.max(b.1),
            min_z: a.2.min(b.2),
            max_z: a.2.max(b.2),
        }
    }

    pub fn normalized(mut self) -> Self {
        if self.min_x > self.max_x {
            std::mem::swap(&mut self.min_x, &mut self.max_x);
        }
        if self.min_y > self.max_y {
            std::mem::swap(&mut self.min_y, &mut self.max_y);
        }
        if self.min_z > self.max_z {
            std::mem::swap(&mut self.min_z, &mut self.max_z);
        }
        self
    }

    pub fn width(&self) -> i32 {
        self.max_x - self.min_x + 1
    }
    pub fn height(&self) -> i32 {
        self.max_y - self.min_y + 1
    }
    pub fn depth(&self) -> i32 {
        self.max_z - self.min_z + 1
    }

    pub fn center_x(&self) -> i32 {
        self.min_x + (self.max_x - self.min_x) / 2
    }
    pub fn center_y(&self) -> i32 {
        self.min_y + (self.max_y - self.min_y) / 2
    }
    pub fn center_z(&self) -> i32 {
        self.min_z + (self.max_z - self.min_z) / 2
    }

    pub fn volume(&self) -> i64 {
        (self.width().max(0) as i64) * (self.height().max(0) as i64) * (self.depth().max(0) as i64)
    }

    pub fn contains(&self, other: &Region) -> bool {
        other.min_x >= self.min_x
            && other.max_x <= self.max_x
            && other.min_y >= self.min_y
            && other.max_y <= self.max_y
            && other.min_z >= self.min_z
            && other.max_z <= self.max_z
    }
}

#[inline]
pub fn base_block_id(block: &str) -> &str {
    block.split('[').next().unwrap_or(block).trim()
}

fn canonical_bare_id(bare: &str) -> &str {
    match bare {
        "grass" => "short_grass",
        "tall_grass_block" => "tall_grass",
        "grass_path" | "path" => "dirt_path",
        "hay_bale" | "hay" => "hay_block",
        "stone_brick"
        | "stone_brick_block"
        | "smooth_stone_bricks"
        | "cobblestone_brick"
        | "cobblestone_bricks" => "stone_bricks",
        "mossy_stone_brick" => "mossy_stone_bricks",
        "cracked_stone_brick" => "cracked_stone_bricks",
        "chiseled_stone_brick" => "chiseled_stone_bricks",
        "deepslate_brick" => "deepslate_bricks",
        "deepslate_tile" => "deepslate_tiles",
        "cracked_deepslate_brick" => "cracked_deepslate_bricks",
        "cracked_deepslate_tile" => "cracked_deepslate_tiles",
        "mud_brick" => "mud_bricks",
        "tuff_brick" => "tuff_bricks",
        "chiseled_tuff_brick" => "chiseled_tuff_bricks",
        "nether_brick" => "nether_bricks",
        "red_nether_brick" => "red_nether_bricks",
        "end_stone_brick" => "end_stone_bricks",
        "prismarine_brick" => "prismarine_bricks",
        "polished_blackstone_brick" => "polished_blackstone_bricks",
        "quartz_brick" => "quartz_bricks",
        "resin_brick" => "resin_bricks",
        "brick" | "brick_block" => "bricks",
        "cobble" | "cobble_stone" => "cobblestone",
        "mossy_cobble" => "mossy_cobblestone",
        "iron_bar" => "iron_bars",
        "glass_block" => "glass",
        "water_block" => "water",
        "lava_block" => "lava",
        "moss" => "moss_block",
        "snow_layer" => "snow",
        "wood" | "planks" | "oak_plank" | "oak_wood_planks" | "wooden_planks" => "oak_planks",
        "spruce_plank" | "spruce_wood_planks" => "spruce_planks",
        "birch_plank" | "birch_wood_planks" => "birch_planks",
        "jungle_plank" | "jungle_wood_planks" => "jungle_planks",
        "acacia_plank" | "acacia_wood_planks" => "acacia_planks",
        "dark_oak_plank" | "dark_oak_wood_planks" => "dark_oak_planks",
        "mangrove_plank" | "mangrove_wood_planks" => "mangrove_planks",
        "cherry_plank" | "cherry_wood_planks" => "cherry_planks",
        "bamboo_plank" | "bamboo_wood_planks" => "bamboo_planks",
        "pale_oak_plank" | "pale_oak_wood_planks" => "pale_oak_planks",
        "crimson_plank" => "crimson_planks",
        "warped_plank" => "warped_planks",
        "bamboo_log" => "bamboo_block",
        "stripped_bamboo_log" => "stripped_bamboo_block",
        "crimson_log" => "crimson_stem",
        "warped_log" => "warped_stem",
        "stripped_crimson_log" => "stripped_crimson_stem",
        "stripped_warped_log" => "stripped_warped_stem",
        "wooden_door" => "oak_door",
        "wooden_trapdoor" => "oak_trapdoor",
        "wooden_fence" => "oak_fence",
        "wooden_fence_gate" => "oak_fence_gate",
        "wooden_slab" | "oak_wood_slab" => "oak_slab",
        "spruce_wood_slab" => "spruce_slab",
        "dark_oak_wood_slab" => "dark_oak_slab",
        "birch_wood_slab" => "birch_slab",
        "wooden_stairs" | "oak_wood_stairs" | "wood_stairs" => "oak_stairs",
        "spruce_wood_stairs" => "spruce_stairs",
        "dark_oak_wood_stairs" => "dark_oak_stairs",
        "birch_wood_stairs" => "birch_stairs",
        "spruce_wall" => "spruce_fence",
        "oak_wall" => "oak_fence",
        "dark_oak_wall" => "dark_oak_fence",
        "birch_wall" => "birch_fence",
        "jungle_wall" => "jungle_fence",
        "acacia_wall" => "acacia_fence",
        "mangrove_wall" => "mangrove_fence",
        "cherry_wall" => "cherry_fence",
        "bamboo_wall" => "bamboo_fence",
        "pale_oak_wall" => "pale_oak_fence",
        "crimson_wall" => "crimson_fence",
        "warped_wall" => "warped_fence",
        "quartz_wall" => "quartz_pillar",
        "oxidized_cut_copper_wall" => "oxidized_copper",
        "weathered_cut_copper_wall" => "weathered_copper",
        "exposed_cut_copper_wall" => "exposed_copper",
        "cut_copper_wall" => "cut_copper",
        "leaves" => "oak_leaves",
        "azalea_bush" => "azalea",
        "flowering_azalea_bush" => "flowering_azalea",
        "flower" => "poppy",
        "daisy" => "oxeye_daisy",
        "sign" => "oak_sign",
        "wall_sign" => "oak_wall_sign",
        "bed" => "red_bed",
        "carpet" => "white_carpet",
        "wool" => "white_wool",
        "stained_glass" => "white_stained_glass",
        "stained_glass_pane" => "white_stained_glass_pane",
        "log" => "oak_log",
        "trapdoor" => "oak_trapdoor",
        "fence" => "oak_fence",
        "fence_gate" => "oak_fence_gate",
        "button" => "oak_button",
        "pressure_plate" => "oak_pressure_plate",
        "bookcase" => "bookshelf",
        "workbench" => "crafting_table",
        "lamp" | "street_lamp" => "lantern",
        "crate" => "barrel",
        "pot" => "decorated_pot",
        "chain" => "iron_chain",
        "ice_crystals" => "ice_crystal",
        "snow_brick" => "snow_bricks",
        "packed_ice_brick" => "packed_ice_bricks",
        "polished_calcite_brick" => "polished_calcite_bricks",
        "rose" => "poppy",
        "sunflower_plant" => "sunflower",
        "stone_slab_block" => "stone_slab",
        "double_stone_slab" => "stone_slab[type=double]",
        "chestplate" => "chest",
        "furnance" | "furnace_block" => "furnace",
        "craftingtable" => "crafting_table",
        _ => bare,
    }
}

pub fn normalize_block(block: &str) -> String {
    let trimmed = block.trim();
    let (raw_base, raw_props) = match trimmed.split_once('[') {
        Some((b, p)) => (b.trim(), Some(p.trim_end_matches(']').trim())),
        None => (trimmed, None),
    };

    let (ns, bare) = match raw_base.split_once(':') {
        Some((n, b)) => (n.trim().to_ascii_lowercase(), b.trim().to_ascii_lowercase()),
        None => ("minecraft".to_string(), raw_base.to_ascii_lowercase()),
    };

    let canon_bare = if ns == "minecraft" {
        canonical_bare_id(&bare).to_string()
    } else {
        bare
    };

    let full_base = format!("{ns}:{canon_bare}");
    match raw_props {
        Some(p) if !p.is_empty() => with_props(&full_base, p),
        _ => full_base,
    }
}

pub fn with_props(block: &str, props: &str) -> String {
    let trimmed = block.trim();
    let (raw_base, existing_props) = match trimmed.split_once('[') {
        Some((b, p)) => (b.trim(), Some(p.trim_end_matches(']').trim())),
        None => (trimmed, None),
    };

    let (ns, bare) = match raw_base.split_once(':') {
        Some((n, b)) => (n.trim().to_ascii_lowercase(), b.trim().to_ascii_lowercase()),
        None => ("minecraft".to_string(), raw_base.to_ascii_lowercase()),
    };
    let canon_bare = if ns == "minecraft" {
        canonical_bare_id(&bare).to_string()
    } else {
        bare
    };
    let base = format!("{ns}:{canon_bare}");

    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for src in [existing_props.unwrap_or(""), props] {
        for kv in src.split(',') {
            let kv = kv.trim();
            if let Some((k, v)) = kv.split_once('=') {
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim().to_ascii_lowercase();
                if !k.is_empty() && !v.is_empty() {
                    map.insert(k, v);
                }
            }
        }
    }

    if map.is_empty() {
        base
    } else {
        let joined: Vec<String> = map.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("{base}[{}]", joined.join(","))
    }
}

pub fn orient_stair(block: &str, facing: Facing, upside_down: bool) -> String {
    let norm = normalize_block(block);
    if !base_block_id(&norm).ends_with("_stairs") {
        return norm;
    }
    let half = if upside_down { "top" } else { "bottom" };
    with_props(
        base_block_id(&norm),
        &format!("facing={},half={half},shape=straight", facing.as_str()),
    )
}

pub fn solid_to_stair(block: &str) -> Option<String> {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);
    if base.ends_with("_stairs") {
        return Some(base.to_string());
    }
    if let Some(stem) = base.strip_suffix("_slab") {
        return Some(format!("{stem}_stairs"));
    }
    if let Some(stem) = base.strip_suffix("_planks") {
        return Some(format!("{stem}_stairs"));
    }
    if let Some(stem) = base.strip_suffix("_bricks") {
        return Some(format!("{stem}_brick_stairs"));
    }
    if let Some(stem) = base.strip_suffix("_tiles") {
        return Some(format!("{stem}_tile_stairs"));
    }
    let mapped = match base {
        "minecraft:calcite" => "minecraft:calcite_stairs",
        "minecraft:polished_calcite" => "minecraft:polished_calcite_stairs",
        "minecraft:sulfur" => "minecraft:sulfur_stairs",
        "minecraft:polished_sulfur" => "minecraft:polished_sulfur_stairs",
        "minecraft:bricks" => "minecraft:brick_stairs",
        "minecraft:cobblestone" => "minecraft:cobblestone_stairs",
        "minecraft:mossy_cobblestone" => "minecraft:mossy_cobblestone_stairs",
        "minecraft:stone" => "minecraft:stone_stairs",
        "minecraft:andesite" => "minecraft:andesite_stairs",
        "minecraft:polished_andesite" => "minecraft:polished_andesite_stairs",
        "minecraft:diorite" => "minecraft:diorite_stairs",
        "minecraft:polished_diorite" => "minecraft:polished_diorite_stairs",
        "minecraft:granite" => "minecraft:granite_stairs",
        "minecraft:polished_granite" => "minecraft:polished_granite_stairs",
        "minecraft:sandstone" => "minecraft:sandstone_stairs",
        "minecraft:smooth_sandstone" => "minecraft:smooth_sandstone_stairs",
        "minecraft:red_sandstone" => "minecraft:red_sandstone_stairs",
        "minecraft:tuff" => "minecraft:tuff_stairs",
        "minecraft:polished_tuff" => "minecraft:polished_tuff_stairs",
        "minecraft:cobbled_deepslate" => "minecraft:cobbled_deepslate_stairs",
        "minecraft:polished_deepslate" => "minecraft:polished_deepslate_stairs",
        "minecraft:blackstone" => "minecraft:blackstone_stairs",
        "minecraft:polished_blackstone" => "minecraft:polished_blackstone_stairs",
        "minecraft:quartz_block" => "minecraft:quartz_stairs",
        "minecraft:prismarine" => "minecraft:prismarine_stairs",
        "minecraft:dark_prismarine" => "minecraft:dark_prismarine_stairs",
        "minecraft:cut_copper" => "minecraft:cut_copper_stairs",
        "minecraft:exposed_cut_copper" => "minecraft:exposed_cut_copper_stairs",
        "minecraft:weathered_cut_copper" => "minecraft:weathered_cut_copper_stairs",
        "minecraft:oxidized_cut_copper" => "minecraft:oxidized_cut_copper_stairs",
        _ => return None,
    };
    Some(mapped.to_string())
}

pub fn stair_to_slab(block: &str) -> String {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);
    if base.ends_with("_slab") {
        return base.to_string();
    }
    if let Some(stem) = base.strip_suffix("_stairs") {
        return format!("{stem}_slab");
    }
    if let Some(stem) = base.strip_suffix("_planks") {
        return format!("{stem}_slab");
    }
    if let Some(stem) = base.strip_suffix("_bricks") {
        return format!("{stem}_brick_slab");
    }
    if let Some(stem) = base.strip_suffix("_tiles") {
        return format!("{stem}_tile_slab");
    }
    match base {
        "minecraft:bricks" => "minecraft:brick_slab".to_string(),
        "minecraft:cobblestone"
        | "minecraft:mossy_cobblestone"
        | "minecraft:stone"
        | "minecraft:smooth_stone"
        | "minecraft:andesite"
        | "minecraft:polished_andesite"
        | "minecraft:diorite"
        | "minecraft:polished_diorite"
        | "minecraft:granite"
        | "minecraft:polished_granite"
        | "minecraft:sandstone"
        | "minecraft:red_sandstone"
        | "minecraft:tuff"
        | "minecraft:polished_tuff"
        | "minecraft:cobbled_deepslate"
        | "minecraft:polished_deepslate"
        | "minecraft:blackstone"
        | "minecraft:polished_blackstone"
        | "minecraft:calcite" | "minecraft:polished_calcite"
        | "minecraft:sulfur" | "minecraft:polished_sulfur"
        | "minecraft:bamboo_mosaic" => format!("{base}_slab"),
        _ => base.to_string(),
    }
}

pub fn stair_to_solid(block: &str) -> String {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);
    let stem = base
        .strip_suffix("_stairs")
        .or_else(|| base.strip_suffix("_slab"))
        .or_else(|| base.strip_suffix("_wall"))
        .or_else(|| base.strip_suffix("_fence"))
        .or_else(|| base.strip_suffix("_pane"));
    let Some(stem) = stem else {
        return base.to_string();
    };
    let bare = stem.strip_prefix("minecraft:").unwrap_or(stem);
    match bare {
        "oak" | "spruce" | "birch" | "jungle" | "acacia" | "dark_oak" | "mangrove" | "cherry"
        | "bamboo" | "crimson" | "warped" | "pale_oak" | "poplar" => format!("{stem}_planks"),
        "petrified_oak" => "minecraft:oak_planks".to_string(),
        s if s.ends_with("_brick") => format!("{stem}s"),
        s if s.ends_with("_tile") => format!("{stem}s"),
        "brick" => "minecraft:bricks".to_string(),
        "quartz" => "minecraft:quartz_block".to_string(),
        "purpur" => "minecraft:purpur_block".to_string(),
        _ => stem.to_string(),
    }
}

pub fn stair_to_tip(block: &str) -> String {
    let norm = normalize_block(block);
    let base = base_block_id(&norm);
    let stem = base
        .strip_suffix("_stairs")
        .or_else(|| base.strip_suffix("_slab"))
        .unwrap_or(base);
    let bare = stem.strip_prefix("minecraft:").unwrap_or(stem);

    match bare {
        "oak" | "spruce" | "birch" | "jungle" | "acacia" | "dark_oak" | "mangrove" | "cherry"
        | "bamboo" | "crimson" | "warped" | "pale_oak" | "poplar" => format!("minecraft:{bare}_fence"),
        s if s.contains("copper") => "minecraft:lightning_rod".to_string(),
        "cobblestone"
        | "mossy_cobblestone"
        | "stone_brick"
        | "mossy_stone_brick"
        | "granite"
        | "diorite"
        | "andesite"
        | "sandstone"
        | "red_sandstone"
        | "brick"
        | "prismarine"
        | "nether_brick"
        | "red_nether_brick"
        | "end_stone_brick"
        | "blackstone"
        | "polished_blackstone"
        | "polished_blackstone_brick"
        | "cobbled_deepslate"
        | "polished_deepslate"
        | "deepslate_brick"
        | "deepslate_tile"
        | "mud_brick"
        | "tuff"
        | "polished_tuff"
        | "tuff_brick"
        | "resin_brick" => format!("minecraft:{bare}_wall"),
        _ => stair_to_solid(base),
    }
}

pub fn is_lantern(base: &str) -> bool {
    matches!(base, "minecraft:lantern" | "minecraft:soul_lantern") || base.ends_with("copper_lantern")
}

pub fn has_full_solid_top(full: &str) -> bool {
    let b = base_block_id(full);
    if b.ends_with("_shelf") || b.ends_with("_chain") || is_lantern(b) || matches!(b, "minecraft:icicle" | "minecraft:ice_crystal" | "minecraft:copper_torch" | "minecraft:copper_wall_torch") {
        return false;
    }
    if matches!(
        b,
        "minecraft:air"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:vine"
            | "minecraft:torch"
            | "minecraft:soul_torch"
            | "minecraft:wall_torch"
            | "minecraft:soul_wall_torch"
            | "minecraft:lantern"
            | "minecraft:soul_lantern"
            | "minecraft:iron_chain"
            | "minecraft:end_rod"
            | "minecraft:lightning_rod"
            | "minecraft:campfire"
            | "minecraft:soul_campfire"
            | "minecraft:flower_pot"
            | "minecraft:decorated_pot"
            | "minecraft:lectern"
            | "minecraft:grindstone"
            | "minecraft:stonecutter"
            | "minecraft:anvil"
            | "minecraft:chipped_anvil"
            | "minecraft:damaged_anvil"
            | "minecraft:bell"
            | "minecraft:brewing_stand"
            | "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:ender_chest"
            | "minecraft:ladder"
            | "minecraft:lever"
            | "minecraft:snow"
            | "minecraft:candle"
            | "minecraft:cauldron"
            | "minecraft:water_cauldron"
            | "minecraft:lava_cauldron"
            | "minecraft:rail"
            | "minecraft:lily_pad"
            | "minecraft:sugar_cane"
            | "minecraft:seagrass"
            | "minecraft:kelp"
            | "minecraft:kelp_plant"
            | "minecraft:bush"
            | "minecraft:firefly_bush"
            | "minecraft:pointed_dripstone"
            | "minecraft:glow_lichen"
    ) {
        return false;
    }
    if b.ends_with("_slab") {
        return full.contains("type=top") || full.contains("type=double");
    }
    if b.ends_with("_stairs")
        || b.ends_with("_fence")
        || b.ends_with("_fence_gate")
        || b.ends_with("_wall")
        || b.ends_with("_door")
        || b.ends_with("_trapdoor")
        || b.ends_with("_pane")
        || b.ends_with("_bars")
        || b.ends_with("_carpet")
        || b.ends_with("_bed")
        || b.ends_with("_button")
        || b.ends_with("_pressure_plate")
        || b.ends_with("_sign")
        || b.ends_with("_banner")
        || b.ends_with("_candle")
        || b.ends_with("_leaves")
        || b.ends_with("_rail")
        || b.starts_with("minecraft:potted_")
        || (b.contains("grass") && !b.contains("grass_block"))
        || b.contains("fern")
        || b.contains("flower")
        || b.contains("poppy")
        || b.contains("dandelion")
        || b.contains("daisy")
        || b.contains("tulip")
        || b.contains("petals")
        || b.contains("leaf_litter")
    {
        return false;
    }
    true
}

pub fn is_non_supporting(full: &str) -> bool {
    !has_full_solid_top(full)
}

pub fn is_natural_terrain_block(name: &str) -> bool {
    let b = base_block_id(name);
    matches!(
        b,
        "minecraft:grass_block"
            | "minecraft:dirt"
            | "minecraft:coarse_dirt"
            | "minecraft:rooted_dirt"
            | "minecraft:podzol"
            | "minecraft:mycelium"
            | "minecraft:dirt_path"
            | "minecraft:farmland"
            | "minecraft:mud"
            | "minecraft:moss_block"
            | "minecraft:sand"
            | "minecraft:red_sand"
            | "minecraft:gravel"
            | "minecraft:clay"
            | "minecraft:stone"
            | "minecraft:andesite"
            | "minecraft:diorite"
            | "minecraft:granite"
            | "minecraft:deepslate"
            | "minecraft:tuff"
            | "minecraft:snow_block"
            | "minecraft:sandstone"
            | "minecraft:red_sandstone"
            | "minecraft:terracotta"
            | "minecraft:dripstone_block"
            | "minecraft:netherrack"
            | "minecraft:soul_sand"
            | "minecraft:soul_soil"
            | "minecraft:end_stone"
    )
}

pub fn is_ground_block(name: &str) -> bool {
    let b = base_block_id(name);
    b != "minecraft:air"
        && !b.contains("water")
        && !b.contains("lava")
        && !b.contains("leaves")
        && !b.contains("vine")
        && !b.contains("short_grass")
        && !b.contains("tall_grass")
        && !b.contains("fern")
        && !b.contains("poppy")
        && !b.contains("dandelion")
        && !b.contains("daisy")
        && !b.contains("flower")
        && !b.contains("tulip")
        && !b.contains("petals")
        && !b.contains("leaf_litter")
        && !b.contains("bush")
        && !b.contains("seagrass")
        && !b.contains("kelp")
        && b != "minecraft:lily_pad"
        && b != "minecraft:sugar_cane"
        && !is_lantern(b) && !matches!(b, "minecraft:icicle" | "minecraft:ice_crystal")
        && !b.contains("torch")
        && !b.contains("chain")
        && !b.ends_with("_carpet")
        && b != "minecraft:snow"
        && !b.contains("candle")
        && b != "minecraft:pointed_dripstone"
}

pub fn is_gravity_block(name: &str) -> bool {
    let b = base_block_id(name);
    matches!(
        b,
        "minecraft:sand"
            | "minecraft:red_sand"
            | "minecraft:gravel"
            | "minecraft:anvil"
            | "minecraft:white_concrete_powder"
            | "minecraft:orange_concrete_powder"
            | "minecraft:magenta_concrete_powder"
            | "minecraft:light_blue_concrete_powder"
            | "minecraft:yellow_concrete_powder"
            | "minecraft:lime_concrete_powder"
            | "minecraft:pink_concrete_powder"
            | "minecraft:gray_concrete_powder"
            | "minecraft:light_gray_concrete_powder"
            | "minecraft:cyan_concrete_powder"
            | "minecraft:purple_concrete_powder"
            | "minecraft:blue_concrete_powder"
            | "minecraft:brown_concrete_powder"
            | "minecraft:green_concrete_powder"
            | "minecraft:red_concrete_powder"
            | "minecraft:black_concrete_powder"
    )
}

pub fn is_route_surface(name: &str) -> bool {
    has_full_solid_top(name)
}

pub struct VoxelGrid {
    palette: Vec<String>,
    palette_lookup: HashMap<String, u32>,
    raw_lookup: HashMap<String, u32>,
    pub cells: HashMap<(i32, i32, i32), u32>,
    terrain_heights: HashMap<(i32, i32), i32>,
    water_heights: HashMap<(i32, i32), i32>,
    cave_floors: HashMap<(i32, i32), i32>,
    building_cols: HashSet<(i32, i32)>,
    reserved_cells: HashSet<(i32, i32, i32)>,
    door_cells: HashSet<(i32, i32, i32)>,
    stairwell_cells: HashSet<(i32, i32, i32)>,
    y_min: i32,
    y_max: i32,
}

impl VoxelGrid {
    pub fn new() -> Self {
        let mut grid = Self {
            palette: Vec::with_capacity(256),
            palette_lookup: HashMap::with_capacity(256),
            raw_lookup: HashMap::with_capacity(256),
            cells: HashMap::with_capacity(65_536),
            terrain_heights: HashMap::with_capacity(4_096),
            water_heights: HashMap::with_capacity(1_024),
            cave_floors: HashMap::with_capacity(1_024),
            building_cols: HashSet::with_capacity(2_048),
            reserved_cells: HashSet::with_capacity(1_024),
            door_cells: HashSet::with_capacity(64),
            stairwell_cells: HashSet::with_capacity(256),
            y_min: 0,
            y_max: 0,
        };
        let air = grid.intern("minecraft:air");
        let water = grid.intern("minecraft:water");
        debug_assert_eq!(air, AIR_ID);
        debug_assert_eq!(water, WATER_ID);
        grid
    }

    #[inline]
    pub fn intern(&mut self, block: &str) -> u32 {
        if let Some(&id) = self.raw_lookup.get(block) {
            return id;
        }
        let norm = normalize_block(block);
        let id = if let Some(&existing) = self.palette_lookup.get(&norm) {
            existing
        } else {
            let new_id = self.palette.len() as u32;
            self.palette.push(norm.clone());
            self.palette_lookup.insert(norm, new_id);
            new_id
        };
        self.raw_lookup.insert(block.to_string(), id);
        id
    }

    #[inline]
    pub fn set(&mut self, x: i32, y: i32, z: i32, block: &str) {
        let id = self.intern(block);
        self.set_id(x, y, z, id);
    }

    #[inline]
    pub fn set_id(&mut self, x: i32, y: i32, z: i32, id: u32) {
        if id == AIR_ID {
            self.clear(x, y, z);
            return;
        }
        if self.cells.is_empty() {
            self.y_min = y;
            self.y_max = y;
        } else {
            self.y_min = self.y_min.min(y);
            self.y_max = self.y_max.max(y);
        }
        self.cells.insert((x, y, z), id);

        // Keep the natural-ground cache coherent when a cached surface is
        // replaced by a building block, water, or another non-natural block.
        let is_natural = is_natural_terrain_block(self.block_name(id));
        if self.terrain_heights.get(&(x, z)).copied() == Some(y) && !is_natural {
            self.refresh_terrain_col(x, z, y - 1);
        }
        if is_natural {
            self.terrain_heights
                .entry((x, z))
                .and_modify(|h| *h = (*h).max(y))
                .or_insert(y);
        }

        if id == WATER_ID {
            self.water_heights
                .entry((x, z))
                .and_modify(|h| {
                    if y > *h {
                        *h = y;
                    }
                })
                .or_insert(y);
        } else if self.water_heights.get(&(x, z)) == Some(&y) {
            self.refresh_water_col(x, z, y);
        }
    }

    #[inline]
    pub fn clear(&mut self, x: i32, y: i32, z: i32) {
        let removed = self.cells.remove(&(x, y, z));
        if self.terrain_heights.get(&(x, z)).copied() == Some(y) {
            self.refresh_terrain_col(x, z, y - 1);
        }
        if removed == Some(WATER_ID) && self.water_heights.get(&(x, z)) == Some(&y) {
            self.refresh_water_col(x, z, y);
        }
    }

    fn refresh_terrain_col(&mut self, x: i32, z: i32, max_y: i32) {
        let top = max_y.min(self.y_max);
        if top >= self.y_min {
            for y in (self.y_min..=top).rev() {
                let id = self.get_id(x, y, z);
                if id != AIR_ID && is_natural_terrain_block(self.block_name(id)) {
                    self.terrain_heights.insert((x, z), y);
                    return;
                }
            }
        }
        self.terrain_heights.remove(&(x, z));
    }

    fn refresh_water_col(&mut self, x: i32, z: i32, old_top: i32) {
        for y in (self.y_min..old_top).rev() {
            if self.get_id(x, y, z) == WATER_ID {
                self.water_heights.insert((x, z), y);
                return;
            }
        }
        self.water_heights.remove(&(x, z));
    }

    #[inline]
    pub fn get_id(&self, x: i32, y: i32, z: i32) -> u32 {
        self.cells.get(&(x, y, z)).copied().unwrap_or(AIR_ID)
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32, z: i32) -> &str {
        self.block_name(self.get_id(x, y, z))
    }

    #[inline]
    pub fn is_air(&self, x: i32, y: i32, z: i32) -> bool {
        self.get_id(x, y, z) == AIR_ID
    }

    #[inline]
    pub fn block_name(&self, id: u32) -> &str {
        self.palette
            .get(id as usize)
            .map(String::as_str)
            .unwrap_or("minecraft:air")
    }

    #[inline]
    pub fn palette_slice(&self) -> &[String] {
        &self.palette
    }

    #[inline]
    pub fn y_bounds(&self) -> (i32, i32) {
        (self.y_min, self.y_max)
    }

    #[inline]
    pub fn mark_reserved(&mut self, x: i32, y: i32, z: i32) {
        self.reserved_cells.insert((x, y, z));
    }

    pub fn mark_reserved_box(
        &mut self,
        min_x: i32,
        max_x: i32,
        min_y: i32,
        max_y: i32,
        min_z: i32,
        max_z: i32,
    ) {
        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    self.reserved_cells.insert((x, y, z));
                }
            }
        }
    }

    #[inline]
    pub fn is_reserved(&self, x: i32, y: i32, z: i32) -> bool {
        self.reserved_cells.contains(&(x, y, z))
    }

    #[inline]
    pub fn mark_door(&mut self, x: i32, y: i32, z: i32) {
        self.door_cells.insert((x, y, z));
    }

    #[inline]
    pub fn door_cells(&self) -> &HashSet<(i32, i32, i32)> {
        &self.door_cells
    }

    pub fn is_near_door(&self, x: i32, y: i32, z: i32, radius: i32) -> bool {
        self.door_cells.iter().any(|&(dx, dy, dz)| {
            (x - dx).abs() <= radius && (z - dz).abs() <= radius && (y - dy).abs() <= 2
        })
    }

    #[inline]
    pub fn mark_stairwell(&mut self, x: i32, y: i32, z: i32) {
        self.stairwell_cells.insert((x, y, z));
    }

    #[inline]
    pub fn stairwell_cells(&self) -> &HashSet<(i32, i32, i32)> {
        &self.stairwell_cells
    }

    #[inline]
    pub fn is_stairwell(&self, x: i32, y: i32, z: i32) -> bool {
        self.stairwell_cells.contains(&(x, y, z))
    }

    #[inline]
    pub fn record_cave_floor(&mut self, x: i32, z: i32, y: i32) {
        self.cave_floors.insert((x, z), y);
    }

    #[inline]
    pub fn cave_floor_at(&self, x: i32, z: i32) -> Option<i32> {
        self.cave_floors.get(&(x, z)).copied()
    }

    pub fn local_terrain_slope(&self, cx: i32, cz: i32, radius: i32) -> i32 {
        let mut lo = i32::MAX;
        let mut hi = i32::MIN;
        let mut count = 0;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if let Some(h) = self.terrain_height_at(cx + dx, cz + dz) {
                    lo = lo.min(h);
                    hi = hi.max(h);
                    count += 1;
                }
            }
        }
        if count < 2 { 0 } else { hi - lo }
    }

    #[inline]
    pub fn has_solid_floor(&self, x: i32, y: i32, z: i32) -> bool {
        let id = self.get_id(x, y, z);
        id != AIR_ID && id != WATER_ID && has_full_solid_top(self.block_name(id))
    }

    #[inline]
    pub fn record_terrain_height(&mut self, x: i32, z: i32, y: i32) {
        self.terrain_heights.insert((x, z), y);
    }

    #[inline]
    pub fn mark_building_col(&mut self, x: i32, z: i32) {
        self.building_cols.insert((x, z));
    }

    pub fn mark_building(&mut self, r: Region) {
        for z in r.min_z..=r.max_z {
            for x in r.min_x..=r.max_x {
                self.building_cols.insert((x, z));
            }
        }
    }

    #[inline]
    pub fn is_building_col(&self, x: i32, z: i32) -> bool {
        self.building_cols.contains(&(x, z))
    }

    #[inline]
    pub fn water_level_at(&self, x: i32, z: i32) -> Option<i32> {
        self.water_heights.get(&(x, z)).copied()
    }

    pub fn terrain_height_at(&self, x: i32, z: i32) -> Option<i32> {
        if let Some(&ty) = self.terrain_heights.get(&(x, z)) {
            let id = self.get_id(x, ty, z);
            // Landscape builders explicitly record paved surfaces too. Ordinary
            // building writes invalidate the cached height in set_id.
            if id != AIR_ID && is_ground_block(self.block_name(id)) {
                return Some(ty);
            }
        }
        if self.cells.is_empty() {
            return None;
        }
        for y in (self.y_min..=self.y_max).rev() {
            let id = self.get_id(x, y, z);
            if id != AIR_ID && is_natural_terrain_block(self.block_name(id)) {
                return Some(y);
            }
        }
        None
    }

    pub fn floor_at_opt(&self, x: i32, z: i32, max_y: i32) -> Option<i32> {
        if self.cells.is_empty() {
            return None;
        }
        let top = max_y.min(self.y_max);
        if top < self.y_min {
            return None;
        }
        for y in (self.y_min..=top).rev() {
            let id = self.get_id(x, y, z);
            if id != AIR_ID && id != WATER_ID && is_ground_block(self.block_name(id)) {
                return Some(y);
            }
        }
        None
    }

    pub fn floor_at(&self, x: i32, z: i32, max_y: i32) -> i32 {
        self.floor_at_opt(x, z, max_y).unwrap_or(0)
    }

    pub fn height_at(&self, x: i32, z: i32) -> i32 {
        self.height_at_opt(x, z).unwrap_or(0)
    }

    pub fn height_at_opt(&self, x: i32, z: i32) -> Option<i32> {
        if let Some(ty) = self.terrain_height_at(x, z) {
            return Some(ty);
        }
        self.floor_at_opt(x, z, self.y_max)
    }

    pub fn top_block_at(&self, x: i32, z: i32) -> Option<(i32, u32)> {
        if self.cells.is_empty() {
            return None;
        }
        for y in (self.y_min..=self.y_max).rev() {
            let id = self.get_id(x, y, z);
            if id != AIR_ID {
                return Some((y, id));
            }
        }
        None
    }

    pub fn for_each_block(&self, mut f: impl FnMut(i32, i32, i32, &str)) {
        for (&(x, y, z), &id) in &self.cells {
            f(x, y, z, self.block_name(id));
        }
    }

    #[inline]
    pub fn block_count(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty_or_trivial(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn bounds(&self) -> Option<Region> {
        let mut iter = self.cells.keys();
        let &(fx, fy, fz) = iter.next()?;
        let mut r = Region {
            min_x: fx,
            max_x: fx,
            min_y: fy,
            max_y: fy,
            min_z: fz,
            max_z: fz,
        };
        for &(x, y, z) in iter {
            r.min_x = r.min_x.min(x);
            r.max_x = r.max_x.max(x);
            r.min_y = r.min_y.min(y);
            r.max_y = r.max_y.max(y);
            r.min_z = r.min_z.min(z);
            r.max_z = r.max_z.max(z);
        }
        Some(r)
    }
}

pub fn direction_vector(face: &str) -> Option<(i32, i32, i32)> {
    match face {
        "up" => Some((0, 1, 0)),
        "down" => Some((0, -1, 0)),
        "north" => Some((0, 0, -1)),
        "south" => Some((0, 0, 1)),
        "west" => Some((-1, 0, 0)),
        "east" => Some((1, 0, 0)),
        _ => None,
    }
}

