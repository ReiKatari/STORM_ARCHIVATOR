/// Parallel GF(2) CRC32 combine (standard zlib algorithm).
/// Given `crc1 = CRC32(A)`, `crc2 = CRC32(B)`, and `len2 = B.len()`,
/// computes `CRC32(A || B)` in O(log(len2)) time with zero re-reading.
const GF2_DIM: usize = 32;

#[inline]
fn gf2_matrix_times(mat: &[u32; GF2_DIM], mut vec: u32) -> u32 {
    let mut sum = 0u32;
    let mut idx = 0usize;
    while vec != 0 {
        if (vec & 1) != 0 {
            sum ^= mat[idx];
        }
        vec >>= 1;
        idx += 1;
    }
    sum
}

#[inline]
fn gf2_matrix_square(square: &mut [u32; GF2_DIM], mat: &[u32; GF2_DIM]) {
    for n in 0..GF2_DIM {
        square[n] = gf2_matrix_times(mat, mat[n]);
    }
}

pub fn crc32_combine(mut crc1: u32, crc2: u32, mut len2: u64) -> u32 {
    if len2 == 0 {
        return crc1;
    }

    let mut even = [0u32; GF2_DIM];
    let mut odd = [0u32; GF2_DIM];

    // Operator for one zero-bit (IEEE 802.3 CRC-32 polynomial reversed)
    odd[0] = 0xEDB8_8320;
    let mut row = 1u32;
    for slot in odd.iter_mut().skip(1) {
        *slot = row;
        row <<= 1;
    }

    // Operator for two zero-bits
    gf2_matrix_square(&mut even, &odd);
    // Operator for four zero-bits
    gf2_matrix_square(&mut odd, &even);

    loop {
        // Apply zeros operator for this bit of len2
        gf2_matrix_square(&mut even, &odd);
        if (len2 & 1) != 0 {
            crc1 = gf2_matrix_times(&even, crc1);
        }
        len2 >>= 1;
        if len2 == 0 {
            break;
        }

        gf2_matrix_square(&mut odd, &even);
        if (len2 & 1) != 0 {
            crc1 = gf2_matrix_times(&odd, crc1);
        }
        len2 >>= 1;
        if len2 == 0 {
            break;
        }
    }

    crc1 ^ crc2
}

#[inline]
pub fn crc32_fast(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_matches_linear() {
        let a = b"STORM ARCHIVATOR ultra fast parallel striped deflate chunk A! ";
        let b = b"And here is chunk B with completely different payload bytes 0123456789.";
        let mut full = Vec::new();
        full.extend_from_slice(a);
        full.extend_from_slice(b);
        let expected = crc32_fast(&full);
        let combined = crc32_combine(crc32_fast(a), crc32_fast(b), b.len() as u64);
        assert_eq!(combined, expected);
    }
}
