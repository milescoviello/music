//! The document the pass makes is `music_core::analysis::Analysis`, shared with the server
//! and the apps; here are the encodings the pass and the server's store use for its parts.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub use music_core::analysis::*;

/// Bytes to base64.
pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Little-endian u32s to base64.
pub fn encode_u32(values: &[u32]) -> String {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

/// The levels as the store keeps them: little-endian half floats.
pub fn levels_f16(levels: &[f32]) -> Vec<u8> {
    levels
        .iter()
        .flat_map(|v| half::f16::from_f32(*v).to_le_bytes())
        .collect()
}

/// Little-endian f32s, as the store keeps vectors and beats.
pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u32s_and_levels_go_through_base64_and_half_floats() {
        let values = [0u32, 1, 0xdead_beef, u32::MAX];
        assert_eq!(decode_u32(&encode_u32(&values)), values);
        let bytes = levels_f16(&[-40.0, -12.5]);
        assert_eq!(bytes.len(), 4);
        assert_eq!(half::f16::from_le_bytes([bytes[2], bytes[3]]).to_f32(), -12.5);
    }
}
