use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::frame::{Frame, FrameMetadata};

/// Marks the start of the binary section, right after the MIME header block.
const BINARY_START: [u8; 4] = [0x0C, 0x1A, 0x04, 0xD5];

/// True if `path` has a `.cbf` extension (case-insensitive).
pub fn is_cbf_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cbf"))
}

/// A directory snapshot. Positions drive playback, numbers identify detector images.
#[derive(Debug)]
pub struct CbfSeries {
    pub files: Vec<(usize, PathBuf)>,
}

pub(crate) fn numbered_stem(path: &Path) -> Option<(&str, usize)> {
    if !is_cbf_path(path) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((prefix, stem[prefix.len()..].parse().ok()?))
}

impl CbfSeries {
    fn rotation_header(&self, i: usize) -> Option<(f64, f64)> {
        use std::io::Read;
        let mut buf = [0; 8192];
        let n = std::fs::File::open(&self.files[i].1).ok()?.read(&mut buf).ok()?;
        let end = buf[..n].windows(4).position(|w| w == BINARY_START).unwrap_or(n);
        let text = String::from_utf8_lossy(&buf[..end]);
        let start = first_number(header_line(&text, "Start_angle")?)?;
        let step = first_number(header_line(&text, "Angle_increment")?)?;
        (start.is_finite() && step.is_finite()).then_some((start, step))
    }

    fn exact_rotation(&self, cancelled: impl Fn() -> bool) -> Option<crate::rotation::Rotation> {
        let mut starts = Vec::with_capacity(self.files.len());
        let mut ends = Vec::with_capacity(self.files.len());
        for i in 0..self.files.len() {
            if cancelled() {
                return None;
            }
            let (a, d) = self.rotation_header(i)?;
            starts.push(a);
            ends.push(a + d);
        }
        crate::rotation::Rotation::new("Angle", starts, ends)
    }

    /// Large regular scans need only a few headers. If they disagree, index
    /// the individual headers off the UI thread until the dataset is closed.
    pub fn rotation(
        self: &Arc<Self>,
        selected: usize,
        ctx: &egui::Context,
        pending: &mut Option<tokio::sync::oneshot::Receiver<crate::rotation::Rotation>>,
    ) -> Option<crate::rotation::Rotation> {
        let n = self.files.len();
        if n <= 32 {
            return self.exact_rotation(|| false);
        }
        let (start, step) = self.rotation_header(selected)?;
        let number = self.files[selected].0 as f64;
        let predicted = |i: usize| start + (self.files[i].0 as f64 - number) * step;
        for k in 0..=8 {
            let i = k * (n - 1) / 8;
            let (a, d) = self.rotation_header(i)?;
            if (a - predicted(i)).abs() > step.abs() * 0.01 + 1e-6 || (d - step).abs() > 1e-6 {
                let (tx, rx) = tokio::sync::oneshot::channel();
                *pending = Some(rx);
                let series = self.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    if let Some(r) = series.exact_rotation(|| tx.is_closed()) {
                        let _ = tx.send(r);
                        ctx.request_repaint();
                    }
                });
                return None;
            }
        }
        if step == 0. {
            return None;
        }
        let starts: Vec<_> = (0..n).map(predicted).collect();
        let ends = starts.iter().map(|a| a + step).collect();
        crate::rotation::Rotation::new("Angle", starts, ends)
    }

    pub fn discover(path: &Path) -> Option<(Self, usize)> {
        let (prefix, _) = numbered_stem(path)?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let candidate = entry.path();
                let (other, number) = numbered_stem(&candidate)?;
                if other != prefix {
                    return None;
                }
                let kind = entry.file_type().ok()?;
                (kind.is_file() || (kind.is_symlink() && candidate.is_file())).then_some((number, candidate))
            })
            .collect();
        files.sort_unstable();
        let selected = files.iter().position(|(_, p)| p.file_name() == path.file_name())?;
        Some((Self { files }, selected))
    }

    pub fn load(&self, index: usize) -> Result<Frame> {
        let (number, path) = self.files.get(index).context("CBF index out of bounds")?;
        let mut frame = load_cbf(path)?;
        frame.metadata.nimages = Some(self.files.len() as u64);
        frame.metadata.image_number = (*number).try_into().ok();
        frame.metadata.name_pattern = Some(path.file_name().unwrap().to_string_lossy().into_owned());
        Ok(frame)
    }
}

/// Read a single-image CBF file (e.g. from a PILATUS or EIGER detector).
pub fn load_cbf(path: &Path) -> Result<Frame> {
    let data = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    decode_cbf(&data).with_context(|| format!("Cannot decode CBF {}", path.display()))
}

/// Decode a CBF byte buffer into a `Frame`.
///
/// Only the `x-CBF_BYTE_OFFSET` compression used by DECTRIS detectors is supported.
/// Negative pixel values (gaps = -1, bad pixels = -2) become masked pixels; values
/// above `u16::MAX` are clamped, as for 32-bit HDF5 data. Experiment metadata is
/// read from the SLS/DECTRIS "mini-CBF" header lines when present.
pub fn decode_cbf(data: &[u8]) -> Result<Frame> {
    let start = data
        .windows(BINARY_START.len())
        .position(|w| w == BINARY_START)
        .context("binary section start marker not found")?;
    let header = String::from_utf8_lossy(&data[..start]);
    let binary = &data[start + BINARY_START.len()..];

    let conversions = mime_field(&header, "conversions").unwrap_or_default();
    if !conversions.eq_ignore_ascii_case("x-CBF_BYTE_OFFSET") {
        bail!("unsupported CBF compression {conversions:?} (only x-CBF_BYTE_OFFSET is supported)");
    }
    let width: u32 = mime_number(&header, "X-Binary-Size-Fastest-Dimension")?;
    let height: u32 = mime_number(&header, "X-Binary-Size-Second-Dimension")?;
    let n = width as usize * height as usize;
    if let Ok(declared) = mime_number::<usize>(&header, "X-Binary-Number-of-Elements") {
        if declared != n {
            bail!("element count mismatch: header says {declared}, expected {width}x{height}={n}");
        }
    }
    let binary = match mime_number::<usize>(&header, "X-Binary-Size") {
        Ok(size) if size <= binary.len() => &binary[..size],
        _ => binary,
    };

    let values = decompress_byte_offset(binary, n)?;

    let mut pixels = Vec::with_capacity(n);
    let mut mask = vec![0u8; n];
    let mut any_masked = false;
    for (i, &v) in values.iter().enumerate() {
        if v < 0 {
            mask[i] = 1;
            any_masked = true;
            pixels.push(0);
        } else {
            pixels.push(v.min(u16::MAX as i64) as u16);
        }
    }

    let metadata = parse_mini_cbf_header(&header);
    let saturation_value = header_line(&header, "Count_cutoff")
        .and_then(|rest| first_number(rest))
        .map(|c| c.clamp(1.0, u16::MAX as f64) as u16)
        .unwrap_or(u16::MAX);

    Ok(Frame { pixels, pixel_mask: any_masked.then(|| Arc::from(mask)), width, height, saturation_value, metadata })
}

/// Undo CBF byte-offset compression: each value is a delta from the previous one,
/// stored as i8, escaping to i16, i32 and then i64 when the delta doesn't fit.
fn decompress_byte_offset(data: &[u8], n: usize) -> Result<Vec<i64>> {
    let mut out = Vec::with_capacity(n);
    let mut pos = 0;
    let mut value: i64 = 0;
    let truncated = || anyhow::anyhow!("compressed data truncated");
    while out.len() < n {
        let d8 = *data.get(pos).ok_or_else(truncated)? as i8;
        pos += 1;
        let delta = if d8 != i8::MIN {
            d8 as i64
        } else {
            let b = data.get(pos..pos + 2).ok_or_else(truncated)?;
            pos += 2;
            let d16 = i16::from_le_bytes([b[0], b[1]]);
            if d16 != i16::MIN {
                d16 as i64
            } else {
                let b = data.get(pos..pos + 4).ok_or_else(truncated)?;
                pos += 4;
                let d32 = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                if d32 != i32::MIN {
                    d32 as i64
                } else {
                    let b = data.get(pos..pos + 8).ok_or_else(truncated)?;
                    pos += 8;
                    i64::from_le_bytes(b.try_into().unwrap())
                }
            }
        };
        value = value.wrapping_add(delta);
        out.push(value);
    }
    Ok(out)
}

/// Value of a `Name: value` (or `name="value"`) MIME header field, unquoted.
fn mime_field<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.get(..name.len()).filter(|p| p.eq_ignore_ascii_case(name)).map(|_| &line[name.len()..])?;
        let rest = rest.trim_start().strip_prefix([':', '='])?;
        Some(rest.trim().trim_end_matches(';').trim_matches('"'))
    })
}

fn mime_number<T: std::str::FromStr>(header: &str, name: &str) -> Result<T> {
    mime_field(header, name)
        .with_context(|| format!("missing {name} in CBF header"))?
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid {name} in CBF header"))
}

/// Text after `# <key>` in a mini-CBF header line, e.g. `Wavelength 1.0 A` -> `1.0 A`.
fn header_line<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    header.lines().find_map(|line| {
        let rest = line.trim().strip_prefix('#')?.trim_start().strip_prefix(key)?;
        // Require a separator so e.g. "Exposure_time" doesn't match "Exposure_time_x".
        rest.starts_with([' ', ':', '=', '\t']).then(|| rest.trim_start_matches([' ', ':', '=', '\t']))
    })
}

/// All numbers in `s`, ignoring units and punctuation like `(244, 308)` or `172e-6 m x 172e-6 m`.
fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',')).filter_map(|tok| tok.parse().ok()).collect()
}

fn first_number(s: &str) -> Option<f64> {
    numbers(s).first().copied()
}

pub(crate) fn summary(path: &Path) -> Option<crate::catalogue::Summary> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(65536).read_to_end(&mut bytes).ok()?;
    let end = bytes.windows(4).position(|w| w == BINARY_START)?;
    let text = String::from_utf8_lossy(&bytes[..end]);
    let mut frame = parse_mini_cbf_header(&text);
    frame.data_collection_date = text.lines().map(|s| s.trim_start_matches(['#', ' ']).trim())
        .find(|s| s.as_bytes().get(4) == Some(&b'-') && s.contains('T')).map(str::to_owned);
    let value = |key| header_line(&text, key).and_then(first_number);
    Some(crate::catalogue::Summary {
        frame, omega: value("Start_angle"), step: value("Angle_increment"),
        kappa: value("Kappa"), phi: value("Phi"), ..Default::default()
    })
}

fn parse_mini_cbf_header(header: &str) -> FrameMetadata {
    let mut m = FrameMetadata::default();
    if let Some(v) = header_line(header, "Pixel_size").map(numbers) {
        m.pixel_size_x = v.first().copied();
        m.pixel_size_y = v.get(1).copied().or(m.pixel_size_x);
    }
    if let Some(v) = header_line(header, "Beam_xy").map(numbers) {
        m.beam_center_x = v.first().copied();
        m.beam_center_y = v.get(1).copied();
    }
    m.exposure_time = header_line(header, "Exposure_time").and_then(first_number);
    m.wavelength = header_line(header, "Wavelength").and_then(first_number);
    m.detector_distance = header_line(header, "Detector_distance").and_then(first_number);
    m.detector_model = header_line(header, "Detector").map(str::to_owned);
    m.nimages = Some(1);
    m
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn compress_byte_offset(values: &[i64]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut prev = 0i64;
        for &v in values {
            let d = v - prev;
            prev = v;
            if (-127..=127).contains(&d) {
                out.push(d as i8 as u8);
            } else if (-32767..=32767).contains(&d) {
                out.push(0x80);
                out.extend((d as i16).to_le_bytes());
            } else {
                out.push(0x80);
                out.extend(i16::MIN.to_le_bytes());
                out.extend((d as i32).to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn cbf_rotation_uses_detector_numbers_and_preserves_gaps() {
        let dir = std::env::temp_dir().join(format!("pumpkin-angles-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for i in 0..42 {
            if i != 3 {
                std::fs::write(
                    dir.join(format!("run_{:04}.cbf", i + 10)),
                    format!("# Start_angle {} deg\n# Angle_increment -0.5 deg\n", 5. - i as f64 * 0.5),
                )
                .unwrap();
            }
        }
        let (series, i) = CbfSeries::discover(&dir.join("run_0016.cbf")).unwrap();
        let series = Arc::new(series);
        let mut pending = None;
        let rotation = series.rotation(i, &Default::default(), &mut pending).unwrap();
        assert_eq!(rotation.label(i), "Angle 2.00°");
        assert_eq!(rotation.locate(3.25, 0), None);
        assert_eq!(rotation.locate(2.75, 0), Some(3));
        assert!(pending.is_none());
        std::fs::write(&series.files[0].1, "# Start_angle 12 deg\n# Angle_increment -0.5 deg\n").unwrap();
        assert!(series.rotation(i, &Default::default(), &mut pending).is_none());
        let exact = pending.unwrap().blocking_recv().unwrap();
        assert_eq!(exact.label(0), "Angle 12.00°");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn discovers_numbered_siblings_in_numeric_order() {
        let dir = std::env::temp_dir().join(format!("pumpkin-cbf-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for name in [
            "run[2]_010.cbf",
            "run[2]_2.CBF",
            "run[2]_15.cbf",
            "run[3]_1.cbf",
            "run[2]_2.tif",
            "run[2]_2_old.cbf",
            "run[2]_.cbf",
        ] {
            std::fs::write(dir.join(name), make_cbf(1, 1, &[42])).unwrap();
        }
        std::fs::create_dir(dir.join("run[2]_11.cbf")).unwrap();
        let (series, pos) = CbfSeries::discover(&dir.join("run[2]_010.cbf")).unwrap();
        assert_eq!(pos, 1);
        assert_eq!(series.files.iter().map(|f| f.0).collect::<Vec<_>>(), [2, 10, 15]);
        assert_eq!(series.load(pos).unwrap().metadata.image_number, Some(10));
        assert!(CbfSeries::discover(&dir.join("run[2]_2_old.cbf")).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    pub(crate) fn make_cbf(width: u32, height: u32, values: &[i64]) -> Vec<u8> {
        let binary = compress_byte_offset(values);
        let mut out = format!(
            "###CBF: VERSION 1.5\r\n\
             _array_data.header_contents\r\n\
             ;\r\n\
             # Pixel_size 75e-6 m x 75e-6 m\r\n\
             # Exposure_time 0.1000000 s\r\n\
             # Count_cutoff 1000 counts\r\n\
             # Beam_xy (1.50, 2.25) pixels\r\n\
             # Wavelength 1.0000 A\r\n\
             # Detector_distance 0.25000 m\r\n\
             ;\r\n\
             _array_data.data\r\n\
             ;\r\n\
             --CIF-BINARY-FORMAT-SECTION--\r\n\
             Content-Type: application/octet-stream;\r\n     conversions=\"x-CBF_BYTE_OFFSET\"\r\n\
             X-Binary-Size: {}\r\n\
             X-Binary-Element-Type: \"signed 32-bit integer\"\r\n\
             X-Binary-Number-of-Elements: {}\r\n\
             X-Binary-Size-Fastest-Dimension: {width}\r\n\
             X-Binary-Size-Second-Dimension: {height}\r\n\r\n",
            binary.len(),
            values.len(),
        )
        .into_bytes();
        out.extend(BINARY_START);
        out.extend(binary);
        out.extend(TRAILER);
        out
    }

    const TRAILER: &[u8] = b"\r\n--CIF-BINARY-FORMAT-SECTION----\r\n;\r\n";

    #[test]
    fn decodes_pixels_mask_and_metadata() {
        let values = [0, 5, -1, 300, 100_000, 7, -2, 40_000_000];
        let frame = decode_cbf(&make_cbf(4, 2, &values)).unwrap();
        assert_eq!((frame.width, frame.height), (4, 2));
        assert_eq!(frame.pixels, vec![0, 5, 0, 300, u16::MAX, 7, 0, u16::MAX]);
        assert!(frame.is_masked_index(2));
        assert!(frame.is_masked_index(6));
        assert!(!frame.is_masked_index(3));
        assert_eq!(frame.saturation_value, 1000);
        let m = &frame.metadata;
        assert_eq!(m.pixel_size_x, Some(75e-6));
        assert_eq!(m.pixel_size_y, Some(75e-6));
        assert_eq!((m.beam_center_x, m.beam_center_y), (Some(1.5), Some(2.25)));
        assert_eq!(m.wavelength, Some(1.0));
        assert_eq!(m.detector_distance, Some(0.25));
        assert_eq!(m.exposure_time, Some(0.1));
    }

    #[test]
    fn rejects_truncated_and_garbage() {
        let mut cbf = make_cbf(4, 2, &[1, 2, 3, 4, 5, 6, 7, 300]);
        cbf.truncate(cbf.len() - TRAILER.len() - 2);
        assert!(decode_cbf(&cbf).is_err());
        assert!(decode_cbf(b"not a cbf").is_err());
    }
}
