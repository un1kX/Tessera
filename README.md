# <img src="assets/tessera.png" width="42" align="middle" alt=""> Tessera

> **Development of the public version of Tessera is on hold.**
>
> In my view, the latest Tessera model can create builds on par with those of the best professional Minecraft builders. I believe releasing it publicly would be risky.
>
> You can buy the latest version directly from me for **$150**. Message me on Discord at `@un1corn1`.
>
> **Разработка публичной версии Tessera приостановлена.**
>
> На мой взгляд, новая модель Tessera создаёт постройки на уровне лучших профессиональных билдеров Minecraft. Считаю, что выкладывать её в открытый доступ рискованно.
>
> Купить последнюю версию можно у меня лично за **$150**. Напишите мне в Discord — `@un1corn1`.

Build **Minecraft Java Edition 26.4** schematics in Starlark. Preview your script in 3D and export a WorldEdit-compatible `.schem` file in Sponge v2 or v3 format.

**[Download Tessera.exe for Windows x64](https://github.com/un1kX/Tessera/releases/latest/download/Tessera.exe)** · [Release notes](https://github.com/un1kX/Tessera/releases/latest) · [Quick start](#quick-start) · [Examples](#example-scenes) · [Build from source](#build-from-source) · [CLI](#command-line)

## From Tessera to Minecraft

**431,166 blocks** · 200 × 65 × 200 · 1,121 lines of Starlark

[![Tessera split view showing the Starlark code for the armillary sphere and a 3D preview of the entire walled garden](assets/showcase/editor.webp)](assets/showcase/editor.webp)

In Minecraft, the paths lead from the four domed towers to a golden armillary sphere above the central plaza.

[![Aerial view of the plaza in Minecraft with copper domes, tree-lined paths and the golden sphere](assets/showcase/panorama.webp)](assets/showcase/panorama.webp)

<p align="center">
  <a href="assets/showcase/armillary.webp"><img src="assets/showcase/armillary.webp" width="49%" alt="The golden armillary sphere above the central arch, seen from the main path"></a>
  <a href="assets/showcase/garden.webp"><img src="assets/showcase/garden.webp" width="49%" alt="A flowering cherry tree over a lily pond beside the garden steps"></a>
</p>

## Quick start

1. Download [Tessera.exe](https://github.com/un1kX/Tessera/releases/latest/download/Tessera.exe) for Windows x64 or [build it locally](#build-from-source). Run it from a writable folder so it can save your settings.
2. Open the scene dropdown in the upper left and choose **Village**. Tessera builds the scene automatically.
3. Change `floors=3` to `floors=2` in the eastern house definition. Press **Ctrl+Enter** to rebuild.
4. Inspect the result, check the build log for warnings, then press **Ctrl+S** to export.

Under **Settings → Export**, choose a filename, format, and optional WorldEdit folder. If you leave the folder unset, Tessera asks where to save each export.

> **Save your script separately.** Ctrl+S exports the schematic. Each scene keeps its own draft in memory until you close the app. Copy any code you want to keep into a UTF-8 `.star` file.

### Preview controls

| Action | Control |
| --- | --- |
| Orbit | Left-drag |
| Pan | Right-drag or middle-drag |
| Zoom | Mouse wheel |
| Reset the camera | Double-click the preview |
| Switch layout | **Code**, **Split**, or **3D** |

For textured previews, open **Settings → Preview** and select your Minecraft 26.4 client JAR. Tessera reads block models and textures locally. You can also load a resource pack ZIP or a folder of PNG textures. PNG folders use simplified geometry.

Preview uses an OpenGL 3.3 shader and keeps the mesh on the GPU between camera movements. If the shader is unavailable, Tessera falls back to CPU projection. Overlapping translucent surfaces can blend in a different order than in Minecraft.

## Your first script

Select **Blank**, paste the script below, and press **Ctrl+Enter**.

```python
terrain(-16, -16, 32, 32, base_y=2, amp=1.5, seed=19)

home = house(
    -6, -5, w=13, d=11, floors=2,
    facing="south", wood="spruce",
    mat="calcite", roof="deepslate_tile_stairs",
    search=2,
)

furnish_center(home, "table")
x, y, z = wall_point(home, "south", out=2)
path([(x, z), (x, 13)], width=3)
```

The house can shift up to two blocks along each horizontal axis to find a suitable site. The path uses the returned room’s center and southern edge, so it follows the entrance if the house moves. Set `search=0` to keep the exact coordinates.

Use `wall_point(room, wall, offset=0, out=0, rise=0)` to position details relative to a wall. It starts at the wall center on the floor block. Positive offsets move east along north/south walls and south along east/west walls. Positive `out` moves outside, and `rise=1` reaches the first air block.

Use `footprints_overlap(a, b, gap=3)` to check two regions in plan before building. It returns true if the lots intersect or have fewer than three empty cells between them on both axes. For details inside a finished room, `space_free(region(x,y,z,1,2,1))` checks two cells for blocks and reservations. Check the floor separately.

### Using an AI assistant

Click **Copy prompt** and paste the instructions into an AI assistant along with your build description. Review the generated Starlark, then paste it into Tessera. You can also read the [prompt and scripting reference](src/script/prompts/architect.txt) directly.

Run only scripts you trust. Large loops and scenes can consume substantial memory. The validator checks block states and common construction problems, but you should still inspect the build in Minecraft.

## Example scenes

| Script | What to explore |
| --- | --- |
| [Frostfall](examples/frostfall.star) | A winter lodge with twin paths around an ice sculpture and a lantern gate · [Editor view](assets/editor.png) |
| [Village](examples/village.star) | Three furnished homes, two market stalls and a path around the village well |
| [Riverside](examples/riverside.star) | A terraced cottage and watchtower overlooking an arched bridge and market |

## Build from source

On Windows x64, install stable Rust with the MSVC toolchain, Visual Studio Build Tools with the C++ workload, and the Windows SDK. Run these commands from the repository root in PowerShell.

```powershell
cargo test --locked
cargo build --release --locked
.\target\release\tessera.exe
```

To include the client model loading test, set `TESSERA_TEST_JAR` to the full path of your own Java 26.4 client JAR before running the tests.

## Command line

Build a schematic without opening the editor. From the repository root, run the following command after building the release executable.

```powershell
.\target\release\tessera.exe --build examples/frostfall.star frostfall.schem v3
```

The last argument accepts `v2` or `v3` and defaults to `v3`. The output path must end in `.schem`. The CLI refuses to overwrite an existing file. Validation warnings appear on standard error and do not prevent export.

## Project layout

| Path | Contents |
| --- | --- |
| [src/core](src/core/) | Voxel storage, palettes, road planning, validation, and schematic export |
| [src/world](src/world/) | Terrain, architecture, housing, and decoration |
| [src/script](src/script/) | Starlark bindings and the AI prompt |
| [src/ui](src/ui/) | Editor, settings, texture atlas, and 3D preview |
| [examples](examples/) | Starlark scenes embedded at build time |
| [tools](tools/) | Development utilities |

Local preferences are stored in `config/tessera.cfg` under the project root for Cargo builds or beside the standalone executable in its `config` folder.

## Credits

The Java 26.4 block state tables in [src/core/data](src/core/data/) are based on [misode/mcmeta](https://github.com/misode/mcmeta/tree/26.4-summary/blocks). Minecraft textures, models, and client files are not included.

Tessera is an independent project. It is not affiliated with or endorsed by Mojang or Microsoft.
