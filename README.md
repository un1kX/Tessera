<img src="assets/tessera.png" width="88" alt="Tessera logo">

# Tessera

Tessera is a desktop editor for building **Minecraft Java Edition 26.4** schematics with Starlark. Write a script, inspect the result in 3D, and export a WorldEdit-compatible `.schem` file in Sponge v2 or v3 format.

A single script can shape terrain, find a dry building site, raise a house, furnish its rooms, and connect the entrance to a path. Set a seed to reproduce a landscape while you experiment with the architecture.

[Quick start](#quick-start) · [First script](#your-first-script) · [Examples](#example-scenes) · [Build from source](#build-from-source) · [Command line](#command-line)

## Quick start

1. On Windows x64, download `Tessera.exe` from the repository’s **Releases** page when a build is available, or [build it locally](#build-from-source). Run it from a writable folder so it can save your settings.
2. Open the scene dropdown in the upper left and choose **Village**. Tessera builds the scene automatically.
3. Change `floors=3` to `floors=2` in the eastern house definition. Press **Ctrl+Enter** to rebuild.
4. Inspect the result, check the build log for warnings, then press **Ctrl+S** to export.

The interface is currently in Russian. Under **Настройки → Экспорт** (Settings → Export), choose a filename, format, and optional WorldEdit folder. If you leave the folder unset, Tessera asks where to save each export.

> **Save your script separately.** Ctrl+S exports the schematic. Each scene keeps its own draft in memory until you close the app. Copy any code you want to keep into a UTF-8 `.star` file.

### Preview controls

| Action | Control |
| --- | --- |
| Orbit | Left-drag |
| Pan | Right-drag or middle-drag |
| Zoom | Mouse wheel |
| Reset the camera | Double-click the preview |
| Switch layout | **Код** (Code), **Вместе** (Split), or **3D** |

For textured previews, open **Настройки → Предпросмотр** (Settings → Preview) and select your Minecraft 26.4 client JAR. Tessera reads block models and textures locally. You can also load a resource pack ZIP or a folder of PNG textures. PNG folders use simplified geometry.

## Your first script

Select **Чистый лист** (Blank), paste the script below, and press **Ctrl+Enter**.

```python
terrain(-16, -16, 32, 32, base_y=2, amp=1.5, seed=19)

home = house(
    -6, -5, w=13, d=11, floors=2,
    facing="south", wood="spruce",
    mat="calcite", roof="deepslate_tile_stairs",
    search=2,
)

furnish_center(home, "table")
path([(home.cx, home.max_z + 2), (home.cx, 13)], width=3)
```

The house can shift up to two blocks along each horizontal axis to find a suitable site. The path uses the returned room’s center and southern edge, so it follows the entrance if the house moves. Set `search=0` to keep the exact coordinates.

### Using an AI assistant

Click **Копировать промпт** (Copy prompt) and paste the instructions into an AI assistant along with your build description. Review the generated Starlark, then paste it into Tessera. You can also read the [prompt and scripting reference](src/script/prompts/architect.txt) directly.

Run only scripts you trust. Large loops and scenes can consume substantial memory. The validator checks block states and common construction problems, but you should still inspect the build in Minecraft.

## Example scenes

| Script | What to explore |
| --- | --- |
| [Frostfall](examples/frostfall.star) | A winter lodge with snow cover, ice crystals, and hanging copper lanterns |
| [Village](examples/village.star) | Three houses with different roof styles and material palettes around a village green |
| [Riverside](examples/riverside.star) | A custom cottage, watchtower, river crossing, and well plaza |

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
