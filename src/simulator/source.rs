use super::{Options, Synthetic, mix};
use crate::{
    cbf_loader::{self, CbfSeries},
    frame::{Frame, FrameMetadata},
    hdf5_loader::Hdf5Series,
};
use anyhow::{Result, ensure};
use std::io::Cursor;
use tiff::encoder::{TiffEncoder, colortype::Gray16};

pub(super) enum Source {
    Synthetic(Synthetic),
    Hdf5(Hdf5Series),
    Cbf(CbfSeries),
}

impl Source {
    pub fn open(o: &Options) -> Result<(Self, usize, usize, (u32, u32), FrameMetadata)> {
        let (src, len, index) = match &o.file {
            Some(path) if cbf_loader::is_cbf_path(path) => {
                let (s, i) =
                    CbfSeries::discover(path).unwrap_or_else(|| (CbfSeries { files: vec![(0, path.clone())] }, 0));
                let n = s.files.len();
                (Self::Cbf(s), n, i)
            }
            Some(path) => {
                let (_, s, i) = Hdf5Series::open_selection(path)?;
                let n = s.total_frames;
                (Self::Hdf5(s), n, i)
            }
            None => {
                ensure!((64..=4096).contains(&o.synthetic.size), "Synthetic side must be 64–4096 pixels");
                (Self::Synthetic(o.synthetic), o.synthetic.frames, 0)
            }
        };
        ensure!(len > 0, "Empty source");
        let first = o.first.unwrap_or(index);
        let last = o.last.unwrap_or(len - 1);
        ensure!(first <= last && last < len, "Select a range within 0–{}", len - 1);
        let frame = src.load(first)?;
        let mut meta = frame.metadata;
        let count = last - first + 1;
        if count != len || meta.ntrigger.is_none() || meta.nimages.is_none() {
            meta.nimages = Some(count as u64);
            meta.ntrigger = Some(1);
        }
        let name = o.file.as_ref().and_then(|p| p.file_name()).and_then(|p| p.to_str()).unwrap_or("synthetic");
        meta.name_pattern = Some(format!("SIMULATED-{name}"));
        Ok((src, first, count, (frame.width, frame.height), meta))
    }

    fn load(&self, i: usize) -> Result<Frame> {
        match self {
            Self::Synthetic(s) => Ok(s.frame(i)),
            Self::Cbf(s) => s.load(i),
            Self::Hdf5(s) => s.load_frame(i),
        }
    }

    pub fn encode(&self, i: usize) -> Result<Vec<u8>> {
        let mut f = self.load(i)?;
        // The monitor TIFF path represents overloads with the maximum sample.
        for (n, v) in f.pixels.iter_mut().enumerate() {
            if *v >= f.saturation_value || f.pixel_mask.as_ref().and_then(|m| m.get(n)).is_some_and(|&x| x != 0) {
                *v = u16::MAX;
            }
        }
        let mut bytes = Cursor::new(Vec::new());
        TiffEncoder::new(&mut bytes)?.write_image::<Gray16>(f.width, f.height, &f.pixels)?;
        Ok(bytes.into_inner())
    }
}

impl Synthetic {
    fn frame(self, index: usize) -> Frame {
        let n = self.size as usize;
        let center = n as f32 / 2.;
        let mut pixels = vec![0u16; n * n];
        let time = index as f32 * 0.045;
        for y in 0..n {
            for x in 0..n {
                let i = y * n + x;
                let r2 = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)) / (center * center);
                let noise = mix((i as u64) ^ mix(self.seed ^ index as u64)) % 12;
                let ice =
                    if self.ice_rings && [0.24, 0.41, 0.53].iter().any(|v| (r2 - v).abs() < 0.004) { 35 } else { 0 };
                pixels[i] = noise as u16 + ice + (40. / (1. + 25. * r2)) as u16;
            }
        }
        // A rotating, slightly oblique grid with smoothly varying spot strengths.
        let (sin, cos) = (time * 0.07 + 0.3).sin_cos();
        for j in -18..=18i32 {
            for k in -18..=18i32 {
                let seed = mix(self.seed ^ ((j + 18) * 37 + k + 18) as u64);
                let u = (k as f32 + 0.19 * j as f32) * center / 13.;
                let v = j as f32 * center / 14.;
                let x = (center + u * cos - v * sin).round() as i32;
                let y = (center + u * sin + v * cos).round() as i32;
                if x < 4 || y < 4 || x >= n as i32 - 4 || y >= n as i32 - 4 {
                    continue;
                }
                let phase = time + (seed % 628) as f32 * 0.01;
                let amp = if seed % 157 == 0 { 70000. } else { 80. + (seed % 1800) as f32 };
                let intensity = amp * (0.5 + 0.5 * phase.cos()).powi(5);
                for dy in -4..=4 {
                    for dx in -4..=4 {
                        let i = (y + dy) as usize * n + (x + dx) as usize;
                        pixels[i] =
                            pixels[i].saturating_add((intensity * (-0.32 * (dx * dx + dy * dy) as f32).exp()) as u16);
                    }
                }
            }
        }
        for (i, p) in pixels.iter_mut().enumerate() {
            let (x, y) = (i % n, i / n);
            if x.abs_diff(n / 2).pow(2) + y.abs_diff(n / 2).pow(2) < (n / 32).pow(2)
                || (x > 0 && x % 256 < 3)
                || (y > 0 && y % 512 < 5)
            {
                *p = u16::MAX;
            }
        }
        Frame {
            width: self.size,
            height: self.size,
            pixels,
            pixel_mask: None,
            saturation_value: u16::MAX,
            metadata: FrameMetadata {
                beam_center_x: Some(center as f64),
                beam_center_y: Some(center as f64),
                detector_distance: Some(0.2),
                pixel_size_x: Some(75e-6),
                pixel_size_y: Some(75e-6),
                wavelength: Some(1.),
                ..Default::default()
            },
        }
    }
}
