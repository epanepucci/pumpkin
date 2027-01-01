use crate::frame::FrameMetadata;
use crate::hdf5_loader::{read_energy_ev, read_scalar_f64, read_string_dataset};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

#[derive(Default, Clone, Debug)]
pub struct Summary {
    pub frame: FrameMetadata,
    pub photon: Option<f64>,
    pub detector_fallback: bool,
    pub frame_time: Option<f64>,
    pub collected: Option<i64>,
    pub written: Option<i64>,
    pub sample: Option<String>,
    pub kappa: Option<f64>,
    pub phi: Option<f64>,
    pub omega: Option<f64>,
    pub step: Option<f64>,
}

impl Summary {
    // Only scalars and the first point of each axis. Never follow image links or load masks.
    pub fn hdf(file: &hdf5_metno::File) -> Self {
        let det = |key: &str| format!("/entry/instrument/detector/{key}");
        let specific = |key: &str| det(&format!("detectorSpecific/{key}"));
        let number = |key: &str| read_scalar_f64(file, &det(key)).ok();
        let count = |key: &str| file.dataset(&specific(key)).ok()?.read_scalar::<i64>().ok().filter(|v| *v >= 0);
        let axis = |key: &str| {
            ["goniometer", "transformations"].into_iter().find_map(|group| {
                let ds = file.dataset(&format!("/entry/sample/{group}/{key}")).ok()?;
                if ds.is_scalar() {
                    ds.read_scalar().ok()
                } else {
                    ds.read_slice_1d::<f64, _>(0..1).ok()?.first().copied()
                }
            })
        };
        let photon = read_energy_ev(file, &specific("photon_energy"));
        let wavelength = read_scalar_f64(file, "/entry/instrument/beam/incident_wavelength").ok();
        let incident = read_energy_ev(file, "/entry/instrument/beam/incident_energy");
        let incident_energy =
            incident.or_else(|| if wavelength.is_some_and(|w| w.is_finite() && w > 0.) { None } else { photon });
        let frame = FrameMetadata {
            beam_center_x: number("beam_center_x"),
            beam_center_y: number("beam_center_y"),
            detector_distance: number("detector_distance").or_else(|| number("distance")),
            wavelength,
            incident_energy,
            detector_model: read_string_dataset(file, &det("description")),
            pixel_size_x: number("x_pixel_size"),
            pixel_size_y: number("y_pixel_size"),
            exposure_time: number("count_time"),
            nimages: count("nimages").map(|v| v as u64),
            ntrigger: count("ntrigger").map(|v| v as u64),
            data_collection_date: read_string_dataset(file, &specific("data_collection_date"))
                .or_else(|| read_string_dataset(file, "/entry/start_time")),
            ..Default::default()
        };
        Self {
            frame,
            photon,
            detector_fallback: incident.is_none() && incident_energy.is_some(),
            frame_time: number("frame_time"),
            collected: count("nimages_collected"),
            written: count("nimages_written"),
            sample: read_string_dataset(file, "/entry/sample/name"),
            kappa: axis("kappa"),
            phi: axis("phi"),
            omega: axis("omega"),
            step: axis("omega_range_average"),
        }
    }
    pub fn acquired(&self) -> Option<i64> {
        let s = self.frame.data_collection_date.as_deref()?.trim();
        DateTime::parse_from_rfc3339(s).map(|v| v.timestamp()).ok().or_else(|| {
            let t = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
                .iter()
                .find_map(|fmt| NaiveDateTime::parse_from_str(s, fmt).ok())?;
            Some(Local.from_local_datetime(&t).single()?.timestamp())
        })
    }
    pub fn pending(&self) -> bool {
        self.total().is_none_or(|n| n == 0 || self.written.is_some_and(|w| w < n as i64))
    }
    pub fn total(&self) -> Option<u64> {
        self.frame.nimages?.checked_mul(self.frame.ntrigger.unwrap_or(1))
    }
}
