# Three homes around a village green
land = terrain(-32, -28, 64, 56, base_y=2, amp=1.5, seed=19)
lime = palette_mix({"calcite": 75, "diorite": 15, "white_concrete": 10}, scale=0.45)
copper = palette_mix({"oxidized_cut_copper_stairs": 75, "weathered_cut_copper_stairs": 25})
west = house(-23, -18, 13, 11, wood="dark_oak", mat=lime, search=2)
east = house(7, -18, 11, 11, floors=3, wood="oak", mat="mud_bricks", roof=copper, style="hip", search=2)
inn = house(-8, 8, 15, 11, facing="north", mat=lime, roof="mangrove_stairs", search=2)
for home in [west, east, inn]:
    furnish_center(home, "table")
    furnish_wall(home, "east", "storage")
plaza(0, 0, r=4, margin=2, mat="stone_bricks", border="cobblestone")
path([(west.cx, west.max_z+2), (west.cx, 0), (east.cx, 0), (east.cx, east.max_z+2)], width=3)
path([(inn.cx, inn.min_z-2), (0, 2)], width=3)
prop(0, 0, "well")
lamp_post(-6, -2)
lamp_post(6, -2)
for x, z in [(-26, 5), (24, -10), (16, 13), (-17, 15)]:
    tree(x, None, z, h=8, style="oak", seed=x+32)
