use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};

// Calm, low-saturation dark slate syntax palette (no neon glare).
const COL_TEXT: Color32 = Color32::from_rgb(214, 219, 226);
const COL_COMMENT: Color32 = Color32::from_rgb(137, 148, 166);
const COL_STRING: Color32 = Color32::from_rgb(144, 184, 128);
const COL_KEYWORD: Color32 = Color32::from_rgb(184, 134, 198);
const COL_BUILTIN: Color32 = Color32::from_rgb(112, 162, 210);
const COL_FN_DEF: Color32 = Color32::from_rgb(216, 192, 132);
const COL_NUMBER: Color32 = Color32::from_rgb(206, 152, 108);

pub fn highlight_starlark(code: &str, font_size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font_id = FontId::monospace(font_size);
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut expect_def_name = false;

    let push = |job: &mut LayoutJob, text: &str, color: Color32| {
        if !text.is_empty() {
            job.append(
                text,
                0.0,
                TextFormat {
                    font_id: font_id.clone(),
                    color,
                    ..Default::default()
                },
            );
        }
    };

    while i < len {
        let b = bytes[i];
        if b == b'#' {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            push(&mut job, &code[start..i], COL_COMMENT);
            expect_def_name = false;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            let is_triple = i + 2 < len && bytes[i + 1] == quote && bytes[i + 2] == quote;
            if is_triple {
                i += 3;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if i + 2 < len
                        && bytes[i] == quote
                        && bytes[i + 1] == quote
                        && bytes[i + 2] == quote
                    {
                        i += 3;
                        break;
                    }
                    i += 1;
                }
            } else {
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    if bytes[i] == b'\n' {
                        break;
                    }
                    i += 1;
                }
            }
            push(&mut job, &code[start..i], COL_STRING);
            expect_def_name = false;
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            push(&mut job, &code[start..i], COL_NUMBER);
            expect_def_name = false;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &code[start..i];
            let color = if expect_def_name {
                expect_def_name = false;
                COL_FN_DEF
            } else if is_keyword(word) {
                if word == "def" {
                    expect_def_name = true;
                }
                COL_KEYWORD
            } else if is_builtin(word) {
                COL_BUILTIN
            } else {
                COL_TEXT
            };
            push(&mut job, word, color);
            continue;
        }
        if !b.is_ascii_whitespace() {
            expect_def_name = false;
        }
        let ch_len = code[i..].chars().next().map_or(1, char::len_utf8);
        push(&mut job, &code[i..i + ch_len], COL_TEXT);
        i += ch_len;
    }

    job
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "def"
            | "return"
            | "for"
            | "in"
            | "if"
            | "elif"
            | "else"
            | "and"
            | "or"
            | "not"
            | "True"
            | "False"
            | "None"
            | "pass"
            | "break"
            | "continue"
    )
}

fn is_builtin(w: &str) -> bool {
    matches!(
        w,
        // Palettes & regions
        "palette_mix"
            | "palette_gradient"
            | "region"
            | "wall_point"
            | "footprints_overlap"
            | "space_free"
            // Spatial & connection graph
            | "spatial_count"
            | "spatial_overlap_count"
            | "spatial_register"
            | "spatial_last_id"
            | "connection_port"
            | "connect_ports"
            | "connection_port_count"
            | "connection_count"
            | "connected_object_count"
            | "auto_connect_ports"
            | "connection_graph_valid"
            // Architecture & interiors
            | "snow_cover" | "pendant" | "ice_crystal" | "icicle"
            | "set_block"
            | "place"
            | "slab"
            | "stair"
            | "fill_box"
            | "clear_box"
            | "walls"
            | "foundation"
            | "room"
            | "frame"
            | "trim_ledge"
            | "buttress"
            | "cylinder"
            | "tower"
            | "balcony"
            | "porch"
            | "chimney"
            | "gable_roof"
            | "hip_roof"
            | "cone_roof"
            | "arch"
            | "staircase"
            | "room_staircase"
            | "door"
            | "double_door"
            | "house"
            | "find_site"
            | "room_door"
            | "window"
            | "room_window"
            | "bed"
            | "furnish_wall"
            | "furnish_center"
            // Landscape, roads & primitives
            | "terrain"
            | "flatten_pad"
            | "plaza"
            | "river"
            | "mountain"
            | "cave"
            | "height_at"
            | "floor_at"
            | "rock"
            | "path"
            | "road"
            | "bridge"
            | "planned_road"
            | "build_road"
            | "build_path"
            | "build_stairs_between"
            | "build_bridge_with_piers"
            | "level_area"
            | "vines"
            | "scatter"
            | "tree"
            | "lamp_post"
            | "prop"
            // Math & Starlark std
            | "log"
            | "print"
            | "PI"
            | "sin"
            | "cos"
            | "atan2"
            | "sqrt"
            | "pow"
            | "floor"
            | "ceil"
            | "round"
            | "clamp"
            | "lerp"
            | "radians"
            | "degrees"
            | "noise2"
            | "rand"
            | "range"
            | "len"
            | "abs"
            | "min"
            | "max"
            | "int"
            | "float"
            | "str"
            | "enumerate"
            | "zip"
            | "sorted"
    )
}
