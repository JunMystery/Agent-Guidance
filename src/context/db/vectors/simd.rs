//! Vector similarity kernels: runtime AVX2+FMA on x86_64, 4-way unrolled portable fallback,
//! and contiguous Int8 (SQ8) quantization helpers.

/// Computes dot product over two f32 slices using 4-way unrolled accumulation
/// (with explicit AVX2+FMA fast path on x86_64 when supported at runtime).
#[inline]
pub fn dot_similarity(v1: &[f32], v2: &[f32]) -> f32 {
    if v1.len() != v2.len() || v1.is_empty() {
        return 0.0;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            // SAFETY: Guarded by runtime avx2+fma detection and equal slice length.
            return unsafe { dot_similarity_avx2(v1, v2) };
        }
    }
    dot_similarity_scalar(v1, v2)
}

#[inline]
fn dot_similarity_scalar(v1: &[f32], v2: &[f32]) -> f32 {
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let (chunks1, rem1) = v1.as_chunks::<4>();
    let (chunks2, rem2) = v2.as_chunks::<4>();
    for (a, b) in chunks1.iter().zip(chunks2.iter()) {
        acc0 += a[0] * b[0];
        acc1 += a[1] * b[1];
        acc2 += a[2] * b[2];
        acc3 += a[3] * b[3];
    }
    let mut rem = 0.0f32;
    for (&a, &b) in rem1.iter().zip(rem2.iter()) {
        rem += a * b;
    }
    (acc0 + acc1) + (acc2 + acc3) + rem
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dot_similarity_avx2(v1: &[f32], v2: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let len = v1.len();
    let mut i = 0usize;
    let mut acc = _mm256_setzero_ps();
    while i + 8 <= len {
        let a = unsafe { _mm256_loadu_ps(v1.as_ptr().add(i)) };
        let b = unsafe { _mm256_loadu_ps(v2.as_ptr().add(i)) };
        acc = _mm256_fmadd_ps(a, b, acc);
        i += 8;
    }
    let hi = _mm256_extractf128_ps::<1>(acc);
    let lo = _mm256_castps256_ps128(acc);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(sum128);
    let sums = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_movehl_ps(sums, sums);
    let mut total = _mm_cvtss_f32(_mm_add_ss(sums, shuf2));
    while i < len {
        total += v1[i] * v2[i];
        i += 1;
    }
    total
}

/// Computes dot product directly over raw little-endian f32 byte slice without heap allocation
/// using 4-way unrolled accumulation.
#[inline]
pub fn dot_similarity_bytes(v1: &[f32], bytes: &[u8]) -> f32 {
    if v1.len() * 4 != bytes.len() || v1.is_empty() {
        return 0.0;
    }
    let (byte_chunks, _) = bytes.as_chunks::<16>();
    let (vec_chunks, vec_rem) = v1.as_chunks::<4>();
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    for (v, b) in vec_chunks.iter().zip(byte_chunks.iter()) {
        let b0 = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let b1 = f32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let b2 = f32::from_le_bytes([b[8], b[9], b[10], b[11]]);
        let b3 = f32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        acc0 += v[0] * b0;
        acc1 += v[1] * b1;
        acc2 += v[2] * b2;
        acc3 += v[3] * b3;
    }
    let rem_bytes = &bytes[byte_chunks.len() * 16..];
    let (rem_chunks, _) = rem_bytes.as_chunks::<4>();
    let mut rem = 0.0f32;
    for (&a, &c) in vec_rem.iter().zip(rem_chunks.iter()) {
        rem += a * f32::from_le_bytes(c);
    }
    (acc0 + acc1) + (acc2 + acc3) + rem
}

pub fn bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks.iter().map(|&chunk| f32::from_le_bytes(chunk)).collect()
}

pub fn cosine_similarity(v1: &[f32], v2: &[f32]) -> f32 {
    if v1.len() != v2.len() || v1.is_empty() {
        return 0.0;
    }
    let dot = dot_similarity(v1, v2);
    let norm1 = dot_similarity(v1, v1).sqrt();
    let norm2 = dot_similarity(v2, v2).sqrt();
    if norm1 == 0.0 || norm2 == 0.0 || !norm1.is_finite() || !norm2.is_finite() {
        return 0.0;
    }
    let sim = dot / (norm1 * norm2);
    if sim.is_finite() { sim } else { 0.0 }
}

/// Quantizes `vec` symmetrically into `out_i8` (same length as `vec`) and returns its dequant scale.
///
/// Non-finite elements (`NaN`/`±Inf`) are excluded from the scale computation and quantized
/// to `0`, so a single corrupt coordinate cannot zero out (or poison) the whole row. The
/// exact f32 re-score still sees the original values. Always pushes exactly `vec.len()` bytes.
#[inline]
pub(crate) fn quantize_row_sq8_into(vec: &[f32], out_i8: &mut Vec<i8>) -> f32 {
    let max_abs = vec
        .iter()
        .filter(|v| v.is_finite())
        .fold(0.0f32, |m, &v| m.max(v.abs()));
    if max_abs == 0.0 || !max_abs.is_finite() {
        out_i8.extend(std::iter::repeat_n(0i8, vec.len()));
        return 0.0;
    }
    let scale = max_abs / 127.0;
    let inv = 127.0 / max_abs;
    out_i8.extend(vec.iter().map(|&v| {
        if v.is_finite() {
            (v * inv).round().clamp(-127.0, 127.0) as i8
        } else {
            0i8
        }
    }));
    scale
}

/// 4-way unrolled dot product between an `f32` query and a contiguous SQ8 `i8` row slice.
#[inline]
pub(crate) fn sq8_dot_f32(query: &[f32], q_row: &[i8], scale: f32) -> f32 {
    if !scale.is_finite() || scale <= 0.0 || q_row.len() != query.len() || query.is_empty() {
        return 0.0;
    }
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let (q_chunks, q_rem) = query.as_chunks::<4>();
    let (d_chunks, d_rem) = q_row.as_chunks::<4>();
    for (q, d) in q_chunks.iter().zip(d_chunks.iter()) {
        acc0 += q[0] * (d[0] as f32);
        acc1 += q[1] * (d[1] as f32);
        acc2 += q[2] * (d[2] as f32);
        acc3 += q[3] * (d[3] as f32);
    }
    let mut rem = 0.0f32;
    for (&q, &d) in q_rem.iter().zip(d_rem.iter()) {
        rem += q * (d as f32);
    }
    let score = ((acc0 + acc1) + (acc2 + acc3) + rem) * scale;
    if score.is_finite() { score } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dot_and_cosine_parity_and_edge_cases() {
        let a: Vec<f32> = (0..387).map(|i| (i as f32 * 0.013).sin()).collect();
        let b: Vec<f32> = (0..387).map(|i| (i as f32 * 0.021).cos()).collect();
        let fast = dot_similarity(&a, &b);
        let scalar = dot_similarity_scalar(&a, &b);
        assert!((fast - scalar).abs() < 1e-4, "fast={fast} scalar={scalar}");

        assert_eq!(dot_similarity(&[], &[]), 0.0);
        assert_eq!(dot_similarity(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(dot_similarity_bytes(&[1.0], &[0u8; 3]), 0.0);

        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        assert_eq!(cosine_similarity(&[1.0, 0.0], &[1.0]), 0.0);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine_similarity(&[f32::INFINITY, 0.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine_similarity(&[f32::NAN, 1.0], &[1.0, 0.0]), 0.0);
        assert!((cosine_similarity(&[1.0, 2.0], &[-1.0, -2.0]) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_sq8_quantization_ranking_symmetry_and_edge_cases() {
        let base: Vec<f32> = (0..128).map(|i| (i as f32 * 0.1).sin()).collect();
        let near: Vec<f32> = base.iter().enumerate().map(|(i, &x)| x + 0.05 * (i as f32).cos()).collect();
        let far: Vec<f32> = (0..128).map(|i| (i as f32 * 0.37).cos()).collect();
        let mut buf = Vec::with_capacity(256);
        let s_near = quantize_row_sq8_into(&near, &mut buf);
        let s_far = quantize_row_sq8_into(&far, &mut buf);
        assert!(sq8_dot_f32(&base, &buf[..128], s_near) > sq8_dot_f32(&base, &buf[128..], s_far));
        assert!((sq8_dot_f32(&base, &buf[..128], s_near) - dot_similarity(&base, &near)).abs() < 0.6);

        buf.clear();
        assert_eq!(quantize_row_sq8_into(&[0.0; 5], &mut buf), 0.0);
        assert_eq!(buf, vec![0i8; 5]);
        buf.clear();
        assert_eq!(quantize_row_sq8_into(&[], &mut buf), 0.0);
        assert!(buf.is_empty());

        let scale = quantize_row_sq8_into(&[-2.0, 1.0, 2.0, -1.0], &mut buf);
        assert!((scale - 2.0 / 127.0).abs() < 1e-7 && buf == vec![-127, 64, 127, -64]);

        buf.clear();
        let nf_scale = quantize_row_sq8_into(&[f32::NAN, 1.0, f32::INFINITY, -0.5, f32::NEG_INFINITY], &mut buf);
        assert!(nf_scale.is_finite() && nf_scale > 0.0 && buf == vec![0, 127, 0, -64, 0]);
        assert!((sq8_dot_f32(&[0.0, 1.0, 0.0, 0.0, 0.0], &buf, nf_scale) - 1.0).abs() < 1e-6);

        buf.clear();
        assert_eq!(quantize_row_sq8_into(&[f32::NAN, f32::INFINITY], &mut buf), 0.0);
        assert_eq!(buf, vec![0, 0]);
    }

    #[test]
    fn test_sq8_dot_guards_scale_dim_and_non_finite() {
        let row = [127i8, -127, 64, 0];
        let q = [1.0f32, 1.0, 1.0, 1.0];
        assert_eq!(sq8_dot_f32(&q, &row, 0.0), 0.0);
        assert_eq!(sq8_dot_f32(&q, &row, -1.0), 0.0);
        assert_eq!(sq8_dot_f32(&q, &row, f32::NAN), 0.0);
        assert_eq!(sq8_dot_f32(&q, &row, f32::INFINITY), 0.0);
        assert_eq!(sq8_dot_f32(&q[..3], &row, 1.0), 0.0);
        assert_eq!(sq8_dot_f32(&[], &[], 1.0), 0.0);
        assert_eq!(sq8_dot_f32(&[f32::NAN, 0.0, 0.0, 0.0], &row, 1.0), 0.0);
        assert!((sq8_dot_f32(&q, &row, 1.0) - 64.0).abs() < 1e-6);
    }
}
