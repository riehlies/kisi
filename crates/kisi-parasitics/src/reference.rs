//! Comparison of the unreduced magnetic solve against externally supplied impedance samples.

use crate::magnetic::Matrix;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MqsReference {
    source: String,
    ports: Vec<[String; 2]>,
    relative_tolerance: f64,
    frequencies_hz: Vec<f64>,
    z_rl_ohm: Vec<Vec<Vec<[f64; 2]>>>,
}

#[derive(Serialize)]
pub(super) struct ReferenceCheck {
    pub frequency_hz: f64,
    pub max_resistance_error: f64,
    pub max_reactance_error: Option<f64>,
    pub within_tolerance: bool,
}

#[derive(Serialize)]
pub(super) struct ReferenceReport<'a> {
    pub source: &'a str,
    pub relative_tolerance: f64,
    pub sample_span_hz: [f64; 2],
    pub samples: Vec<ReferenceCheck>,
}

impl MqsReference {
    pub(super) fn validate(&self, ports: &[(&str, &str)], upper: f64) -> Result<(), String> {
        if self.source.trim().is_empty() || self.source.chars().any(char::is_control) {
            return Err("MQS reference source needs a nonempty one-line description".into());
        }
        if self.ports.len() != ports.len()
            || self.ports.iter().zip(ports).any(|([plus, minus], &(a, b))| plus != a || minus != b)
        {
            return Err("MQS reference ports must match the order and polarity of --port".into());
        }
        if !(0.0 < self.relative_tolerance && self.relative_tolerance <= 1.0) {
            return Err("MQS reference relative_tolerance must be greater than 0 and at most 1".into());
        }
        let fs = &self.frequencies_hz;
        if fs.is_empty()
            || fs.len() > 32
            || fs.iter().any(|&f| !f.is_finite() || !(0.0..=upper).contains(&f))
            || fs.windows(2).any(|p| p[0] >= p[1])
        {
            return Err("MQS reference needs 1 to 32 increasing frequencies inside the SPICE fit band".into());
        }
        if self.z_rl_ohm.len() != fs.len() {
            return Err("MQS reference needs one impedance matrix per frequency".into());
        }
        let n = ports.len();
        for (&f, matrix) in fs.iter().zip(&self.z_rl_ohm) {
            if matrix.len() != n || matrix.iter().any(|row| row.len() != n) {
                return Err("MQS reference impedance matrices must be square with one row per port".into());
            }
            if matrix.iter().enumerate().any(|(i, row)| {
                row[i][0] <= 0.0
                    || (f > 0.0 && row[i][1] <= 0.0)
                    || row.iter().flatten().any(|v| !v.is_finite())
                    || (f == 0.0 && row.iter().any(|v| v[1] != 0.0))
            }) {
                return Err(
                    "MQS reference needs finite impedances, positive driving-point R and AC X, and zero DC X".into()
                );
            }
        }
        Ok(())
    }

    pub(super) fn compare(
        &self,
        mut response: impl FnMut(f64) -> Result<Matrix, String>,
    ) -> Result<ReferenceReport<'_>, String> {
        let mut samples = Vec::new();
        for (&frequency_hz, reference) in self.frequencies_hz.iter().zip(&self.z_rl_ohm) {
            let actual = response(frequency_hz)?;
            let error = |part: usize| {
                let mut max_error: f64 = 0.0;
                for (i, row) in reference.iter().enumerate() {
                    for (j, value) in row.iter().enumerate() {
                        let scale = row[i][part].sqrt() * reference[j][j][part].sqrt();
                        let z = actual[i][j];
                        let component = [z.re, z.im][part];
                        max_error = max_error.max((component - value[part]).abs() / scale);
                    }
                }
                max_error
            };
            let max_resistance_error = error(0);
            let max_reactance_error = (frequency_hz > 0.0).then(|| error(1));
            let within_tolerance = max_resistance_error <= self.relative_tolerance
                && max_reactance_error.is_none_or(|e| e <= self.relative_tolerance);
            samples.push(ReferenceCheck { frequency_hz, max_resistance_error, max_reactance_error, within_tolerance });
        }
        let sample_span_hz = [samples[0].frequency_hz, samples[samples.len() - 1].frequency_hz];
        Ok(ReferenceReport {
            source: &self.source,
            relative_tolerance: self.relative_tolerance,
            sample_span_hz,
            samples,
        })
    }
}
