//! Wire formats for the optional external field solvers. Only CLI hosts launch processes.

use crate::magnetic::{FilamentLayout, Matrix, Port};
use crate::mesh::{Edge, Mesh, MM};
use kisi_board::num::Cx;
use kisi_sparse::RealCholesky;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub struct JobFile {
    pub path: String,
    pub content: String,
}

#[derive(Serialize, Deserialize)]
pub struct SolverJob {
    pub executable: String,
    pub override_env: String,
    pub args: Vec<String>,
    pub files: Vec<JobFile>,
    pub rayon_threads: Option<usize>,
}

impl SolverJob {
    pub(super) fn fastercap(files: Vec<JobFile>) -> Self {
        Self {
            executable: "FasterCap".into(),
            override_env: "KISI_FASTERCAP".into(),
            // Use the explicitly supplied deck mesh. Set the hierarchy's interaction
            // tolerance independently (-m multiplied by -d in FasterCap).
            args: ["-b", "stackup.lst", "-m1e32", "-d1e-32", "-t0.000001", "--report=result.json"]
                .map(str::to_string)
                .into(),
            files,
            rayon_threads: None,
        }
    }
}

#[derive(Deserialize)]
struct Status {
    exit_code: i32,
}

#[derive(Deserialize)]
struct CapReport {
    schema_version: u32,
    status: Status,
    last_completed_iteration: Option<usize>,
    iterations: Vec<CapIteration>,
    build: Value,
}

#[derive(Deserialize)]
struct CapIteration {
    iteration: usize,
    solve_status: Status,
    finite: bool,
    matrix: CapMatrix,
    panels: usize,
    settings: Value,
    quality: Value,
}

#[derive(Deserialize)]
struct CapMatrix {
    units: String,
    row_conductors: Vec<String>,
    column_conductors: Vec<String>,
    reference_column: Option<usize>,
    real: Vec<Vec<f64>>,
    imaginary: Vec<Vec<f64>>,
}

pub(super) fn capacitance(report: &Value, islands: usize, selected: usize) -> Result<(Matrix, Value), String> {
    let report: CapReport =
        serde_json::from_value(report.clone()).map_err(|e| format!("invalid FasterCap report: {e}"))?;
    if report.schema_version != 1 || report.status.exit_code != 0 {
        return Err("FasterCap report has an unsupported schema or a failed solve".into());
    }
    let iteration = report
        .iterations
        .last()
        .filter(|i| report.last_completed_iteration == Some(i.iteration) && i.solve_status.exit_code == 0 && i.finite)
        .ok_or("FasterCap produced no completed finite capacitance matrix")?;
    let matrix = &iteration.matrix;
    if matrix.units != "F"
        || matrix.reference_column.is_some()
        || matrix.row_conductors != matrix.column_conductors
        || !square(&matrix.real, islands)
        || !square(&matrix.imaginary, islands)
        || matrix.imaginary.iter().flatten().any(|&v| v != 0.0)
    {
        return Err("FasterCap returned an incompatible electrostatic matrix".into());
    }
    let mut order = vec![usize::MAX; islands];
    for (row, name) in matrix.row_conductors.iter().enumerate() {
        let id = name
            .strip_prefix('g')
            .and_then(|v| v.split_once('_'))
            .and_then(|(_, id)| id.parse::<usize>().ok())
            .filter(|&n| (1..=islands).contains(&n))
            .ok_or_else(|| format!("unexpected FasterCap conductor '{name}'"))?;
        if std::mem::replace(&mut order[id - 1], row) != usize::MAX {
            return Err(format!("FasterCap returned conductor {id} more than once"));
        }
    }
    if order.contains(&usize::MAX) {
        return Err("FasterCap omitted an exported conductor".into());
    }
    // Enforce reciprocity before reducing the floating block, retaining raw solver diagnostics.
    // The host gives FasterCap numerical coordinates in millimetres. Scaling all
    // lengths scales capacitance by the same factor; this keeps the engine's
    // dielectric diagonal coefficients away from its large-value threshold.
    let c = |i: usize, j: usize| 0.5 * MM * (matrix.real[order[i]][order[j]] + matrix.real[order[j]][order[i]]);
    let mut reduced: Matrix = (0..selected).map(|i| (0..selected).map(|j| Cx::new(c(i, j), 0.0)).collect()).collect();
    if islands > selected {
        let n = islands - selected;
        let lower = (0..n).flat_map(|i| (0..=i).map(move |j| (i, j, c(selected + i, selected + j))));
        let factor = RealCholesky::from_lower(n, lower).map_err(|e| format!("FasterCap floating conductors: {e}"))?;
        for j in 0..selected {
            let v = factor
                .solve((selected..islands).map(|k| c(k, j)))
                .map_err(|e| format!("FasterCap floating conductors: {e}"))?;
            for i in j..selected {
                let delta = v.iter().enumerate().map(|(k, x)| c(i, selected + k) * x).sum::<f64>();
                let z = Cx::new(reduced[i][j].re - delta, 0.0);
                reduced[i][j] = z;
                reduced[j][i] = z;
            }
        }
    }
    Ok((
        reduced,
        json!({"build": report.build, "raw_quality": iteration.quality, "settings": iteration.settings,
                        "capacitance_scale": MM,
                        "panels": iteration.panels, "iterations": report.iterations.len()}),
    ))
}

fn square<T>(matrix: &[Vec<T>], size: usize) -> bool {
    matrix.len() == size && matrix.iter().all(|row| row.len() == size)
}

/// The upstream API accepts point pairs. A star of point pairs per galvanic island spans the
/// same distributed drives as Kisi's ports. The same weights project the voltages back.
pub(super) struct MagneticPorts {
    basis: Vec<ExternalPort>,
    weights: Vec<Vec<(usize, f64)>>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct ExternalPort {
    positive: usize,
    negative: usize,
    name: String,
}

#[derive(Deserialize)]
struct ImpedanceReport {
    schema_version: u32,
    ports: Vec<ExternalPort>,
    frequencies_hz: Vec<f64>,
    impedance_ohm: Vec<Vec<Vec<Impedance>>>,
    provenance: Value,
}

#[derive(Deserialize)]
struct Impedance {
    re: f64,
    im: f64,
}

impl MagneticPorts {
    pub fn new(mesh: &Mesh<'_>, ports: &[Port<'_>]) -> Self {
        let sites: BTreeSet<_> = ports.iter().flat_map(|p| p.injection.iter().map(|&(i, _)| i)).collect();
        let mut anchors = BTreeMap::new();
        let mut basis = Vec::new();
        let mut indices = BTreeMap::new();
        for site in sites {
            let anchor = *anchors.entry(mesh.sites[site].island).or_insert(site);
            if anchor != site {
                let index = basis.len();
                indices.insert(site, index);
                basis.push(ExternalPort { positive: site, negative: anchor, name: format!("kisi_{index}") });
            }
        }
        let weights = ports
            .iter()
            .map(|p| p.injection.iter().filter_map(|(site, w)| indices.get(site).map(|&i| (i, *w))).collect())
            .collect();
        Self { basis, weights }
    }

    pub fn job(
        &self,
        mesh: &Mesh<'_>,
        frequencies: &[f64],
        layout: FilamentLayout,
        edge_grading: bool,
        workers: Option<usize>,
    ) -> SolverJob {
        let nodes: Vec<_> = (0..mesh.sites.len())
            .map(|i| {
                let [x, y, z] = mesh.point(i).map(|v| v * MM);
                json!({"x": x, "y": y, "z": z})
            })
            .collect();
        let sigma = 1.0 / mesh.rho;
        let occupied: BTreeSet<_> =
            if edge_grading { mesh.sites.iter().map(|s| (s.layer, s.net, s.xy)).collect() } else { BTreeSet::new() };
        let (segments, subdivisions): (Vec<_>, Vec<_>) = mesh
            .edges
            .iter()
            .map(|edge| {
                let (w, h, nw, nh, width_ratio, height_ratio) = if mesh.sites[edge.a].layer == mesh.sites[edge.b].layer
                {
                    let width_ratio = if edge_grading && exposed(mesh, &occupied, edge) { 2.0 } else { 1.0 };
                    (
                        edge.width,
                        edge.thickness,
                        layout.width,
                        layout.depth,
                        width_ratio,
                        if layout.surface { 2.0 } else { 1.0 },
                    )
                } else {
                    let side = edge.area.sqrt();
                    (side, side, 1, 1, 1.0, 1.0)
                };
                (
                    json!({"a": edge.a, "b": edge.b, "width": w * MM, "height": h * MM, "sigma": sigma}),
                    json!({"nw": nw, "nh": nh, "width_ratio": width_ratio, "height_ratio": height_ratio}),
                )
            })
            .unzip();
        let problem = json!({"geometry": {"nodes": nodes, "segments": segments}, "ports": self.basis,
                             "discretization": {"per_segment_graded": subdivisions}, "frequencies_hz": frequencies});
        SolverJob {
            executable: "fasterhenry".into(),
            override_env: "KISI_FASTERHENRY".into(),
            args: ["run", "problem.json", "--json", "result.json"].map(str::to_string).into(),
            files: vec![JobFile { path: "problem.json".into(), content: problem.to_string() }],
            rayon_threads: workers,
        }
    }

    pub fn response(&self, report: &Value, frequencies: &[f64]) -> Result<(Vec<Matrix>, Value), String> {
        let report: ImpedanceReport =
            serde_json::from_value(report.clone()).map_err(|e| format!("invalid fasterhenry report: {e}"))?;
        if report.schema_version != 1
            || self.basis != report.ports
            || frequencies.len() != report.frequencies_hz.len()
            || frequencies.iter().zip(&report.frequencies_hz).any(|(&f, &g)| (f - g).abs() > 2e-15 * f)
            || report.impedance_ohm.len() != frequencies.len()
            || report.impedance_ohm.iter().any(|m| !square(m, self.basis.len()))
        {
            return Err("fasterhenry returned an incompatible impedance sweep".into());
        }
        let matrices = report
            .impedance_ohm
            .iter()
            .map(|matrix| {
                self.weights
                    .iter()
                    .map(|sense| {
                        self.weights
                            .iter()
                            .map(|drive| {
                                sense.iter().fold(Cx::new(0.0, 0.0), |sum, &(i, a)| {
                                    drive.iter().fold(sum, |sum, &(j, b)| {
                                        let z = &matrix[i][j];
                                        sum + Cx::new(z.re, z.im).scale(a * b)
                                    })
                                })
                            })
                            .collect()
                    })
                    .collect()
            })
            .collect();
        Ok((matrices, report.provenance))
    }
}

fn exposed(mesh: &Mesh<'_>, occupied: &BTreeSet<(usize, u32, usize)>, edge: &Edge) -> bool {
    let nx = mesh.grid.nx;
    let along_x = mesh.sites[edge.a].xy / nx == mesh.sites[edge.b].xy / nx;
    [edge.a, edge.b].into_iter().any(|i| {
        let s = mesh.sites[i];
        let [coord, limit, step] = if along_x { [s.xy / nx, mesh.grid.ny, nx] } else { [s.xy % nx, nx, 1] };
        coord == 0
            || coord + 1 == limit
            || [s.xy - step, s.xy + step].into_iter().any(|xy| !occupied.contains(&(s.layer, s.net, xy)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastercap_reorders_and_eliminates_floating_conductors() {
        let mut report = json!({
            "schema_version": 1, "status": {"exit_code": 0}, "last_completed_iteration": 0,
            "build": {}, "iterations": [{
                "iteration": 0, "solve_status": {"exit_code": 0}, "finite": true, "panels": 36,
                "quality": {}, "settings": {}, "matrix": {
                    "units": "F", "row_conductors": ["g3_3", "g2_2", "g1_1"],
                    "column_conductors": ["g3_3", "g2_2", "g1_1"], "reference_column": null,
                    "real": [[8.0, -2.0, -4.0], [-2.0, 7.0, -1.0], [-4.0, -1.0, 9.0]],
                    "imaginary": [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]]
                }
            }]
        });
        let (c, _) = capacitance(&report, 3, 2).unwrap();
        assert!((c[0][0].re - 7e-3).abs() < 1e-14);
        assert!((c[0][1].re + 2e-3).abs() < 1e-14);
        assert!((c[1][1].re - 6.5e-3).abs() < 1e-14);
        assert_eq!(c[0][1], c[1][0]);
        report["status"]["exit_code"] = json!(75);
        assert!(capacitance(&report, 3, 2).is_err());
    }

    #[test]
    fn fasterhenry_projects_both_current_and_voltage() {
        let plan = MagneticPorts {
            basis: vec![
                ExternalPort { positive: 1, negative: 0, name: "p".into() },
                ExternalPort { positive: 2, negative: 0, name: "q".into() },
            ],
            weights: vec![vec![(0, 0.5), (1, -0.5)], vec![(1, 1.0)]],
        };
        let mut report = json!({
            "schema_version": 1, "ports": plan.basis, "frequencies_hz": [1.0],
            "impedance_ohm": [[
                [{"re": 5.0, "im": 7.0}, {"re": 1.0, "im": 2.0}],
                [{"re": 1.0, "im": 2.0}, {"re": 3.0, "im": 5.0}]
            ]], "provenance": {}
        });
        let (z, _) = plan.response(&report, &[1.0]).unwrap();
        assert_eq!(z[0][0][0], Cx::new(1.5, 2.0));
        assert_eq!(z[0][0][1], Cx::new(-1.0, -1.5));
        assert_eq!(z[0][0][1], z[0][1][0]);
        report["ports"].as_array_mut().unwrap().swap(0, 1);
        assert!(plan.response(&report, &[1.0]).is_err());
    }
}
