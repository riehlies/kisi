//! The extraction window: the board's copper that touches it, zones clipped to it, and the pads named as
//! terminals. Coordinates as in the board model (mm, y down).

use kisi_board::board::{pad_polygons, Board, Track, Via};
use kisi_board::geom::{clip_ring, BBox, P};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// A rectangular extraction window in KiCad coordinates, ordered as `[xmin, ymin, xmax, ymax]`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "[f64; 4]", into = "[f64; 4]")]
pub struct Window(pub(crate) [f64; 4]);

impl TryFrom<[f64; 4]> for Window {
    type Error = String;

    fn try_from(b: [f64; 4]) -> Result<Self, Self::Error> {
        if b.iter().all(|v| v.is_finite()) && b[0] < b[2] && b[1] < b[3] {
            Ok(Self(b))
        } else {
            Err("--bounds needs finite coordinates with xmin < xmax and ymin < ymax".into())
        }
    }
}

impl From<Window> for [f64; 4] {
    fn from(window: Window) -> Self {
        window.0
    }
}

impl FromStr for Window {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || "--bounds needs four comma-separated coordinates in mm (XMIN,YMIN,XMAX,YMAX)".to_string();
        let mut b = [0.0; 4];
        let mut parts = s.split(',');
        for value in &mut b {
            *value = parts.next().ok_or_else(invalid)?.trim().parse().map_err(|_| invalid())?;
        }
        if parts.next().is_some() {
            return Err(invalid());
        }
        Self::try_from(b)
    }
}

impl Window {
    fn candidate<T>(self, source_index: usize, bounds: BBox, margin: f64, geometry: T) -> Option<Candidate<T>> {
        let [xmin, ymin, xmax, ymax] = self.0;
        let [x0, y0] = bounds.min.map(|x| x - margin);
        let [x1, y1] = bounds.max.map(|x| x + margin);
        (bounds.is_valid() && x0 <= xmax && y0 <= ymax && x1 >= xmin && y1 >= ymin).then_some(Candidate {
            source_index,
            extends_outside_window: x0 < xmin || y0 < ymin || x1 > xmax || y1 > ymax,
            geometry,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Candidate<T> {
    pub(crate) source_index: usize,
    pub(crate) extends_outside_window: bool,
    pub(crate) geometry: T,
}

#[derive(Serialize)]
pub(crate) struct PadGeometry<'a> {
    pub(crate) reference: &'a str,
    pub(crate) number: &'a str,
    pub(crate) at: P,
    pub(crate) polygons: Vec<Vec<P>>,
    pub(crate) layers: &'a [u16],
    pub(crate) net: u32,
    pub(crate) drill: f64,
    pub(crate) plated: bool,
}

#[derive(Serialize)]
pub(crate) struct ZoneGeometry<'a> {
    pub(crate) layer: u16,
    pub(crate) net: u32,
    pub(crate) points: Cow<'a, [P]>,
}

#[derive(Serialize)]
pub(crate) struct Terminal<'a> {
    pub(crate) name: &'a str,
    /// `source_index` of each matching pad instance. Several instances can share a pad number.
    pub(crate) pad_indices: Vec<usize>,
}

/// Local board geometry, with filled zones clipped to the extraction window.
#[derive(Serialize)]
pub(crate) struct Region<'a> {
    pub(crate) bounds: Window,
    pub(crate) nets: &'a [String],
    pub(crate) outline: &'a [Vec<P>],
    pub(crate) tracks: Vec<Candidate<&'a Track>>,
    pub(crate) vias: Vec<Candidate<&'a Via>>,
    pub(crate) pads: Vec<Candidate<PadGeometry<'a>>>,
    pub(crate) zones: Vec<Candidate<ZoneGeometry<'a>>>,
    pub(crate) terminals: Vec<Terminal<'a>>,
    pub(crate) reference_pad: Option<Terminal<'a>>,
}

/// Select geometry independently of net or terminal names, so adjacent conductors remain in the model.
pub(crate) fn prepare<'a>(
    board: &'a Board,
    bounds: Window,
    pad_names: &'a [String],
    reference_pad: Option<&'a str>,
) -> Result<Region<'a>, String> {
    let tracks = board
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| !track.pad)
        .filter_map(|(i, t)| bounds.candidate(i, BBox::of(&[t.a, t.b]), t.width * 0.5, t))
        .collect();
    let vias = board
        .vias
        .iter()
        .enumerate()
        .filter_map(|(i, v)| bounds.candidate(i, BBox::of(&[v.at]), v.size.max(v.drill) * 0.5, v))
        .collect();
    let zones = board
        .zones
        .iter()
        .enumerate()
        .filter_map(|(i, z)| {
            let geometry = ZoneGeometry { layer: z.layer, net: z.net, points: Cow::Borrowed(&z.pts) };
            let mut candidate = bounds.candidate(i, z.bbox, 0.0, geometry)?;
            if candidate.extends_outside_window {
                let [xmin, ymin, xmax, ymax] = bounds.0;
                let mut points = clip_ring(&z.pts, bounds.0);
                // Interpolated intersections can round a few ulps past a window edge.
                for [x, y] in &mut points {
                    *x = x.clamp(xmin, xmax);
                    *y = y.clamp(ymin, ymax);
                }
                candidate.geometry.points = Cow::Owned(points);
            }
            (candidate.geometry.points.len() >= 3).then_some(candidate)
        })
        .collect();
    let pads: Vec<_> = board
        .pads
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let polygons = pad_polygons(p);
            let mut bbox = BBox::empty();
            for point in polygons.iter().flatten() {
                bbox.add(*point);
            }
            if p.drill > 0.0 {
                let r = p.drill * 0.5;
                bbox.add(p.at.map(|x| x - r));
                bbox.add(p.at.map(|x| x + r));
            }
            let geometry = PadGeometry {
                reference: &board.footprints[p.fp as usize].reference,
                number: &p.number,
                at: p.at,
                polygons,
                layers: &p.layers,
                net: p.net,
                drill: p.drill,
                plated: p.plated,
            };
            bounds.candidate(i, bbox, 0.0, geometry)
        })
        .collect();

    let mut pad_indices = HashMap::<String, Vec<usize>>::new();
    for candidate in &pads {
        let p = &candidate.geometry;
        if !p.number.is_empty() && (p.drill == 0.0 || p.plated) {
            pad_indices.entry(format!("{}.{}", p.reference, p.number)).or_default().push(candidate.source_index);
        }
    }
    let terminal = |name| {
        let pad_indices = pad_indices.get(name).ok_or_else(|| format!("copper pad '{name}' not found in --bounds"))?;
        Ok::<_, String>(Terminal { name, pad_indices: pad_indices.clone() })
    };
    let mut seen = HashSet::new();
    let terminals = pad_names
        .iter()
        .map(|name| {
            if !seen.insert(name) {
                return Err(format!("duplicate --pad '{name}'"));
            }
            terminal(name.as_str())
        })
        .collect::<Result<_, _>>()?;
    let reference_pad = reference_pad.map(terminal).transpose()?;

    Ok(Region {
        bounds,
        nets: &board.nets,
        outline: &board.outline,
        tracks,
        vias,
        pads,
        zones,
        terminals,
        reference_pad,
    })
}
