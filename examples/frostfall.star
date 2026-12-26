# Frostfall | Java 26.4 | Ctrl+Enter builds, Ctrl+S exports
# North lodge (-8,-17)..(8,-5), square (0,6), twin gate at z=15.
# Edit the materials or seed, then rebuild.
land = terrain(-27, -26, 55, 53, base_y=2, amp=1.6, seed=71)
flatten_pad(-10, -20, 21, 43, y=2, margin=3)
plaster = palette_mix({"calcite": 75, "polished_calcite": 25}, scale=0.32, seed=8)
slate = palette_mix({"deepslate_tile_stairs": 82, "deepslate_brick_stairs": 18}, scale=0.48)
lodge = house(-8, -17, 17, 13, floors=2, wood="poplar", mat=plaster, roof=slate)
furnish_wall(lodge, "north", "hearth", offset=-3, wood="poplar")
furnish_center(lodge, "table", wood="poplar")
upper = region(lodge.min_x, lodge.max_y, lodge.min_z, lodge.w, 5, lodge.d)
furnish_wall(upper, "west", "bed", wood="poplar", accent="cyan")
furnish_wall(upper, "north", "bookshelf", wood="poplar")

# Fork the path around a luminous ice sculpture.
plaza(0, 6, r=5, y=2, margin=2, mat="polished_calcite", border="polished_calcite_bricks")
entry_x, floor, entry_z = wall_point(lodge, "south", out=2)
path([(entry_x, entry_z), (0, 0), (-4, 6), (0, 12), (0, 21)], width=3, mat="andesite")
path([(0, 0), (4, 6), (0, 12)], width=3, mat="andesite")
fill_box(-1, 2, 5, 3, 2, 3, "snow_bricks")
fill_box(0, 4, 6, 1, 3, 1, "packed_ice_bricks")
set_block(0, 7, 6, "chiseled_packed_ice")
for side in ["up", "north", "south", "west", "east"]:
    ice_crystal(0, 7, 6, side)
for x in [-1, 1]:
    for z in [5, 7]:
        set_block(x, 4, z, "packed_ice_brick_wall")

# Calcite colonnade, hanging copper lanterns, clear central aisle.
for x in [-4, 4]:
    fill_box(x, 2, 15, 1, 2, 1, "polished_calcite_bricks")
    fill_box(x, 4, 15, 1, 4, 1, "calcite_pillar")
    set_block(x, 8, 15, "polished_calcite_bricks")
fill_box(-5, 9, 15, 11, 1, 1, "poplar_log[axis=x]")
for x in range(-5, 6):
    slab(x, 10, 15, "snow_brick_slab")
for x in [-3, 3]:
    pendant(x, 9, 15, length=3, metal="oxidized")
# Paired seating bays outside the fork, facing the sculpture.
for x, side in [(-8,"east"), (8,"west")]:
    prop(x, 6, "bench", facing=side, wood="poplar")
for x in [-8, 8]:
    lamp_post(x, 3, base="polished_calcite_brick_wall", post="poplar_fence", lantern="waxed_copper_lantern")
    lamp_post(x, 9, base="polished_calcite_brick_wall", post="poplar_fence", lantern="waxed_copper_lantern")
for x, z in [(-18,-16), (-15,-10), (-20,1), (-17,9), (-19,17), (16,-15), (19,-3), (18,7), (19,17)]:
    tree(x, None, z, h=9, trunk="spruce_log", leaves="spruce_leaves", style="pine", seed=x+z+77)
snow_cover(region(-27,-3,-26,55,26,53), density=0.94, layers=3, seed=23)
