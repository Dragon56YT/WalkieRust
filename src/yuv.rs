//! Conversión RGB ↔ NV12 (BT.601, rango limitado) y detección de NAL H.264.
//! Puro y sin plataforma para poder probarlo.

/// `w` y `h` pares. `stride` = ancho de origen en píxeles (permite recortar).
pub fn rgb_to_nv12(rgb: &[u8], stride: usize, w: usize, h: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    for y in 0..h {
        let row = &rgb[y * stride * 3..][..w * 3];
        for (x, p) in row.chunks_exact(3).enumerate() {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            luma[y * w + x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if y % 2 == 0 && x % 2 == 0 {
                let i = (y / 2) * w + x;
                chroma[i] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                chroma[i + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    }
}

/// `stride` en bytes; el plano UV empieza en `stride * coded_h`.
pub fn nv12_to_rgb(
    data: &[u8],
    stride: usize,
    coded_h: usize,
    w: usize,
    h: usize,
) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || stride < w || data.len() < stride * coded_h + stride * h.div_ceil(2) {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let c = 298 * (data[y * stride + x] as i32 - 16);
            let uv = stride * coded_h + (y / 2) * stride + (x & !1);
            let (d, e) = (data[uv] as i32 - 128, data[uv + 1] as i32 - 128);
            let px = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
            out.extend_from_slice(&[px(c + 409 * e), px(c - 100 * d - 208 * e), px(c + 516 * d)]);
        }
    }
    Some(out)
}

/// ¿Hay un NAL de este tipo en el flujo Annex B? (5 = IDR, 7 = SPS)
pub fn has_nal(data: &[u8], kind: u8) -> bool {
    data.windows(4)
        .any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && w[3] & 0x1F == kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colores_ida_y_vuelta() {
        for color in [[0u8, 0, 0], [255, 255, 255], [200, 30, 40], [20, 180, 90]] {
            let rgb: Vec<u8> = color.iter().copied().cycle().take(6 * 4 * 3).collect();
            let mut nv = Vec::new();
            rgb_to_nv12(&rgb, 6, 4, 4, &mut nv); // recorta 6 → 4
            let back = nv12_to_rgb(&nv, 4, 4, 4, 4).unwrap();
            for (a, b) in back.iter().zip(color.iter().cycle()) {
                assert!(a.abs_diff(*b) <= 4, "{color:?}: {a} != {b}");
            }
        }
    }

    #[test]
    fn detecta_idr() {
        assert!(has_nal(&[0, 0, 0, 1, 0x65, 9], 5));
        assert!(!has_nal(&[0, 0, 0, 1, 0x41, 9], 5));
    }
}
