use crate::core::noise::fbm3;

#[derive(Debug, Clone)]
pub enum Palette {
    Single(String),
    Mix {
        entries: Vec<(String, u32)>,
        scale: f64,
        seed: u32,
    },
    Gradient {
        bottom: Vec<(String, u32)>,
        middle: Vec<(String, u32)>,
        top: Vec<(String, u32)>,
        scale: f64,
        seed: u32,
    },
}

impl Palette {
    pub fn single(block: impl Into<String>) -> Self {
        Self::Single(block.into())
    }

    pub fn sample(&self, x: i32, y: i32, z: i32, min_y: i32, max_y: i32) -> &str {
        match self {
            Self::Single(b) => b.as_str(),
            Self::Mix {
                entries,
                scale,
                seed,
            } => {
                let n = texture_quantile(
                    x as f64 * *scale,
                    y as f64 * *scale,
                    z as f64 * *scale,
                    *seed,
                );
                pick_weighted(entries, n)
            }
            Self::Gradient {
                bottom,
                middle,
                top,
                scale,
                seed,
            } => {
                let h = (max_y - min_y).max(1) as f64;
                let t = (y - min_y) as f64 / h;
                let jitter = (fbm3(
                    x as f64 * *scale,
                    y as f64 * *scale,
                    z as f64 * *scale,
                    *seed,
                ) - 0.5)
                    * 0.35;
                let band = (t + jitter).clamp(0.0, 1.0);
                let n = texture_quantile(
                    x as f64 * (*scale * 1.7),
                    y as f64 * (*scale * 1.7),
                    z as f64 * (*scale * 1.7),
                    seed.wrapping_add(7919),
                );
                if band < 0.33 {
                    pick_weighted(bottom, n)
                } else if band < 0.67 {
                    pick_weighted(middle, n)
                } else {
                    pick_weighted(top, n)
                }
            }
        }
    }
}

// Interpolating uniform samples compresses their distribution toward 0.5.
// Estimate the local variance from the trilinear weights of both FBM octaves,
// then use a normal CDF approximation to preserve rare palette entries.
fn texture_quantile(x: f64, y: f64, z: f64, seed: u32) -> f64 {
    fn energy(v: f64) -> f64 {
        let f = v - v.floor();
        let t = f * f * (3.0 - 2.0 * f);
        t * t + (1.0 - t) * (1.0 - t)
    }
    let variance = |k: f64| energy(x * k) * energy(y * k) * energy(z * k) / 12.0;
    let sigma = (0.65_f64.powi(2) * variance(1.0) + 0.35_f64.powi(2) * variance(2.13)).sqrt();
    let t = (fbm3(x, y, z, seed) - 0.5) / sigma;
    0.5 * (1.0 + (0.79788456 * (t + 0.044715 * t.powi(3))).tanh())
}

fn pick_weighted(entries: &[(String, u32)], value_0_1: f64) -> &str {
    if entries.is_empty() {
        return "minecraft:stone";
    }
    let total: u64 = entries.iter().map(|(_, w)| *w as u64).sum();
    if total == 0 {
        return entries[0].0.as_str();
    }
    let safe_v = if value_0_1.is_finite() {
        value_0_1.clamp(0.0, 0.999_999)
    } else {
        0.0
    };
    let target = (safe_v * total as f64) as u64;
    let mut acc = 0u64;
    for (block, w) in entries {
        acc += *w as u64;
        if target < acc {
            return block.as_str();
        }
    }
    entries.last().unwrap().0.as_str()
}

#[cfg(test)]
mod tests {
    use super::{Palette, pick_weighted};

    #[test]
    fn single_palette_always_returns_its_block() {
        let p = Palette::single("minecraft:cobblestone");
        assert_eq!(p.sample(1, 2, 3, 0, 10), "minecraft:cobblestone");
    }

    #[test]
    fn pick_weighted_handles_large_weights_and_nan() {
        let entries = vec![
            ("minecraft:stone".to_string(), u32::MAX),
            ("minecraft:granite".to_string(), u32::MAX),
        ];
        assert_eq!(pick_weighted(&entries, 0.0), "minecraft:stone");
        assert_eq!(pick_weighted(&entries, 0.9), "minecraft:granite");
        assert_eq!(pick_weighted(&entries, f64::NAN), "minecraft:stone");
    }

    #[test]
    fn pick_weighted_handles_empty_and_zero_weights() {
        assert_eq!(pick_weighted(&[], 0.5), "minecraft:stone");
        let zero = vec![("minecraft:dirt".to_string(), 0)];
        assert_eq!(pick_weighted(&zero, 0.5), "minecraft:dirt");
    }

    #[test]
    fn gradient_palette_selects_bottom_and_top_bands() {
        let p = Palette::Gradient {
            bottom: vec![("minecraft:deepslate".to_string(), 1)],
            middle: vec![("minecraft:stone".to_string(), 1)],
            top: vec![("minecraft:snow_block".to_string(), 1)],
            scale: 0.1,
            seed: 5,
        };
        assert_eq!(p.sample(0, 0, 0, 0, 100), "minecraft:deepslate");
        assert_eq!(p.sample(0, 100, 0, 0, 100), "minecraft:snow_block");
    }

    #[test]
    fn rare_accents_survive_noise_interpolation() {
        for scale in [0.15, 0.25, 0.45, 1.0] {
            let p = Palette::Mix {
                entries: vec![("a".into(), 5), ("b".into(), 90), ("c".into(), 5)],
                scale,
                seed: 42,
            };
            let mut counts = [0; 3];
            for x in -96..96 {
                for z in -96..96 {
                    counts[match p.sample(x, 0, z, 0, 1) {
                        "a" => 0,
                        "b" => 1,
                        _ => 2,
                    }] += 1;
                }
            }
            for i in [0, 2] {
                assert!(
                    (0.025..0.075).contains(&(counts[i] as f64 / 36864.0)),
                    "{scale} {counts:?}"
                );
            }
        }
    }
}
