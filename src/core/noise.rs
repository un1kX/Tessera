/// Deterministic hash in [0.0, 1.0) for 2D integer coordinates.
pub fn hash2_f64(x: i32, z: i32, seed: u32) -> f64 {
    hash3_f64(x, 0, z, seed)
}

/// Deterministic hash in [0.0, 1.0) for 3D integer coordinates.
pub fn hash3_f64(x: i32, y: i32, z: i32, seed: u32) -> f64 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ (z as u32).wrapping_mul(2_147_483_647)
        ^ seed.wrapping_mul(1_274_126_177);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    // Divide by 2^32 so the result is strictly < 1.0 for every u32 including u32::MAX.
    (h as f64) / ((u32::MAX as f64) + 1.0)
}

#[inline]
fn smoothstep(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn value_noise2(x: f64, z: f64, seed: u32) -> f64 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let xf = smoothstep(x - xi as f64);
    let zf = smoothstep(z - zi as f64);

    let c00 = hash2_f64(xi, zi, seed);
    let c10 = hash2_f64(xi + 1, zi, seed);
    let c01 = hash2_f64(xi, zi + 1, seed);
    let c11 = hash2_f64(xi + 1, zi + 1, seed);

    lerp(lerp(c00, c10, xf), lerp(c01, c11, xf), zf)
}

fn value_noise3(x: f64, y: f64, z: f64, seed: u32) -> f64 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let zi = z.floor() as i32;
    let xf = smoothstep(x - xi as f64);
    let yf = smoothstep(y - yi as f64);
    let zf = smoothstep(z - zi as f64);

    let c000 = hash3_f64(xi, yi, zi, seed);
    let c100 = hash3_f64(xi + 1, yi, zi, seed);
    let c010 = hash3_f64(xi, yi + 1, zi, seed);
    let c110 = hash3_f64(xi + 1, yi + 1, zi, seed);
    let c001 = hash3_f64(xi, yi, zi + 1, seed);
    let c101 = hash3_f64(xi + 1, yi, zi + 1, seed);
    let c011 = hash3_f64(xi, yi + 1, zi + 1, seed);
    let c111 = hash3_f64(xi + 1, yi + 1, zi + 1, seed);

    let x00 = lerp(c000, c100, xf);
    let x10 = lerp(c010, c110, xf);
    let x01 = lerp(c001, c101, xf);
    let x11 = lerp(c011, c111, xf);

    lerp(lerp(x00, x10, yf), lerp(x01, x11, yf), zf)
}

/// 3-octave 2D FBM in [0.0, 1.0) for terrain elevation.
pub fn fbm2(x: f64, z: f64, seed: u32) -> f64 {
    let n1 = value_noise2(x, z, seed);
    let n2 = value_noise2(x * 2.07, z * 2.07, seed.wrapping_add(101));
    let n3 = value_noise2(x * 4.19, z * 4.19, seed.wrapping_add(313));
    n1 * 0.58 + n2 * 0.28 + n3 * 0.14
}

/// 2-octave 3D FBM in [0.0, 1.0) for block texturing and rock displacement.
pub fn fbm3(x: f64, y: f64, z: f64, seed: u32) -> f64 {
    let n1 = value_noise3(x, y, z, seed);
    let n2 = value_noise3(x * 2.13, y * 2.13, z * 2.13, seed.wrapping_add(101));
    n1 * 0.65 + n2 * 0.35
}

#[cfg(test)]
mod tests {
    use super::{fbm2, fbm3, hash2_f64, hash3_f64};

    #[test]
    fn hashes_are_deterministic_and_in_half_open_unit_interval() {
        for seed in [0, 7, 42, u32::MAX] {
            for z in -10..=10 {
                for x in -10..=10 {
                    let h2 = hash2_f64(x, z, seed);
                    assert_eq!(h2, hash2_f64(x, z, seed));
                    assert!((0.0..1.0).contains(&h2));

                    let h3 = hash3_f64(x, z, -x, seed);
                    assert_eq!(h3, hash3_f64(x, z, -x, seed));
                    assert!((0.0..1.0).contains(&h3));
                }
            }
        }
    }

    #[test]
    fn fbm_outputs_stay_in_unit_interval() {
        for i in -20..=20 {
            let v2 = fbm2(i as f64 * 0.13, -i as f64 * 0.17, 13);
            let v3 = fbm3(i as f64 * 0.11, i as f64 * 0.09, -i as f64 * 0.07, 17);
            assert!((0.0..1.0).contains(&v2));
            assert!((0.0..1.0).contains(&v3));
        }
    }
}