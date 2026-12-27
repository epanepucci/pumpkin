use anyhow::{Context, Result, bail};
use hdf5_metno as hdf5;
use ndarray::s;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::frame::{Frame, FrameMetadata};

/// An open NXmx HDF5 series (one master file + N data files).
///
/// The master file is kept open for the lifetime of this struct so that
/// external links to the data files are resolved without re-opening.
pub struct Hdf5Series {
    master: hdf5::File,
    /// Total number of frames across all data files.
    pub total_frames: usize,
    /// Numeric link order, independent of the padding used on disk.
    links: Vec<String>,
    /// Exclusive frame ends, populated on demand so initial display does not
    /// require opening every data file (some may still be awaiting collection).
    ends: RefCell<Vec<usize>>,
    pub saturation_value: u16,
    pixel_mask: Option<Arc<[u8]>>,
    pixel_mask_shape: Option<(u32, u32)>,
    /// Metadata that is the same for every frame in the series.
    pub series_metadata: FrameMetadata,
}

fn master_for_data(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix(".h5")?;
    let (prefix, number) = name.rsplit_once("_data_")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(path.with_file_name(format!("{prefix}_master.h5")))
}

impl Hdf5Series {
    pub fn rotation(&self) -> Option<crate::rotation::Rotation> {
        for (axis, label) in [("omega", "ω"), ("phi", "φ"), ("kappa", "κ")] {
            for group in ["goniometer", "transformations"] {
                let path = format!("/entry/sample/{group}/{axis}");
                if !self.master.link_exists(&path) {
                    continue;
                }
                let read = |suffix: &str| -> Option<Vec<f64>> {
                    let key = format!("{path}{suffix}");
                    if !self.master.link_exists(&key) {
                        return None;
                    }
                    let ds = self.master.dataset(&key).ok()?;
                    if ds.size() != self.total_frames && ds.size() != 1 {
                        return None;
                    }
                    let mut values = ds.read_raw::<f64>().ok()?;
                    if let Ok(attr) = ds.attr("units") {
                        let unit = attr
                            .read_scalar::<hdf5::types::VarLenUnicode>()
                            .map(|s| s.to_string())
                            .or_else(|_| attr.read_scalar::<hdf5::types::FixedAscii<32>>().map(|s| s.to_string()))
                            .ok()?;
                        match unit.trim().to_ascii_lowercase().as_str() {
                            "rad" | "radian" | "radians" => values.iter_mut().for_each(|v| *v = v.to_degrees()),
                            "deg" | "degrees" | "degree" | "°" => (),
                            _ => return None,
                        }
                    }
                    Some(values)
                };
                let Some(mut starts) = read("") else { continue };
                let step =
                    read("_range_average").and_then(|a| a.first().copied()).filter(|v| v.is_finite() && *v != 0.);
                if starts.len() == 1 && self.total_frames > 1 {
                    let Some(step) = step else { continue };
                    starts = (0..self.total_frames).map(|i| starts[0] + step * i as f64).collect();
                }
                if starts.len() < 2 {
                    continue;
                }
                let ends = read("_end").filter(|e| e.len() == starts.len()).unwrap_or_else(|| {
                    let last = starts.len() - 1;
                    starts
                        .iter()
                        .enumerate()
                        .map(|(i, &v)| {
                            let diff = if i < last { starts[i + 1] - v } else { v - starts[i - 1] };
                            v + step.map_or(diff, |s| s.abs().copysign(diff))
                        })
                        .collect()
                });
                if let Some(r) = crate::rotation::Rotation::new(label, starts, ends) {
                    return Some(r);
                }
            }
        }
        None
    }

    /// Open a master HDF5 file and read series-level metadata.
    ///
    /// `master_path` must be the `*_master.h5` file.  The data files
    /// (`*_data_000001.h5`, …) are expected to be in the same directory.
    pub fn open(master_path: &Path) -> Result<Self> {
        let master = hdf5::File::open(master_path)
            .with_context(|| format!("Cannot open master file: {}", master_path.display()))?;

        // --- Metadata ---
        let beam_center_x = read_scalar_f64(&master, "/entry/instrument/detector/beam_center_x").ok();
        let beam_center_y = read_scalar_f64(&master, "/entry/instrument/detector/beam_center_y").ok();
        let detector_distance = read_scalar_f64(&master, "/entry/instrument/detector/detector_distance").ok();
        let wavelength = read_scalar_f64(&master, "/entry/instrument/beam/incident_wavelength").ok();
        let incident_energy = read_energy_ev(&master, "/entry/instrument/beam/incident_energy").or_else(|| {
            // A detector setting is less authoritative than a measured beam wavelength.
            if wavelength.is_some_and(|w| w.is_finite() && w > 0.0) {
                return None;
            }
            read_energy_ev(&master, "/entry/instrument/detector/detectorSpecific/photon_energy")
        });
        let detector_model = read_string_dataset(&master, "/entry/instrument/detector/description");
        let pixel_size_x = read_scalar_f64(&master, "/entry/instrument/detector/x_pixel_size").ok();
        let pixel_size_y = read_scalar_f64(&master, "/entry/instrument/detector/y_pixel_size").ok();
        let exposure_time = read_scalar_f64(&master, "/entry/instrument/detector/count_time").ok();

        // --- Total frames: ntrigger * nimages ---
        let nimages = master
            .dataset("/entry/instrument/detector/detectorSpecific/nimages")
            .ok()
            .and_then(|ds| ds.read_scalar::<u64>().ok())
            .unwrap_or(0);
        let ntrigger = master
            .dataset("/entry/instrument/detector/detectorSpecific/ntrigger")
            .ok()
            .and_then(|ds| ds.read_scalar::<u64>().ok())
            .unwrap_or(1);
        let total_frames = (nimages * ntrigger) as usize;

        let data_collection_date =
            read_string_dataset(&master, "/entry/instrument/detector/detectorSpecific/data_collection_date")
                .or_else(|| read_string_dataset(&master, "/entry/start_time"));

        let series_metadata = FrameMetadata {
            beam_center_x,
            beam_center_y,
            detector_distance,
            wavelength,
            incident_energy,
            detector_model,
            pixel_size_x,
            pixel_size_y,
            exposure_time,
            name_pattern: Some(master_path.to_string_lossy().into_owned()),
            data_collection_date,
            nimages: Some(nimages),
            ntrigger: Some(ntrigger),
            ..Default::default()
        };

        // --- Saturation value ---
        let saturation_value = master
            .dataset("/entry/instrument/detector/saturation_value")
            .ok()
            .and_then(|ds| read_scalar_i64(&ds))
            .map(|v| v.clamp(0, u16::MAX as i64) as u16)
            .unwrap_or(u16::MAX);
        eprintln!("HDF5: saturation_value = {saturation_value}");

        if total_frames == 0 {
            bail!("Cannot determine number of frames from master file");
        }

        let data_group = master.group("/entry/data").context("/entry/data group not found")?;
        let mut numbered: Vec<_> = data_group
            .member_names()?
            .into_iter()
            .filter_map(|name| {
                let number = name.strip_prefix("data_")?.parse::<usize>().ok()?;
                Some((number, format!("/entry/data/{name}")))
            })
            .collect();
        numbered.sort_unstable();
        if numbered.is_empty() {
            bail!("No numbered data files linked in /entry/data");
        }
        let links = numbered.into_iter().map(|(_, path)| path).collect();

        let (pixel_mask, pixel_mask_shape) = read_pixel_mask(&master)?;
        if let Some(ref mask) = pixel_mask {
            eprintln!("HDF5: loaded pixel_mask with {} masked pixels", mask.iter().filter(|&&v| v != 0).count());
        }

        Ok(Self {
            master,
            total_frames,
            links,
            ends: RefCell::default(),
            saturation_value,
            pixel_mask,
            pixel_mask_shape,
            series_metadata,
        })
    }

    /// Resolve a file picker selection to a master and a zero-based frame.
    pub fn open_selection(path: &Path) -> Result<(PathBuf, Self, usize)> {
        let Some(master) = master_for_data(path) else {
            return Ok((path.to_owned(), Self::open(path)?, 0));
        };
        let series = Self::open(&master)?;
        let selected = path.canonicalize().with_context(|| format!("Cannot resolve {}", path.display()))?;
        let mut start = 0;
        for link in &series.links {
            let ds = series.master.dataset(link).with_context(|| format!("Cannot open {link}"))?;
            let end = Self::dataset_end(&ds, start)?;
            series.ends.borrow_mut().push(end);
            // Link names and data filenames can have different padding.
            let target = PathBuf::from(ds.filename());
            if target == selected || target.canonicalize().ok().as_ref() == Some(&selected) {
                return Ok((master, series, start));
            }
            start = end;
        }
        bail!("{} is not linked by {}", path.display(), master.display())
    }

    fn dataset_end(ds: &hdf5::Dataset, start: usize) -> Result<usize> {
        let shape = ds.shape();
        if shape.len() != 3 || shape[0] == 0 {
            bail!("Expected a nonempty 3D dataset in {}", ds.name());
        }
        start.checked_add(shape[0]).context("HDF5 frame count overflow")
    }

    fn locate(&self, index: usize) -> Result<(hdf5::Dataset, usize)> {
        let mut ends = self.ends.borrow_mut();
        let mut pos = ends.partition_point(|&end| end <= index);
        loop {
            let path = self.links.get(pos).with_context(|| format!("No linked dataset contains frame {index}"))?;
            let ds = self.master.dataset(path).with_context(|| format!("Cannot open dataset {path}"))?;
            let start = if pos == 0 { 0 } else { ends[pos - 1] };
            if pos == ends.len() {
                ends.push(Self::dataset_end(&ds, start)?);
            }
            if index < ends[pos] {
                return Ok((ds, index - start));
            }
            pos += 1;
        }
    }

    /// Load frame `index` (0-based) from the series.
    pub fn load_frame(&self, index: usize) -> Result<Frame> {
        if index >= self.total_frames {
            bail!("Frame index {index} out of range (total {})", self.total_frames);
        }

        let (ds, within_idx) = self.locate(index)?;
        let ds_path = ds.name();
        let shape = ds.shape();
        if shape.len() != 3 {
            bail!("Expected 3D dataset in {ds_path}, got {} dims", shape.len());
        }
        let height = shape[1] as u32;
        let width = shape[2] as u32;

        let pixel_mask = match (&self.pixel_mask, self.pixel_mask_shape) {
            (Some(mask), Some((mask_w, mask_h))) if mask_w == width && mask_h == height => Some(mask.clone()),
            (Some(_), Some((mask_w, mask_h))) => {
                eprintln!("HDF5 frame {index}: ignoring pixel_mask shape {mask_w}x{mask_h}; frame is {width}x{height}");
                None
            }
            _ => None,
        };

        let pixels =
            read_pixels_auto(&ds, within_idx).with_context(|| format!("Cannot read frame {index} from {ds_path}"))?;

        let sat = self.saturation_value;

        let mut metadata = self.series_metadata.clone();
        metadata.image_number = Some(index as i64);

        Ok(Frame { pixels, pixel_mask, width, height, saturation_value: sat, metadata })
    }
}

fn read_pixel_mask(file: &hdf5::File) -> Result<(Option<Arc<[u8]>>, Option<(u32, u32)>)> {
    let path = "/entry/instrument/detector/detectorSpecific/pixel_mask";
    let Ok(ds) = file.dataset(path) else {
        return Ok((None, None));
    };
    let shape = ds.shape();
    if shape.len() != 2 {
        bail!("Expected 2D dataset in {path}, got {} dims", shape.len());
    }
    let height = shape[0] as u32;
    let width = shape[1] as u32;
    let mask = read_mask_auto(&ds).with_context(|| format!("Cannot read {path}"))?;
    if mask.len() != (width * height) as usize {
        bail!("Pixel mask count mismatch: got {}, expected {}x{}={}", mask.len(), width, height, width * height);
    }
    Ok((Some(Arc::from(mask)), Some((width, height))))
}

fn read_mask_auto(ds: &hdf5::Dataset) -> Result<Vec<u8>> {
    if let Ok(arr) = ds.read_2d::<u8>() {
        return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| u8::from(v != 0)).collect());
    }
    if let Ok(arr) = ds.read_2d::<u16>() {
        return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| u8::from(v != 0)).collect());
    }
    if let Ok(arr) = ds.read_2d::<u32>() {
        return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| u8::from(v != 0)).collect());
    }
    if let Ok(arr) = ds.read_2d::<i32>() {
        return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| u8::from(v != 0)).collect());
    }
    if let Ok(arr) = ds.read_2d::<i16>() {
        return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| u8::from(v != 0)).collect());
    }
    Err(anyhow::anyhow!("read failed as u8/u16/u32/i32/i16"))
}

/// Read one 2-D frame from a 3-D dataset, trying common DECTRIS pixel dtypes.
///
/// EIGER 1 stores i16 (gap/masked pixels = −1, wraps to 65535 as u16).
/// EIGER 2 stores u32 (large dynamic range); some variants use u16 or i32.
/// HDF5 performs the conversion natively; we try each type and return the
/// first that succeeds.  On total failure we surface the i16 error because
/// it is the most likely to contain the real root cause (e.g., missing
/// bitshuffle filter, unexpected chunk layout).
fn read_pixels_auto(ds: &hdf5::Dataset, within_idx: usize) -> Result<Vec<u16>> {
    // Print dtype size before touching the read path so we always get this info.
    let dtype_size = ds.dtype().map(|dt| dt.size()).unwrap_or(0);

    // i16 — EIGER 1 (most common)
    match ds.read_slice_2d::<i16, _>(s![within_idx, .., ..]) {
        Ok(arr) => {
            return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| v as u16).collect());
        }
        Err(e_i16) => {
            // Print IMMEDIATELY — subsequent HDF5 calls may clear the error stack.
            eprintln!("  [hdf5] i16 read failed: {:?}", e_i16);

            // u32 — EIGER 2
            if let Ok(arr) = ds.read_slice_2d::<u32, _>(s![within_idx, .., ..]) {
                return Ok(arr
                    .as_slice()
                    .context("array not contiguous")?
                    .iter()
                    .map(|&v| v.min(u16::MAX as u32) as u16)
                    .collect());
            }
            // u16
            if let Ok(arr) = ds.read_slice_2d::<u16, _>(s![within_idx, .., ..]) {
                return Ok(arr.as_slice().context("array not contiguous")?.iter().copied().collect());
            }
            // i32
            if let Ok(arr) = ds.read_slice_2d::<i32, _>(s![within_idx, .., ..]) {
                return Ok(arr.as_slice().context("array not contiguous")?.iter().map(|&v| v as u16).collect());
            }

            Err(anyhow::anyhow!("dtype_size={dtype_size}B, read failed as i16/u32/u16/i32; see stderr for HDF5 error"))
        }
    }
}

/// Read a scalar (or 1-element array) dataset as i64, trying common integer types.
fn read_scalar_i64(ds: &hdf5::Dataset) -> Option<i64> {
    if let Ok(v) = ds.read_scalar::<i64>() {
        return Some(v);
    }
    if let Ok(v) = ds.read_scalar::<i32>() {
        return Some(v as i64);
    }
    if let Ok(v) = ds.read_scalar::<u32>() {
        return Some(v as i64);
    }
    if let Ok(v) = ds.read_scalar::<i16>() {
        return Some(v as i64);
    }
    if let Ok(v) = ds.read_scalar::<u16>() {
        return Some(v as i64);
    }
    if let Ok(v) = ds.read_scalar::<u64>() {
        return Some(v.min(i64::MAX as u64) as i64);
    }
    if let Ok(v) = ds.read_scalar::<f64>() {
        return Some(v as i64);
    }
    if let Ok(v) = ds.read_scalar::<f32>() {
        return Some(v as i64);
    }
    // Some files store it as a 1-element array.
    if let Ok(arr) = ds.read_1d::<i64>() {
        return arr.first().copied();
    }
    if let Ok(arr) = ds.read_1d::<i32>() {
        return arr.first().map(|&v| v as i64);
    }
    if let Ok(arr) = ds.read_1d::<u32>() {
        return arr.first().map(|&v| v as i64);
    }
    if let Ok(arr) = ds.read_1d::<i16>() {
        return arr.first().map(|&v| v as i64);
    }
    if let Ok(arr) = ds.read_1d::<u16>() {
        return arr.first().map(|&v| v as i64);
    }
    eprintln!(
        "HDF5: could not read saturation_value (dtype size={}B) — defaulting to u16::MAX",
        ds.dtype().map(|dt| dt.size()).unwrap_or(0)
    );
    None
}

fn read_energy_ev(file: &hdf5::File, path: &str) -> Option<f64> {
    let ds = file.dataset(path).ok()?;
    let energy = ds.read_scalar::<f64>().ok()?;
    let scale = if let Ok(attr) = ds.attr("units") {
        let unit = attr
            .read_scalar::<hdf5::types::VarLenUnicode>()
            .map(|s| s.to_string())
            .or_else(|_| attr.read_scalar::<hdf5::types::FixedAscii<32>>().map(|s| s.to_string()))
            .ok()?;
        match unit.trim().to_ascii_lowercase().as_str() {
            "ev" => 1.0,
            "kev" => 1000.0,
            _ => return None,
        }
    } else {
        1.0
    };
    let ev = energy * scale;
    (ev.is_finite() && ev > 0.0).then_some(ev)
}

/// Read a scalar string dataset, trying variable-length and fixed-length encodings.
fn read_string_dataset(file: &hdf5::File, path: &str) -> Option<String> {
    let ds = file.dataset(path).ok()?;
    if let Ok(s) = ds.read_scalar::<hdf5::types::VarLenUnicode>() {
        return Some(s.to_string());
    }
    if let Ok(s) = ds.read_scalar::<hdf5::types::FixedAscii<64>>() {
        return Some(s.to_string());
    }
    None
}

/// Read a scalar dataset as f64 (handles f32 and f64 source types).
fn read_scalar_f64(file: &hdf5::File, path: &str) -> Result<f64> {
    let ds = file.dataset(path)?;
    // Try f64 first, fall back to f32.
    if let Ok(v) = ds.read_scalar::<f64>() {
        return Ok(v);
    }
    let v = ds.read_scalar::<f32>().context("read_scalar f32")?;
    Ok(v as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_selection_follows_external_links_and_actual_frame_counts() {
        let dir = std::env::temp_dir().join(format!("pumpkin-links-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let master_path = dir.join("run_data_8_master.h5");
        let selected = dir.join("run_data_8_data_0000010.h5");
        {
            let master = hdf5::File::create(&master_path).unwrap();
            let detector = master.create_group("/entry/instrument/detector/detectorSpecific").unwrap();
            detector.new_dataset::<u64>().create("nimages").unwrap().write_scalar(&6).unwrap();
            let beam = master.create_group("/entry/instrument/beam").unwrap();
            beam.new_dataset::<f64>().create("incident_wavelength").unwrap().write_scalar(&1.2123104852795).unwrap();
            let rotation = master.create_group("/entry/sample/transformations").unwrap();
            rotation.new_dataset_builder().with_data(&[0.0f32, 0.1, 0.2, 1.0, 1.2, 1.4]).create("omega").unwrap();
            rotation.new_dataset_builder().with_data(&[0.1f32, 0.2, 0.3, 1.2, 1.4, 1.6]).create("omega_end").unwrap();
            let group = master.create_group("/entry/data").unwrap();
            for (number, len) in [(1, 2), (2, 3), (10, 1)] {
                let filename = format!("run_data_8_data_{number:07}.h5");
                let file = hdf5::File::create(dir.join(&filename)).unwrap();
                file.new_dataset::<i16>()
                    .shape([len, 1, 1])
                    .create("images")
                    .unwrap()
                    .write_raw(&vec![number as i16; len])
                    .unwrap();
                group.link_external(&filename, "/images", &format!("data_{number}")).unwrap();
            }
        }
        let (path, series, index) = Hdf5Series::open_selection(&selected).unwrap();
        assert_eq!(path, master_path);
        assert_eq!(index, 5);
        let angles = series.rotation().unwrap();
        assert_eq!(angles.label(index), "ω 1.40°");
        assert_eq!(angles.locate(0.5, 0), None);
        assert_eq!(angles.locate(1.3, 0), Some(4));
        let frame = series.load_frame(index).unwrap();
        assert_eq!(frame.pixels[0], 10);
        assert_eq!(format!("{:.3}", frame.metadata.energy_ev().unwrap() / 1000.0), "10.227");
        assert_eq!(series.load_frame(index - 1).unwrap().pixels[0], 2);
        drop(series);
        let (_, series, index) = Hdf5Series::open_selection(&master_path).unwrap();
        assert_eq!(index, 0);
        assert_eq!(series.load_frame(5).unwrap().pixels[0], 10);
        assert_eq!(series.load_frame(0).unwrap().pixels[0], 1);
        drop(series);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(master_for_data(Path::new("run_data_x.h5")).is_none());
        assert_eq!(master_for_data(Path::new("run_data_1.h5")).unwrap(), Path::new("run_master.h5"));
    }

    #[test]
    fn test_open_and_read_frame() {
        let legacy_master = std::path::PathBuf::from("/home/ezepan/github/pumpkin/raw_data/lyzo-mono_9_master.h5");
        let master = std::env::var_os("PUMPKIN_HDF5_TEST_MASTER")
            .map(std::path::PathBuf::from)
            .or_else(|| legacy_master.exists().then_some(legacy_master));

        let Some(master) = master else {
            eprintln!("skipping HDF5 fixture test; set PUMPKIN_HDF5_TEST_MASTER to a sample master file");
            return;
        };

        let series = Hdf5Series::open(&master).expect("open master");

        assert_eq!(series.total_frames, 50000);
        assert_eq!(series.saturation_value, 32766);

        let meta = &series.series_metadata;
        assert!((meta.beam_center_x.unwrap() - 1717.6).abs() < 0.1);
        assert!((meta.beam_center_y.unwrap() - 1861.75).abs() < 0.1);
        assert!((meta.wavelength.unwrap() - 0.954872).abs() < 1e-4);

        let frame = series.load_frame(0).expect("load frame 0");
        assert_eq!(frame.width, 3106);
        assert_eq!(frame.height, 3264);
        assert_eq!(frame.pixels.len(), 3106 * 3264);
    }
}
