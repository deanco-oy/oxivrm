//! The numbers by which files refer to the parts of a 3D model.

/// The number of a part of a model whose settings don't list it: a hash of its class and place.
pub fn hashed(class: &str, place: &str) -> i64 {
    xxh64(format!("Type:{class}->{place}").as_bytes()) as i64
}

const P: [u64; 5] = [
    0x9E37_79B1_85EB_CA87,
    0xC2B2_AE3D_27D4_EB4F,
    0x1656_67B1_9E37_79F9,
    0x85EB_CA77_C2B2_AE63,
    0x27D4_EB2F_1656_67C5,
];

/// XXH64 with a seed of 0, after its public specification.
fn xxh64(bytes: &[u8]) -> u64 {
    let word = |b: &[u8]| u64::from_le_bytes(std::array::from_fn(|i| b[i]));
    let round =
        |sum: u64, lane: u64| sum.wrapping_add(lane.wrapping_mul(P[1])).rotate_left(31).wrapping_mul(P[0]);
    let mut rest = bytes;
    let mut hash = P[4];
    if bytes.len() >= 32 {
        let mut sums = [P[0].wrapping_add(P[1]), P[1], 0, 0u64.wrapping_sub(P[0])];
        while rest.len() >= 32 {
            for (i, sum) in sums.iter_mut().enumerate() {
                *sum = round(*sum, word(&rest[i * 8..]));
            }
            rest = &rest[32..];
        }
        hash = [1, 7, 12, 18].iter().zip(sums).fold(0, |h, (r, s)| s.rotate_left(*r).wrapping_add(h));
        for sum in sums {
            hash = (hash ^ round(0, sum)).wrapping_mul(P[0]).wrapping_add(P[3]);
        }
    }
    hash = hash.wrapping_add(bytes.len() as u64);
    while rest.len() >= 8 {
        hash = (hash ^ round(0, word(rest))).rotate_left(27).wrapping_mul(P[0]).wrapping_add(P[3]);
        rest = &rest[8..];
    }
    if rest.len() >= 4 {
        let lane = u64::from(u32::from_le_bytes(std::array::from_fn(|i| rest[i])));
        hash = (hash ^ lane.wrapping_mul(P[0])).rotate_left(23).wrapping_mul(P[1]).wrapping_add(P[2]);
        rest = &rest[4..];
    }
    for byte in rest {
        hash = (hash ^ u64::from(*byte).wrapping_mul(P[4])).rotate_left(11).wrapping_mul(P[0]);
    }
    hash = (hash ^ (hash >> 33)).wrapping_mul(P[1]);
    hash = (hash ^ (hash >> 29)).wrapping_mul(P[2]);
    hash ^ (hash >> 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_are_those_of_the_editor() {
        assert_eq!(xxh64(b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64(b"abc"), 0x44BC_2CF5_AD77_0999);
        // The root of every model has these.
        assert_eq!(hashed("GameObject", "//RootNode/root0"), 919132149155446097);
        assert_eq!(hashed("Transform", "//RootNode/root/Transform0"), -8679921383154817045);
    }
}
