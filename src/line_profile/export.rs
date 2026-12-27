//! Export the cached measurement, never a second analysis of the current view.
use super::{Analysis, Frame};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub enum Format {
    Csv,
    Json,
}

fn records(a: &Analysis) -> Vec<Value> {
    let mut rows = Vec::new();
    let step = a.line[0].distance(a.line[1]) / a.raw.len().saturating_sub(1).max(1) as f32;
    for (i, (&v, &bg)) in a.raw.iter().zip(&a.background).enumerate() {
        let d = i as f32 * step;
        let p = a.point(d);
        rows.push(json!({"type":"sample","index":i,"distance_px":d,"x_px":p.x,"y_px":p.y,
            "raw_counts":v,"background_counts":bg,"corrected_counts":v-bg,"valid":v.is_finite()}));
    }
    for (i, (&d, m)) in a.peaks.iter().zip(&a.details).enumerate() {
        let p = a.point(d);
        let v = a.raw[m.sample];
        let bg = a.background[m.sample];
        let order = a.fit.as_ref().filter(|f| f.accepted[i]).map(|f| ((d - f.origin) / f.period).round() as i32);
        rows.push(json!({"type":"peak","index":i,"distance_px":d,"x_px":p.x,"y_px":p.y,
            "raw_counts":v,"background_counts":bg,"corrected_counts":v-bg,"snr":m.snr,
            "fwhm_px":m.fwhm(),"resolution_A":m.resolution,"accepted":a.accepted(i),"relative_order":order,
            "next_pair_repeat_A":a.pairs.get(i).copied().flatten()}));
    }
    if let Some(f) = &a.fit {
        for &d in &f.missing {
            let p = a.point(d);
            rows.push(json!({"type":"predicted","distance_px":d,"x_px":p.x,"y_px":p.y,
                "relative_order":((d-f.origin)/f.period).round() as i32}));
        }
    }
    let f = a.fit.as_ref();
    rows.push(json!({"type":"summary","width_px":a.width,"mean_fwhm_px":a.mean_width(),
        "period_px":f.map(|v|v.period),"period_se_px":f.map(|v|v.period_se),
        "rms_px":f.map(|v|v.rms),"repeat_A":f.and_then(|v|v.repeat),"repeat_se_A":f.and_then(|v|v.repeat_se),
        "delta_q_inv_A":f.and_then(|v|v.repeat).map(f64::recip),"invalid_samples":a.gaps}));
    rows
}

fn encode(a: &Analysis, frame: &Frame, format: Format) -> anyhow::Result<Vec<u8>> {
    let rows = records(a);
    match format {
        Format::Json => Ok(serde_json::to_vec_pretty(&json!({
            "metadata":frame.metadata,"saturation_counts":frame.saturation_value,
            "settings":a.settings,"drawn_line_px":a.original.map(|p|[p.x,p.y]),
            "measured_line_px":a.line.map(|p|[p.x,p.y]),"refined":a.refined,
            "rejected_positions_px":a.rejected.iter().map(|p|[p.x,p.y]).collect::<Vec<_>>(),
            "records":rows
        }))?),
        Format::Csv => {
            // Only numeric values, booleans and fixed record names enter this table.
            let header = "type,index,distance_px,x_px,y_px,raw_counts,background_counts,corrected_counts,valid,snr,fwhm_px,resolution_A,accepted,relative_order,next_pair_repeat_A,width_px,mean_fwhm_px,period_px,period_se_px,rms_px,repeat_A,repeat_se_A,delta_q_inv_A,invalid_samples";
            let mut out = Vec::new();
            writeln!(out, "{header}")?;
            for row in rows {
                for (i, key) in header.split(',').enumerate() {
                    if i > 0 {
                        out.push(b',')
                    }
                    match &row[key] {
                        Value::Null => (),
                        Value::String(s) => out.extend_from_slice(s.as_bytes()),
                        v => write!(out, "{v}")?,
                    }
                }
                out.push(b'\n');
            }
            Ok(out)
        }
    }
}

pub fn save(a: &Analysis, frame: &Frame, format: Format, dir: &Path) -> anyhow::Result<PathBuf> {
    let bytes = encode(a, frame, format)?;
    let filename = crate::png_export::derive_filename(frame);
    let stem = filename.trim_end_matches(".png");
    let ext = match format {
        Format::Csv => "csv",
        Format::Json => "json",
    };
    for i in 0.. {
        let suffix = if i == 0 { String::new() } else { format!("_{i}") };
        let path = dir.join(format!("{stem}_profile{suffix}.{ext}"));
        match File::create_new(&path) {
            Ok(mut f) => {
                f.write_all(&bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
}
