//! Apple Silicon readbacks are interleaved RGBA8. Deinterleave 16 pixels at
//! a time and leave opaque blocks in place without rewriting shared memory.

use std::arch::aarch64::*;

#[inline]
#[target_feature(enable = "neon")]
fn scales(a: uint8x8_t) -> [float32x4_t; 2] {
    let a = vmovl_u8(a);
    [vget_low_u16(a), vget_high_u16(a)].map(|a| {
        vdivq_f32(vdupq_n_f32(255.), vcvtq_f32_u32(vmovl_u16(a)))
    })
}

#[inline]
#[target_feature(enable = "neon")]
fn channel(x: uint8x16_t, scale: [[float32x4_t; 2]; 2]) -> uint8x16_t {
    #[inline]
    #[target_feature(enable = "neon")]
    fn four(c: uint16x4_t, k: float32x4_t) -> uint16x4_t {
        // Round half up as in (c * 255 + a / 2) / a. Below saturation,
        // division plus fused multiply-add errs by < 2^-14. Bias exact
        // ties upward by that much. Every non-tie is at least 1/(2*a)
        // from the boundary. Above saturation we clamp to 255 below.
        let half = vdupq_n_f32(0.5 + 1. / 16384.);
        let q = vfmaq_f32(half, vcvtq_f32_u32(vmovl_u16(c)), k);
        vmovn_u32(vcvtq_u32_f32(q))
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn eight(c: uint8x8_t, k: [float32x4_t; 2]) -> uint8x8_t {
        let c = vmovl_u8(c);
        vqmovn_u16(vcombine_u16(four(vget_low_u16(c), k[0]), four(vget_high_u16(c), k[1])))
    }
    vcombine_u8(eight(vget_low_u8(x), scale[0]), eight(vget_high_u8(x), scale[1]))
}

/// Convert complete NEON blocks and return the short tail for the caller's
/// scalar loop. Only the shader player folds additive light into coverage.
pub fn straight_rgba_blocks<const GLOW: bool>(rgba: &mut [u8]) -> &mut [u8] {
    // SAFETY: NEON is a baseline feature of aarch64-apple-darwin.
    unsafe { convert::<GLOW>(rgba) }
}

#[target_feature(enable = "neon")]
fn convert<const GLOW: bool>(rgba: &mut [u8]) -> &mut [u8] {
    let (blocks, tail) = rgba.as_chunks_mut::<64>();
    for block in blocks {
        // SAFETY: LD4 and ST4 access exactly this exclusive 64-byte block.
        // AArch64 supports unaligned byte loads and stores, including views
        // starting at a crop offset. NEON is baseline on Apple Silicon.
        let mut v = unsafe { vld4q_u8(block.as_ptr()) };
        if vminvq_u8(v.3) == 255 { continue; }
        if GLOW {
            v.3 = vmaxq_u8(vmaxq_u8(v.3, v.0), vmaxq_u8(v.1, v.2));
            if vmaxvq_u8(v.3) == 0 { continue; }
        }
        // Zero coverage preserves the original channels. Using 255 for
        // those lanes avoids dividing by zero, even on a mixed edge.
        let a = vorrq_u8(v.3, vceqzq_u8(v.3));
        if vminvq_u8(a) != 255 {
            let scale = [scales(vget_low_u8(a)), scales(vget_high_u8(a))];
            v.0 = channel(v.0, scale);
            v.1 = channel(v.1, scale);
            v.2 = channel(v.2, scale);
        } else if !GLOW {
            continue;
        }
        // SAFETY: the same exclusive full block as above.
        unsafe { vst4q_u8(block.as_mut_ptr(), v) };
    }
    tail
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference<const GLOW: bool>(pixels: &mut [u8]) {
        for p in pixels.as_chunks_mut::<4>().0 {
            if GLOW { p[3] = p[3].max(p[0]).max(p[1]).max(p[2]); }
            let a = u32::from(p[3]);
            if (1..255).contains(&a) {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }

    fn verify<const GLOW: bool>(mut bytes: Vec<u8>, start: usize, end: usize) {
        let mut expected = bytes.clone();
        reference::<GLOW>(&mut expected[start..end]);
        let rest = straight_rgba_blocks::<GLOW>(&mut bytes[start..end]);
        assert_eq!(rest.len(), (end - start) % 64);
        reference::<GLOW>(rest);
        assert!(bytes == expected, "different byte at {:?}", bytes.iter().zip(&expected).position(|(a, b)| a != b));
    }

    #[test]
    fn every_alpha_channel_pair_matches_including_glow_and_overbright_pixels() {
        let mut normal = Vec::new();
        let mut glow = Vec::new();
        for a in 0..=255u8 {
            for c in 0..=255u8 {
                normal.extend([c, 255 - c, c.wrapping_mul(17), a]);
                glow.extend([c, c / 3, 0, a]);
            }
        }
        let len = normal.len();
        verify::<false>(normal, 0, len);
        verify::<true>(glow, 0, len);
    }

    #[test]
    fn mixed_alpha_unaligned_views_and_partial_pixels_preserve_the_tail() {
        let mut bytes: Vec<_> = (0..256).map(|i| (i * 73 + 41) as u8).collect();
        for i in 0..16 { bytes[i * 4 + 3] = if i % 2 == 0 { 0 } else { 255 }; }
        for start in 0..16 {
            for len in 0..=192 {
                verify::<false>(bytes.clone(), start, start + len);
                verify::<true>(bytes.clone(), start, start + len);
            }
        }
    }
}
