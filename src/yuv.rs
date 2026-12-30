//! Conversión RGB ↔ NV12 (BT.601, rango limitado) y detección de NAL H.264.
//! Puro y sin plataforma para poder probarlo.

/// `w` y `h` pares. `stride` = ancho de origen en píxeles (permite recortar).
/// Procesa bloques 2×2 sin ramas dentro del bucle interno (~2-3× más rápido en CPU).
pub fn rgb_to_nv12(rgb: &[u8], stride: usize, w: usize, h: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    let row_stride_b = stride * 3;
    let w2 = w & !1;
    let h2 = h & !1;
    for y in (0..h2).step_by(2) {
        let src0 = &rgb[y * row_stride_b..][..w2 * 3];
        let src1 = &rgb[(y + 1) * row_stride_b..][..w2 * 3];
        let (l0_full, l1_full) = luma[y * w..(y + 2) * w].split_at_mut(w);
        let l0 = &mut l0_full[..w2];
        let l1 = &mut l1_full[..w2];
        let c_row = &mut chroma[(y / 2) * w..][..w2];
        for x in (0..w2).step_by(2) {
            let sx = x * 3;
            let (r00, g00, b00) = (src0[sx] as i32, src0[sx + 1] as i32, src0[sx + 2] as i32);
            let (r01, g01, b01) = (
                src0[sx + 3] as i32,
                src0[sx + 4] as i32,
                src0[sx + 5] as i32,
            );
            let (r10, g10, b10) = (src1[sx] as i32, src1[sx + 1] as i32, src1[sx + 2] as i32);
            let (r11, g11, b11) = (
                src1[sx + 3] as i32,
                src1[sx + 4] as i32,
                src1[sx + 5] as i32,
            );
            l0[x] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16) as u8;
            l0[x + 1] = (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16) as u8;
            l1[x] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16) as u8;
            l1[x + 1] = (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16) as u8;
            c_row[x] = (((-38 * r00 - 74 * g00 + 112 * b00 + 128) >> 8) + 128) as u8;
            c_row[x + 1] = (((112 * r00 - 94 * g00 - 18 * b00 + 128) >> 8) + 128) as u8;
        }
    }
}

/// `stride` en bytes; el plano UV empieza en `stride * coded_h`.
/// Escritura directa por pares de píxeles (sin `extend_from_slice` por píxel).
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
    let mut out = vec![0u8; w * h * 3];
    let uv_base = stride * coded_h;
    let w_pairs = w / 2;
    let px = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
    for y in 0..h {
        let y_row = &data[y * stride..][..w];
        let uv_row = &data[uv_base + (y / 2) * stride..][..w_pairs * 2];
        let dst_row = &mut out[y * w * 3..][..w * 3];
        for p in 0..w_pairs {
            let x = p * 2;
            let d = uv_row[x] as i32 - 128;
            let e = uv_row[x + 1] as i32 - 128;
            let r_off = 409 * e;
            let g_off = -100 * d - 208 * e;
            let b_off = 516 * d;
            let c0 = 298 * (y_row[x] as i32 - 16);
            let c1 = 298 * (y_row[x + 1] as i32 - 16);
            let di = p * 6;
            dst_row[di] = px(c0 + r_off);
            dst_row[di + 1] = px(c0 + g_off);
            dst_row[di + 2] = px(c0 + b_off);
            dst_row[di + 3] = px(c1 + r_off);
            dst_row[di + 4] = px(c1 + g_off);
            dst_row[di + 5] = px(c1 + b_off);
        }
        if w & 1 != 0 {
            let x = w - 1;
            let uv_i = uv_base + (y / 2) * stride + (x & !1);
            let d = data[uv_i] as i32 - 128;
            let e = data[uv_i + 1] as i32 - 128;
            let c = 298 * (y_row[x] as i32 - 16);
            let di = x * 3;
            dst_row[di] = px(c + 409 * e);
            dst_row[di + 1] = px(c - 100 * d - 208 * e);
            dst_row[di + 2] = px(c + 516 * d);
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
