//! Display-only intensity mipmaps. Never pool colours: a brighter count may
//! even be darker on screen, depending on the colormap.
use super::{ToneMapParams, tone_map_image};
use crate::frame::Frame;
use egui::{Context, TextureHandle, TextureId, TextureOptions};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Downsampling {
    #[default]
    Peaks,
    Balanced,
    Average,
    Nearest,
}

impl Downsampling {
    pub const ALL: [Self; 4] = [Self::Peaks, Self::Balanced, Self::Average, Self::Nearest];

    pub fn label(self) -> &'static str {
        match self {
            Self::Peaks => "Preserve peaks",
            Self::Balanced => "Balanced",
            Self::Average => "Average",
            Self::Nearest => "Nearest neighbour",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Peaks => "Show the strongest valid pixel in each block. Also emphasizes hot pixels.",
            Self::Balanced => "Blend 75% of the peak intensity with 25% of the block average.",
            Self::Average => "Average valid pixels in each block. Small spots may appear dimmer.",
            Self::Nearest => "Sample one detector pixel. Small spots can disappear when zooming out.",
        }
    }

    // Round up: each reduced texel must cover at least one physical display
    // pixel, even between the exact 1/2, 1/4, 1/8... zoom levels.
    fn block(self, scale: f32) -> usize {
        if self == Self::Nearest || scale >= 1. {
            return 1;
        }
        (scale.recip().ceil().min(65536.) as usize).next_power_of_two()
    }
}

struct Level {
    block: usize,
    width: usize,
    height: usize,
    counts: Vec<u16>,
    texture: Option<(ToneMapParams, TextureHandle)>,
}

impl Level {
    // A valid sample is encoded as v + 1 during reduction, leaving zero for
    // "no data". Valid values are strictly below saturation, so this fits u16.
    fn peak_half(pixels: &[u16], mask: Option<&[u8]>, w: usize, h: usize, block: usize, saturation: u16) -> Self {
        let (width, height) = ((w / 2).max(1), (h / 2).max(1));
        let mut counts = vec![0; width * height];
        let sample = |i: usize| {
            let v = pixels[i];
            if v < saturation && mask.is_none_or(|m| m.get(i).copied().unwrap_or(0) == 0) { v + 1 } else { 0 }
        };
        counts.par_chunks_mut(width).with_min_len(8).enumerate().for_each(|(y, row)| {
            let a = 2 * y * w;
            let b = a + if h > 1 { w } else { 0 };
            for (x, out) in row.iter_mut().enumerate() {
                let l = x * 2;
                let r = (l + 1).min(w - 1);
                *out = sample(a + l).max(sample(a + r)).max(sample(b + l)).max(sample(b + r));
            }
            // Fold an unmatched column or row into the last block.
            if w % 2 == 1 {
                row[width - 1] = row[width - 1].max(sample(a + w - 1)).max(sample(b + w - 1));
            }
            if y + 1 == height && h % 2 == 1 {
                for x in 0..w {
                    let i = (x / 2).min(width - 1);
                    row[i] = row[i].max(sample((h - 1) * w + x));
                }
            }
            for v in row {
                *v = v.checked_sub(1).unwrap_or(saturation);
            }
        });
        Self { block, width, height, counts, texture: None }
    }

    fn aggregate(frame: &Frame, block: usize, mode: Downsampling, saturation: u16) -> Self {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let (width, height) = ((w / block).max(1), (h / block).max(1));
        // Cover every source pixel exactly once, including odd detector sizes.
        // Reading the original counts keeps means weighted by valid pixel count.
        let mut counts = vec![0; width * height];
        let mask = frame.pixel_mask.as_deref();
        counts.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
            let y0 = y * h / height;
            let y1 = (y + 1) * h / height;
            for (x, out) in row.iter_mut().enumerate() {
                let x0 = x * w / width;
                let x1 = (x + 1) * w / width;
                let mut peak = 0;
                let mut sum = 0u64;
                let mut count = 0u64;
                for j in y0..y1 {
                    for i in j * w + x0..j * w + x1 {
                        let v = frame.pixels[i];
                        if v >= saturation || mask.is_some_and(|m| m.get(i).copied().unwrap_or(0) != 0) {
                            continue;
                        }
                        peak = peak.max(v);
                        sum += u64::from(v);
                        count += 1;
                    }
                }
                *out = if count == 0 {
                    // The existing tone mapper maps saturation to black in every palette.
                    saturation
                } else {
                    match mode {
                        Downsampling::Average => ((sum + count / 2) / count) as u16,
                        Downsampling::Balanced => {
                            ((3 * u64::from(peak) * count + sum + 2 * count) / (4 * count)) as u16
                        }
                        Downsampling::Peaks | Downsampling::Nearest => unreachable!(),
                    }
                };
            }
        });
        Self { block, width, height, counts, texture: None }
    }

    fn texture(&mut self, ctx: &Context, params: ToneMapParams) -> TextureId {
        if let Some((last, handle)) = &self.texture
            && *last == params
        {
            return handle.id();
        }
        let image = tone_map_image(&self.counts, None, self.width as u32, self.height as u32, params);
        let handle = ctx.load_texture("reduced detector image", image, TextureOptions::NEAREST);
        let id = handle.id();
        self.texture = Some((params, handle));
        id
    }
}

/// Keep only the levels visited on the current frame, separate from monitor history.
#[derive(Default)]
pub struct Pyramid {
    key: Option<(u64, u16, Downsampling)>,
    levels: Vec<Level>,
}

impl Pyramid {
    pub fn texture(
        &mut self,
        ctx: &Context,
        frame: &Frame,
        generation: u64,
        params: ToneMapParams,
        mode: Downsampling,
        scale: f32,
    ) -> Option<TextureId> {
        let key = (generation, params.saturation, mode);
        if self.key != Some(key) {
            self.levels.clear();
            self.key = Some(key);
        }
        let block = mode.block(scale);
        if block == 1 {
            return None;
        }
        if mode == Downsampling::Peaks {
            // Peaks compose exactly. Reuse finer levels on the way out and
            // keep them for the return trip without uploading unused levels.
            while self.levels.last().is_none_or(|level| level.block < block) {
                let next = match self.levels.last() {
                    None => Level::peak_half(
                        &frame.pixels,
                        frame.pixel_mask.as_deref(),
                        frame.width as usize,
                        frame.height as usize,
                        2,
                        params.saturation,
                    ),
                    Some(prev) => {
                        Level::peak_half(&prev.counts, None, prev.width, prev.height, prev.block * 2, params.saturation)
                    }
                };
                self.levels.push(next);
            }
        }
        if let Some(level) = self.levels.iter_mut().find(|l| l.block == block) {
            return Some(level.texture(ctx, params));
        }
        let mut level = Level::aggregate(frame, block, mode, params.saturation);
        let id = level.texture(ctx, params);
        self.levels.push(level);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_render::Colormap;
    use Downsampling::*;

    fn frame(w: usize, h: usize) -> Frame {
        Frame {
            width: w as u32,
            height: h as u32,
            pixels: vec![1; w * h],
            pixel_mask: None,
            saturation_value: 1000,
            metadata: Default::default(),
        }
    }

    #[test]
    fn peak_survives_every_position_and_odd_edges() {
        for (w, h) in [(5, 7), (6, 4), (1, 7), (5, 1)] {
            for i in 0..w * h {
                let mut pixels = vec![1; w * h];
                pixels[i] = 900;
                let half = Level::peak_half(&pixels, None, w, h, 2, 1000);
                assert_eq!(half.counts.iter().filter(|&&v| v == 900).count(), 1);
                let quarter = Level::peak_half(&half.counts, None, half.width, half.height, 4, 1000);
                assert!(quarter.counts.contains(&900));
            }
        }
    }

    #[test]
    fn reduction_excludes_invalid_samples_and_preserves_valid_zero() {
        let mut f = frame(4, 2);
        f.pixels = vec![0, 800, 1000, 900, 999, 1200, 900, 1000];
        f.pixel_mask = Some(vec![0, 0, 0, 1, 1, 0, 1, 0].into());
        let peak = Level::peak_half(&f.pixels, f.pixel_mask.as_deref(), 4, 2, 2, 1000);
        assert_eq!(peak.counts, [800, 1000]);
        assert_eq!(Level::peak_half(&peak.counts, None, 2, 1, 4, 1000).counts, [800]);
        assert_eq!(Level::aggregate(&f, 2, Average, 1000).counts, [400, 1000]);
        assert_eq!(Level::aggregate(&f, 2, Balanced, 1000).counts, [700, 1000]);
        assert_eq!(Level::aggregate(&f, 4, Average, 1000).counts, [400]);
        assert_eq!(Level::peak_half(&[0, 1000], None, 2, 1, 2, 1000).counts, [0]);
    }

    #[test]
    fn levels_cover_intermediate_scales_without_skipping_texels() {
        for scale in [0.999, 0.7, 0.5, 0.499, 0.251, 0.25, 0.17, 0.1, 0.05] {
            let block = Peaks.block(scale);
            assert!(block.is_power_of_two());
            assert!((1.0..2.0).contains(&(scale * block as f32)));
            assert_eq!(Nearest.block(scale), 1);
        }
        for mode in Downsampling::ALL {
            assert_eq!(mode.block(1.), 1);
            assert_eq!(mode.block(4.), 1);
        }
    }

    #[test]
    fn reuse_levels_and_invalidate_frame_saturation_and_mode() {
        let ctx = Context::default();
        let mut f = frame(32, 32);
        f.pixels[42] = 800;
        let mut cache = Pyramid::default();
        let mut params =
            ToneMapParams { vmin: 0., vmax: 900., gamma: 1., saturation: 1000, colormap: Colormap::Inferno };
        let id = cache.texture(&ctx, &f, 1, params, Peaks, 0.25);
        assert_eq!(cache.levels.len(), 2);
        assert!(cache.levels[0].texture.is_none());
        let ptr = cache.levels[1].counts.as_ptr();
        assert_eq!(cache.texture(&ctx, &f, 1, params, Peaks, 0.33), id);
        assert!(cache.texture(&ctx, &f, 1, params, Peaks, 1.).is_none());
        params.colormap = Colormap::Plasma;
        assert_ne!(cache.texture(&ctx, &f, 1, params, Peaks, 0.25), id);
        assert_eq!(cache.levels[1].counts.as_ptr(), ptr);
        params.saturation = 700;
        cache.texture(&ctx, &f, 1, params, Peaks, 0.5);
        assert!(!cache.levels[0].counts.contains(&800));
        f.pixels[42] = 600;
        cache.texture(&ctx, &f, 2, params, Peaks, 0.5);
        assert!(cache.levels[0].counts.contains(&600));
        cache.texture(&ctx, &f, 2, params, Average, 0.5);
        assert!(cache.levels[0].counts.contains(&151));
        cache.texture(&ctx, &f, 2, params, Nearest, 0.5);
        assert!(cache.levels.is_empty());
    }
}
