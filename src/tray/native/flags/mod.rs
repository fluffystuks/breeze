const CODES: &[u8] = include_bytes!("codes.txt");
const TILE: usize = 32 * 24 * 3;
const PIXELS: &[u8; CODES.len() / 2 * TILE] = include_bytes!("flags.bgr");

pub(super) fn flag(text: &str) -> Option<&'static [u8]> {
    let mut chars = text.chars();
    let mut code = [0; 2];
    for byte in &mut code {
        let c = chars.next()?;
        if !('🇦'..='🇿').contains(&c) {
            return None;
        }
        *byte = b'A' + (c as u32 - '🇦' as u32) as u8;
    }
    let i = CODES.chunks_exact(2).position(|pair| pair == code)?;
    Some(&PIXELS[i * TILE..(i + 1) * TILE])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_pairs_only() {
        let de = flag("🇩🇪 ⚡ Германия").unwrap();
        assert_eq!(&de[..3], &[1, 0, 0]);
        assert_eq!(&de[12 * 96..12 * 96 + 3], &[0, 0, 255]);
        assert!(flag("🇧🇷").is_some());
        for text in ["DE", "🇩", "🇩⚡", "🇿🇿", "Германия"] {
            assert!(flag(text).is_none());
        }
    }
}
