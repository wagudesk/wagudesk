//! A default /favicon.ico for a built site that has none (browsers ask for
//! it on every visit: without it, a 404 in the console). A round dot in the
//! site's `params.theme.accent_deep` colour; a site's own
//! static/favicon.ico wins.

use std::fs;
use std::path::Path;

const SIZE: usize = 16;
const DEFAULT: [u8; 3] = [0x8f, 0x73, 0x40];

/// After a build: write `dest/favicon.ico` when the site did not bring one.
pub fn ensure(source: &Path, dest: &Path) -> std::io::Result<()> {
    let ico = dest.join("favicon.ico");
    if ico.exists() {
        return Ok(());
    }
    fs::write(ico, icon(colour(source)))
}

/// `params.theme.accent_deep` of the site's hugo.toml ("#rrggbb"), or the
/// template's.
fn colour(source: &Path) -> [u8; 3] {
    let parse = |s: &str| -> Option<[u8; 3]> {
        let h = s.trim().strip_prefix('#').filter(|h| h.len() == 6)?;
        let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some([b(0)?, b(2)?, b(4)?])
    };
    fs::read_to_string(source.join("hugo.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| {
            let theme = t.get("params")?.get("theme")?;
            parse(theme.get("accent_deep")?.as_str()?)
        })
        .unwrap_or(DEFAULT)
}

/// A 16×16 ICO (one 32-bit BMP image): a filled circle, transparent around.
fn icon([r, g, b]: [u8; 3]) -> Vec<u8> {
    let pixels = SIZE * SIZE * 4;
    let mask = SIZE * 4; // 1 bit per pixel, rows padded to 4 bytes
    let image = 40 + pixels + mask;
    let mut o = Vec::with_capacity(6 + 16 + image);
    // ICONDIR
    o.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    // ICONDIRENTRY: 16×16, no palette, 1 plane, 32 bpp, size, offset 22
    o.extend_from_slice(&[SIZE as u8, SIZE as u8, 0, 0, 1, 0, 32, 0]);
    o.extend_from_slice(&(image as u32).to_le_bytes());
    o.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER (height doubled: colour + mask)
    o.extend_from_slice(&40u32.to_le_bytes());
    o.extend_from_slice(&(SIZE as i32).to_le_bytes());
    o.extend_from_slice(&(2 * SIZE as i32).to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&32u16.to_le_bytes());
    o.extend_from_slice(&[0; 4]); // BI_RGB
    o.extend_from_slice(&((pixels + mask) as u32).to_le_bytes());
    o.extend_from_slice(&[0; 16]);
    // Pixels, bottom row first, BGRA; the edge softened.
    let c = (SIZE as f32 - 1.0) / 2.0;
    for y in (0..SIZE).rev() {
        for x in 0..SIZE {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let a = (7.5 - d).clamp(0.0, 1.0);
            o.extend_from_slice(&[b, g, r, (a * 255.0).round() as u8]);
        }
    }
    // AND mask: all zero (the alpha channel decides).
    o.extend(std::iter::repeat_n(0, mask));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_one_unless_the_site_has_its_own() {
        let dir = std::env::temp_dir().join(format!("mcp-site-favicon-{}", std::process::id()));
        let (src, dest) = (dir.join("src"), dir.join("dest"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        fs::write(src.join("hugo.toml"), "[params.theme]\naccent_deep = \"#102030\"\n").unwrap();
        ensure(&src, &dest).unwrap();
        let ico = fs::read(dest.join("favicon.ico")).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(ico.len(), 6 + 16 + 40 + 16 * 16 * 4 + 64);
        // The middle pixel: the site's colour (BGRA), opaque.
        let mid = 6 + 16 + 40 + (8 * 16 + 8) * 4;
        assert_eq!(&ico[mid..mid + 4], &[0x30, 0x20, 0x10, 255]);
        // A corner: transparent.
        assert_eq!(ico[6 + 16 + 40 + 3], 0);
        // The site's own icon is kept.
        fs::write(dest.join("favicon.ico"), b"mine").unwrap();
        ensure(&src, &dest).unwrap();
        assert_eq!(fs::read(dest.join("favicon.ico")).unwrap(), b"mine");
        // No theme colour: the template's.
        assert_eq!(colour(&dir), DEFAULT);
        let _ = fs::remove_dir_all(&dir);
    }
}
