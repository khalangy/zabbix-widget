//! Rendu de l'icône de l'application : carré arrondi sombre, pastille orange et
//! deux barres (même dessin que `packaging/zabbix-widget.svg`).
//!
//! Sans dépendance, partagé entre le programme (icône de fenêtre) et `build.rs`
//! (icône de l'exécutable Windows).

#![allow(dead_code)]

/// Forme pleine : rectangle arrondi (`r` = rayon) ou disque (`rect` dégénéré).
struct Shape {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
    color: [u8; 3],
}

/// Formes dans un repère 64 x 64, de l'arrière vers l'avant.
const SHAPES: [Shape; 4] = [
    Shape { x0: 0.0, y0: 0.0, x1: 64.0, y1: 64.0, r: 14.0, color: [0x1e, 0x1e, 0x2e] },
    Shape { x0: 23.0, y0: 15.0, x1: 41.0, y1: 33.0, r: 9.0, color: [0xfa, 0xb3, 0x87] },
    Shape { x0: 14.0, y0: 40.0, x1: 50.0, y1: 45.0, r: 2.5, color: [0xcd, 0xd6, 0xf4] },
    Shape { x0: 20.0, y0: 49.0, x1: 44.0, y1: 53.0, r: 2.0, color: [0xa6, 0xad, 0xc8] },
];

fn covers(s: &Shape, px: f32, py: f32) -> bool {
    if px < s.x0 || px > s.x1 || py < s.y0 || py > s.y1 {
        return false;
    }
    let cx = px.clamp(s.x0 + s.r, s.x1 - s.r);
    let cy = py.clamp(s.y0 + s.r, s.y1 - s.r);
    (px - cx).powi(2) + (py - cy).powi(2) <= s.r * s.r
}

/// Image RGBA (non prémultipliée) `size` x `size`, anticrénelée 4 x 4.
pub fn render(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let scale = 64.0 / size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // Somme prémultipliée sur les sous-échantillons.
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    if let Some(s) = SHAPES.iter().rev().find(|s| covers(s, px, py)) {
                        r += s.color[0] as f32;
                        g += s.color[1] as f32;
                        b += s.color[2] as f32;
                        a += 1.0;
                    }
                }
            }
            if a == 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let total = (SS * SS) as f32;
                out.push((r / a).round() as u8);
                out.push((g / a).round() as u8);
                out.push((b / a).round() as u8);
                out.push((a / total * 255.0).round() as u8);
            }
        }
    }
    out
}

/// Fichier `.ico` (entrées BMP 32 bits) pour les tailles données (≤ 256).
pub fn ico(sizes: &[u32]) -> Vec<u8> {
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &size in sizes {
        let rgba = render(size);
        let mut img = Vec::new();
        // BITMAPINFOHEADER : la hauteur compte l'image et le masque AND.
        img.extend_from_slice(&40u32.to_le_bytes());
        img.extend_from_slice(&size.to_le_bytes());
        img.extend_from_slice(&(size * 2).to_le_bytes());
        img.extend_from_slice(&1u16.to_le_bytes());
        img.extend_from_slice(&32u16.to_le_bytes());
        img.extend_from_slice(&[0u8; 24]);
        // Pixels BGRA, lignes de bas en haut.
        for row in (0..size).rev() {
            for col in 0..size {
                let i = ((row * size + col) * 4) as usize;
                img.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
            }
        }
        // Masque AND à zéro : la transparence vient du canal alpha.
        let mask_row = size.div_ceil(32) * 4;
        img.extend(std::iter::repeat(0u8).take((mask_row * size) as usize));
        images.push(img);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&size, img) in sizes.iter().zip(&images) {
        out.push(if size >= 256 { 0 } else { size as u8 });
        out.push(if size >= 256 { 0 } else { size as u8 });
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_transparent_and_center_is_opaque() {
        let img = render(32);
        assert_eq!(img.len(), 32 * 32 * 4);
        assert_eq!(img[3], 0, "coin haut gauche transparent");
        // Pastille orange : (32, 24) sur 64 donne le pixel (16, 12) sur 32.
        let dot = ((12 * 32 + 16) * 4) as usize;
        assert_eq!(&img[dot..dot + 4], &[0xfa, 0xb3, 0x87, 255]);
    }

    #[test]
    fn ico_has_valid_directory() {
        let data = ico(&[16, 256]);
        assert_eq!(&data[..6], &[0, 0, 1, 0, 2, 0]);
        // Entree 256 : largeur codee 0, offset a l'interieur du fichier.
        assert_eq!(data[6 + 16], 0);
        let offset = u32::from_le_bytes(data[6 + 16 + 12..6 + 16 + 16].try_into().unwrap());
        assert!((offset as usize) < data.len());
    }
}
