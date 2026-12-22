use super::*;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

static DEFAULTS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("../../core/data/defaults.tsv")
        .lines()
        .filter_map(|s| s.split_once('\t'))
        .collect()
});

fn matches_rule(rule: &Value, props: &HashMap<&str, &str>) -> bool {
    if rule.is_null() {
        return true;
    }
    rule.as_object().is_some_and(|obj| {
        obj.iter().all(|(k, v)| match k.as_str() {
            "OR" => v
                .as_array()
                .is_some_and(|arr| arr.iter().any(|r| matches_rule(r, props))),
            "AND" => v
                .as_array()
                .is_some_and(|arr| arr.iter().all(|r| matches_rule(r, props))),
            _ => v
                .as_str()
                .is_some_and(|values| values.split('|').any(|x| props.get(k.as_str()) == Some(&x))),
        })
    })
}

fn vec3(v: &Value) -> Option<[f32; 3]> {
    Some([
        v[0].as_f64()? as f32,
        v[1].as_f64()? as f32,
        v[2].as_f64()? as f32,
    ])
}

fn rotate(p: &mut [f32; 3], origin: [f32; 3], axis: usize, angle: f32, rescale: bool) {
    if angle == 0.0 {
        return;
    }
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let (s, c) = angle.to_radians().sin_cos();
    let scale = if rescale {
        1.0 / c.abs().max(0.01)
    } else {
        1.0
    };
    let (x, y) = (p[a] - origin[a], p[b] - origin[b]);
    p[a] = origin[a] + scale * (x * c - y * s);
    p[b] = origin[b] + scale * (x * s + y * c);
}

pub(super) fn bake(full: &str, atlas: &AtlasLookup) -> Option<Vec<FaceQuad>> {
    let (id, extra) = full
        .strip_prefix("minecraft:")?
        .split_once('[')
        .unwrap_or((full.strip_prefix("minecraft:")?, ""));
    let state = atlas.models.get(&format!("blockstates/{id}"))?;
    let props: HashMap<_, _> = [
        DEFAULTS.get(id).copied().unwrap_or(""),
        extra.trim_end_matches(']'),
    ]
    .into_iter()
    .flat_map(|s| s.split(','))
    .filter_map(|s| s.split_once('='))
    .collect();
    let mut parts = Vec::new();
    if let Some(variants) = state["variants"].as_object() {
        let (_, part) = variants.iter().find(|(key, _)| {
            key.is_empty()
                || key.split(',').all(|kv| {
                    kv.split_once('=')
                        .is_some_and(|(k, v)| props.get(k) == Some(&v))
                })
        })?;
        parts.push(part);
    } else {
        for piece in state["multipart"].as_array()? {
            if matches_rule(&piece["when"], &props) {
                parts.push(&piece["apply"]);
            }
        }
    }
    let mut faces = Vec::new();
    for part in parts {
        let part = if part.is_array() { part.get(0)? } else { part };
        let mut path = part["model"].as_str()?;
        let mut textures = HashMap::new();
        let mut elements = None;
        // Child bindings take precedence. Bound parent and texture indirection
        // for malformed resource packs containing reference cycles.
        for _ in 0..24 {
            let model = atlas
                .models
                .get(&format!("models/{}", path.trim_start_matches("minecraft:")))?;
            if let Some(map) = model["textures"].as_object() {
                for (key, value) in map {
                    textures.entry(key.as_str()).or_insert(value.as_str()?);
                }
            }
            elements = elements.or_else(|| model["elements"].as_array());
            let Some(parent) = model["parent"].as_str() else {
                break;
            };
            path = parent;
        }
        for element in elements? {
            let lo = vec3(&element["from"])?;
            let hi = vec3(&element["to"])?;
            let rot = &element["rotation"];
            let pivot = vec3(&rot["origin"]).unwrap_or([8.; 3]);
            let axis = match rot["axis"].as_str() {
                Some("x") => 0,
                Some("z") => 2,
                _ => 1,
            };
            let angle = rot["angle"].as_f64().unwrap_or_default() as f32;
            for (name, face) in element["faces"].as_object()? {
                let idx = ["up", "down", "east", "west", "south", "north"]
                    .iter()
                    .position(|&n| n == name)?;
                let (_, mut normal, mut corners, _, _, _) = DIRS[idx];
                let mut key = face["texture"].as_str()?;
                for _ in 0..24 {
                    let Some(alias) = key.strip_prefix('#') else {
                        break;
                    };
                    key = textures.get(alias)?;
                }
                let tile = atlas.tile(
                    key.trim_start_matches("minecraft:")
                        .trim_start_matches("block/"),
                )?;
                let [u, v, r, b] = if face["uv"].is_array() {
                    let rect = vec3(&face["uv"])?;
                    let bottom = face["uv"][3].as_f64()? as f32;
                    let u = |x: f32| tile[0] + (tile[2] - tile[0]) * x / 16.;
                    let v = |y: f32| tile[1] + (tile[3] - tile[1]) * y / 16.;
                    [u(rect[0]), v(rect[1]), u(rect[2]), v(bottom)]
                } else {
                    crop_face_uv(tile, lo.map(|x| x / 16.), hi.map(|x| x / 16.), idx)
                };
                let mut uv = [[u, b], [r, b], [r, v], [u, v]];
                uv.rotate_right((face["rotation"].as_u64().unwrap_or(0) / 90 % 4) as usize);
                let transform = |p: &mut [f32; 3], vector: bool| {
                    rotate(
                        p,
                        if vector { [0.; 3] } else { pivot },
                        axis,
                        angle,
                        !vector && rot["rescale"] == true,
                    );
                    for (i, k) in ["x", "y", "z"].iter().enumerate() {
                        rotate(
                            p,
                            if vector { [0.; 3] } else { [8.; 3] },
                            i,
                            -(part[*k].as_f64().unwrap_or_default() as f32),
                            false,
                        );
                    }
                };
                transform(&mut normal, true);
                for p in &mut corners {
                    *p = std::array::from_fn(|i| lo[i] + p[i] * (hi[i] - lo[i]));
                    transform(p, false);
                    *p = p.map(|x| x / 16.);
                }
                let center = std::array::from_fn(|i| (corners[0][i] + corners[2][i]) * 0.5);
                let shade =
                    if element["shade"] == false || element["shade_direction_override"] == "up" {
                        1.0
                    } else {
                        0.81 + normal[1] * 0.19 + normal[0] * 0.05
                    };
                let tint = if face.get("tintindex").is_some() {
                    Color32::from_rgb(138, 196, 94)
                } else {
                    Color32::WHITE
                };
                faces.push(FaceQuad {
                    corners,
                    normal,
                    center,
                    uv,
                    color: shade_color(tint, shade),
                });
            }
        }
    }
    (!faces.is_empty()).then_some(faces)
}

// A PNG-only pack has no model graph. Use two double-sided diagonals
// with full UVs instead of stretching a flower over six faces of a cuboid.
pub(super) fn crossed_sprite(full: &str, atlas: &AtlasLookup) -> Option<Vec<FaceQuad>> {
    let base = crate::core::voxel::base_block_id(full);
    if !super::is_small_plant(base) || base.starts_with("minecraft:potted_") {
        return None;
    }
    let id = base.strip_prefix("minecraft:")?;
    let key = if id == "pointed_dripstone" {
        let direction = if full.contains("vertical_direction=down") {
            "down"
        } else {
            "up"
        };
        let thickness = full
            .split(['[', ',', ']'])
            .find_map(|s| s.strip_prefix("thickness="))
            .unwrap_or("tip");
        format!("pointed_dripstone_{direction}_{thickness}")
    } else {
        id.to_owned()
    };
    let [u, v, r, b] = atlas.tile(&key)?;
    let color = if matches!(id, "short_grass" | "fern" | "tall_grass") {
        Color32::from_rgb(138, 196, 94)
    } else {
        Color32::WHITE
    };
    let mut faces = Vec::new();
    for z in [0.05, 0.95] {
        let corners = [
            [0.05, 0., z],
            [0.95, 0., 1. - z],
            [0.95, 1., 1. - z],
            [0.05, 1., z],
        ];
        faces.push(FaceQuad {
            corners,
            normal: [0.; 3],
            center: [0.5; 3],
            uv: [[u, b], [r, b], [r, v], [u, v]],
            color,
        });
    }
    Some(faces)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_models() {
        let Some(jar) = std::env::var_os("TESSERA_TEST_JAR") else {
            return;
        };
        let ctx = egui::Context::default();
        let atlas = TextureAtlas::load_from_jar(&ctx, std::path::Path::new(&jar)).unwrap();
        for name in [
            "spruce_shelf[facing=north]",
            "poplar_wall_sign[facing=east]",
            "poppy",
            "pointed_dripstone[vertical_direction=down,thickness=tip]",
            "icicle",
            "ice_crystal",
            "wildflowers[flower_amount=4]",
            "iron_chain",
            "spruce_stairs[facing=north]",
            "waxed_copper_lantern",
        ] {
            let model = bake(&format!("minecraft:{name}"), &atlas.lookup)
                .unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                model
                    .iter()
                    .all(|face| face.uv.iter().flatten().all(|v| (0.0..=1.0).contains(v)))
            );
            if name == "poppy" {
                assert_eq!(model.len(), 4);
                assert!(model[0].normal[0].abs() > 0.6 && model[0].normal[2].abs() > 0.6);
            }
        }
        let out =
            crate::script::dsl::eval_script(crate::script::prompt::DEFAULT_SCRIPT, None).unwrap();
        let preview = PreviewMesh::from_grid(&out.grid, &atlas.lookup, true);
        assert!(preview.faces.len() > 500);
    }
}
