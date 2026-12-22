# Riverside Artisan Cottage, Watchtower & Well Plaza (Ctrl+Enter to compile, Ctrl+S to export)
# Site plan:
#   Terrain: (-30, -28) size 60x58, rolling meadow + northern hill
#   River: S-curve across z ~ 6..11 (water_y = 0)
#   Cottage pad: (-11, -16) size 16x13, porch facing south, balcony facing west
#   Watchtower: (15, -12), r=3.5, h=16 overlooking river crossing
#   Bridge: (0, 1) -> (0, 14); plaza around well at (-10, 20)

STONE = palette_gradient(
    bottom={"mossy_stone_bricks": 55, "tuff_bricks": 45},
    middle={"stone_bricks": 55, "tuff_bricks": 25, "andesite": 20},
    top={"stone_bricks": 70, "cracked_stone_bricks": 30},
    scale=0.35, seed=12,
)
PLASTER = palette_mix({"calcite": 52, "white_concrete": 33, "diorite": 15}, scale=0.45, seed=4)
ROOF = palette_mix({"deepslate_tile_stairs": 78, "deepslate_brick_stairs": 22}, scale=0.55, seed=7)
PATH_MAT = palette_mix({"cobblestone": 38, "andesite": 32, "gravel": 18, "mossy_cobblestone": 12}, scale=0.45, seed=9)
FOLIAGE = palette_mix({"short_grass": 55, "fern": 15, "poppy": 10, "oxeye_daisy": 10, "wildflowers": 10}, scale=0.4, seed=5)
CLIFF = palette_mix({"stone": 50, "andesite": 30, "tuff": 20}, scale=0.22, seed=19)

def build_landscape():
    land = terrain(-30, -28, 60, 58, base_y=1, amp=3.5, scale=0.048, seed=42)
    mountain(-18, -24, r=17, base_y=0, peak_h=15, stone=CLIFF, surface="grass_block", seed=17)
    river([(-30, 8), (-10, 11), (6, 6), (29, 10)], width=6.5, depth=3, water_y=0, bed="sand", bank="gravel", seed=41)
    return land

def build_cottage():
    pad = flatten_pad(-11, -16, 16, 13, margin=5)
    base = foundation(pad.min_x + 1, pad.max_y, pad.min_z + 1, 13, 10, h=2, mat=STONE)
    f1 = room(base.min_x, base.top_y, base.min_z, base.w, 5, base.d,
              mat=PLASTER, floor="spruce_planks", ceiling="spruce_planks")
    f2 = room(f1.min_x, f1.max_y, f1.min_z, f1.w, 5, f1.d,
              mat=PLASTER, floor="spruce_planks", ceiling="spruce_planks")
    frame(f1, mat="dark_oak_log", corbels=True)
    frame(f2, mat="dark_oak_log", corbels=True)
    trim_ledge(base, mat="stone_brick_stairs", y=base.min_y, style="skirt")
    trim_ledge(f1, mat="dark_oak_stairs", y=f1.max_y, style="cornice")
    buttress(base, "north", offset=-3, mat="stone_bricks")
    buttress(base, "north", offset=3, mat="stone_bricks")

    room_door(f1, "south", offset=0, mat="spruce_door", frame="dark_oak_log")
    porch(f1, "south", depth=3, mat="spruce_planks", rail="spruce_fence", roof="dark_oak_slab")
    balcony(f2, "west", offset=0, w=5, depth=2, mat="spruce_planks", rail="spruce_fence")
    room_staircase(f1, mat="spruce_stairs", width=2)

    room_window(f1, "west", offset=0, w=3, h=2,
                glass="light_gray_stained_glass_pane", sill="dark_oak_shelf",
                shutter="spruce_trapdoor", flower="poppy")
    room_window(f1, "east", offset=0, w=3, h=2,
                glass="light_gray_stained_glass_pane", sill="dark_oak_shelf",
                shutter="spruce_trapdoor", flower="cornflower")
    room_window(f2, "south", offset=0, w=3, h=2,
                glass="light_gray_stained_glass_pane", sill="dark_oak_shelf",
                shutter="spruce_trapdoor", flower="oxeye_daisy")
    room_window(f2, "east", offset=0, w=3, h=2,
                glass="light_gray_stained_glass_pane", sill="dark_oak_shelf",
                shutter="spruce_trapdoor", flower="dandelion")

    gable_roof(f2, axis="x", overhang=1, mat=ROOF, trim="spruce_stairs", gable=PLASTER)
    chimney(f1.max_x - 2, f1.min_y, f1.min_z + 1, h=16, size=2, mat=STONE, smoke=True)
    vines(base, density=0.35, max_len=2, seed=21)

    furnish_wall(f1, "north", "hearth", offset=2, wood="spruce", accent="red")
    furnish_wall(f1, "east", "kitchen", offset=0, wood="spruce", accent="red")
    furnish_wall(f1, "west", "storage", offset=1, wood="spruce", accent="red")
    furnish_center(f1, "rug", wood="spruce", accent="red")
    furnish_center(f1, "table", wood="spruce", accent="red")
    furnish_center(f1, "chandelier", wood="spruce", accent="red")
    furnish_wall(f2, "east", "bed", offset=0, wood="spruce", accent="red")
    furnish_wall(f2, "north", "bookshelf", offset=0, wood="spruce", accent="red")
    furnish_wall(f2, "south", "desk", offset=3, wood="spruce", accent="red")
    furnish_center(f2, "rug", wood="spruce", accent="red")
    furnish_center(f2, "chandelier", wood="spruce", accent="red")
    return f1

def build_infrastructure_and_details(land):
    tw = tower(15, -12, y=None, r=3.5, h=16, mat=STONE, trim="deepslate_brick_stairs", roof=ROOF, style="spire")
    vines(tw, density=0.22, max_len=3, seed=33)

    bridge(0, None, 1, 0, None, 14, width=4, arch_h=2.5,
           mat="spruce_planks", rail="spruce_fence", pillar=STONE)
    plaza(-10, 20, r=6, margin=3, mat=PATH_MAT, border="stone_bricks")
    path([(-4, -1), (-2, 0), (0, 1)], width=3.2, mat=PATH_MAT, seed=10)
    path([(0, 1), (6, -3), (12, -8)], width=3.0, mat=PATH_MAT, seed=13)
    path([(0, 14), (-3, 18), (-6, 20)], width=3.4, mat=PATH_MAT, seed=11)
    path([(0, 14), (6, 17), (11, 17)], width=3.0, mat=PATH_MAT, seed=12)

    prop(-10, 20, "well", facing="east", wood="spruce")
    prop(12, 17, "stall", facing="west", wood="spruce", accent="blue")
    prop(-15, -9, "woodpile", facing="east", wood="dark_oak")
    prop(7, -8, "barrel_pile", facing="south", wood="spruce")
    prop(-4, 21, "bench", facing="west", wood="spruce")

    lamp_post(-3, 0)
    lamp_post(3, 15)
    lamp_post(-4, 17)
    lamp_post(10, -6)

    tree(-22, None, -5, h=7, trunk="oak_log", leaves="oak_leaves", style="oak", seed=11)
    tree(20, None, -16, h=10, trunk="spruce_log", leaves="spruce_leaves", style="pine", seed=14)
    tree(20, None, 16, h=7, trunk="cherry_log", leaves="cherry_leaves", style="cherry", seed=18)
    tree(-22, None, 14, h=8, trunk="oak_log", leaves="oak_leaves", style="willow", seed=22)

    scatter(region(land.min_x + 2, -2, land.min_z + 2, land.w - 4, 16, land.d - 4),
            mat=FOLIAGE, density=0.18, require_floor=True, seed=3)

land = build_landscape()
build_cottage()
build_infrastructure_and_details(land)
