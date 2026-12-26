# Riverside | terraced cottage (-14,-18)..(-2,-8), porch to z=-5.
# Watchtower (15,-13), south entrance. Bridge (0,0)..(0,16).
# Market on the south bank, well (-10,22), stall (12,21).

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
    land = terrain(-34, -32, 69, 65, base_y=2, amp=2.5, scale=0.048, seed=42)
    mountain(-25, -24, r=8, base_y=1, peak_h=10, stone=CLIFF, surface="grass_block", seed=17)
    flatten_pad(-17, -20, 39, 22, y=2, margin=3)
    flatten_pad(-18, 15, 36, 15, y=2, margin=3)
    river([(-34, 8), (-12, 10), (6, 7), (34, 10)], width=6.5, depth=3, water_y=0, bed="sand", bank="gravel", seed=41)
    return land

def build_cottage():
    base = foundation(-14, 2, -18, 13, 11, h=2, mat=STONE)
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
    room_staircase(f1, mat="spruce_stairs", width=1, wall="east")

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
    chimney(f1.max_x - 2, f1.min_y, f1.min_z + 1, h=15, size=1, mat=STONE, smoke=True)
    vines(base, density=0.35, max_len=2, seed=21)

    furnish_wall(f1, "north", "hearth", offset=2, wood="spruce", accent="red")
    furnish_wall(f1, "north", "kitchen", offset=-3, wood="spruce", accent="red")
    furnish_wall(f1, "west", "storage", offset=1, wood="spruce", accent="red")
    furnish_center(f1, "table", wood="spruce", accent="red")
    furnish_center(f1, "chandelier", wood="spruce", accent="red")
    furnish_wall(f2, "east", "bed", offset=0, wood="spruce", accent="red")
    furnish_wall(f2, "north", "bookshelf", offset=0, wood="spruce", accent="red")
    furnish_wall(f2, "south", "desk", offset=3, wood="spruce", accent="red")
    furnish_center(f2, "rug", wood="spruce", accent="red")
    furnish_center(f2, "chandelier", wood="spruce", accent="red")
    return f1

def build_infrastructure_and_details(cottage):
    tw = tower(15, -13, y=2, r=3.5, h=16, mat=STONE, trim="deepslate_brick_stairs", roof=ROOF, style="spire")
    clear_box(15, 5, -9, 1, 3, 2)
    door(15, 5, -10, "south", "spruce_door")
    set_block(15, 4, -8, "stone_brick_stairs[facing=north]")
    set_block(15, 3, -8, "stone_bricks")
    set_block(15, 3, -7, "stone_brick_stairs[facing=north]")
    plaza(-10, 22, r=5, y=2, margin=2, mat=PATH_MAT, border="stone_bricks")
    bridge(0, None, 0, 0, None, 16, width=5, arch_h=2,
           mat="spruce_planks", rail="spruce_fence", pillar=STONE)
    x, y, z = wall_point(cottage, "south", out=6)
    path([(x,z), (-6,-1), (0,-1)], width=3, mat=PATH_MAT, seed=10)
    path([(0,-1), (7,-2), (15,-6)], width=3, mat=PATH_MAT, seed=13)
    path([(0,17), (-2,20), (-6,22)], width=3, mat=PATH_MAT, seed=11)
    path([(0,17), (4,20), (9,21)], width=3, mat=PATH_MAT, seed=12)
    prop(-10, 22, "well", facing="east", wood="spruce")
    prop(12, 21, "stall", facing="west", wood="spruce", accent="blue")
    prop(-19, -10, "woodpile", facing="east", wood="dark_oak")
    prop(7, -9, "barrel_pile", facing="south", wood="spruce")
    prop(-10, 26, "bench", facing="north", wood="spruce")
    for x, z in [(-4,2), (4,2), (-4,16), (4,16), (11,-7)]:
        lamp_post(x,z)
    for x, z in [(-26,-6), (25,-18), (23,-3), (-23,19), (23,22)]:
        tree(x,None,z,h=8,style="oak",seed=x+z+42)
    for x in [-30, 19]:
        scatter(region(x,-2,15,12,10,14), mat=FOLIAGE, density=0.24, require_floor=True, seed=3)

build_landscape()
cottage = build_cottage()
build_infrastructure_and_details(cottage)
