//! gzip (RFC 1952) for P_GZDEC: the header by hand, the deflate stream with miniz_oxide.

use alloc::vec::Vec;

/// Error codes like m1n1's tinf ones: -3 bad data, -2 output too small (more than `max`).
pub const GZ_DATA_ERROR: i64 = -3;
pub const GZ_BUF_ERROR: i64 = -5;

pub fn gunzip(src: &[u8], max: usize) -> Result<Vec<u8>, i64> {
    if src.len() < 18 || src[0] != 0x1f || src[1] != 0x8b || src[2] != 8 {
        return Err(GZ_DATA_ERROR);
    }
    let flg = src[3];
    let mut at = 10usize;
    if flg & 4 != 0 {
        let xlen = u16::from_le_bytes([*src.get(at).ok_or(GZ_DATA_ERROR)?, *src.get(at + 1).ok_or(GZ_DATA_ERROR)?]);
        at += 2 + xlen as usize;
    }
    for bit in [8u8, 16] {
        if flg & bit != 0 {
            let z = src.get(at..).ok_or(GZ_DATA_ERROR)?.iter().position(|&b| b == 0).ok_or(GZ_DATA_ERROR)?;
            at += z + 1;
        }
    }
    if flg & 2 != 0 {
        at += 2;
    }
    if at + 8 > src.len() {
        return Err(GZ_DATA_ERROR);
    }
    let body = &src[at..src.len() - 8];
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, max).map_err(|e| match e.status {
        miniz_oxide::inflate::TINFLStatus::HasMoreOutput => GZ_BUF_ERROR,
        _ => GZ_DATA_ERROR,
    })?;
    let t = &src[src.len() - 8..];
    let crc = u32::from_le_bytes(t[..4].try_into().unwrap());
    let isize = u32::from_le_bytes(t[4..].try_into().unwrap());
    if crc32fast::hash(&out) != crc || out.len() as u32 != isize {
        return Err(GZ_DATA_ERROR);
    }
    Ok(out)
}
