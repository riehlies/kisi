//! The extraction window chosen from the terminals, and terminals chosen from parts and nets.
//!
//! * `--loop A,B[,C…]`: the ports along a current loop through these parts, from the nets that neighbours share.
//! * `--net NET`: a pad of every piece of the net's copper as an electrode.
//! * Without `--bounds`: capacitance needs the electrodes' whole copper, so the window goes around it, followed
//!   through tracks, vias, pads and zones, with a margin that follows the distance to the next plane (its field
//!   spreads that far) and a raster that follows the copper's width. R and L depend on how the current spreads in planes and
//!   pours: the window grows from the ports' pads, its margin doubled each time, until a fast DC solution changes by
//!   less than `SETTLED`; the smaller of the last two windows is taken, with that change as its measured error.

use crate::options::{port_pair, Accuracy, Args, ElectricBackend, OtherNets, Stage};
use crate::region::Window;
use kisi_board::board::{pad_polygons, Board};
use kisi_board::geom::{dot, len, sub, BBox, P};
use kisi_pi::pi::is_ground_name;
use serde_json::{json, Value};
use std::borrow::Cow;

/// Largest relative change of R and L over the last doubling of the margin.
const SETTLED: f64 = 0.05;
/// First margin around the ports' pads (mm), and the largest side a window grows to.
const FIRST_MARGIN_MM: f64 = 1.0;
const MAX_SIDE_MM: f64 = 24.0;
/// Margin around an electrode's whole copper: this many times its distance to the nearest plane, within limits (mm).
const PLANE_DISTANCES: f64 = 2.0;
const NODE_MARGIN_MM: [f64; 2] = [1.0, 3.0];
/// Margin around the pads of an electrode whose copper is too large for a window (mm).
const PLANE_MARGIN_MM: f64 = 4.0;
/// The finest cells across an electrode's narrowest track or pad, at least: the first that fits the electric grid's
/// voxel limit (at `fast` the last). 4, 6 and 8 cells across the 0.3 mm line of the coupon pair_2layer: 8, 4 and 2 % low.
const CELLS_ACROSS: [u32; 3] = [8, 6, 4];
/// Copper closer than this touches (mm), as in the PDN grid.
const TOUCH_MM: f64 = 0.002;

/// An outline: points with a radius around them; closed ones are filled.
struct Outline<'a> {
    pts: Cow<'a, [P]>,
    r: f64,
    closed: bool,
}

/// One piece of a net's copper in the board file.
struct Item<'a> {
    /// bit per copper layer
    layers: u128,
    outlines: Vec<Outline<'a>>,
    bbox: BBox,
    /// index of the pad
    pad: Option<usize>,
}

impl<'a> Item<'a> {
    fn new(layers: impl Iterator<Item = u16>, outlines: Vec<Outline<'a>>, pad: Option<usize>) -> Self {
        let mut bbox = BBox::empty();
        for o in &outlines {
            for p in o.pts.iter() {
                bbox.add([p[0] - o.r, p[1] - o.r]);
                bbox.add([p[0] + o.r, p[1] + o.r]);
            }
        }
        Item { layers: layers.fold(0, |m, l| m | 1u128 << (l as u32).min(127)), outlines, bbox, pad }
    }
    fn touches(&self, o: &Item) -> bool {
        self.layers & o.layers != 0
            && (0..2)
                .all(|k| self.bbox.min[k] <= o.bbox.max[k] + TOUCH_MM && o.bbox.min[k] <= self.bbox.max[k] + TOUCH_MM)
            && self.outlines.iter().any(|a| o.outlines.iter().any(|b| outlines_touch(a, b)))
    }
}

fn inside(p: P, ring: &[P]) -> bool {
    let mut odd = false;
    let mut b = ring[ring.len() - 1];
    for &a in ring {
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            odd = !odd;
        }
        b = a;
    }
    odd
}

fn point_segment(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let t = if dot(d, d) > 0.0 { (dot(sub(p, a), d) / dot(d, d)).clamp(0.0, 1.0) } else { 0.0 };
    len(sub(p, [a[0] + t * d[0], a[1] + t * d[1]]))
}

fn segments_cross(a: P, b: P, c: P, d: P) -> bool {
    let side = |p: P, q: P, r: P| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// The edges of an outline; a single point is an edge of length 0.
fn edges(o: &Outline) -> impl Iterator<Item = (P, P)> + Clone {
    let pts = &o.pts;
    let n = pts.len();
    let count = if n == 1 || o.closed { n } else { n - 1 };
    let v: Vec<(P, P)> = (0..count).map(|i| (pts[i], pts[(i + 1) % n])).collect();
    v.into_iter()
}

fn outlines_touch(a: &Outline, b: &Outline) -> bool {
    if (b.closed && inside(a.pts[0], &b.pts)) || (a.closed && inside(b.pts[0], &a.pts)) {
        return true;
    }
    let reach = a.r + b.r + TOUCH_MM;
    let eb = edges(b);
    edges(a).any(|(p, q)| {
        let (x0, x1) = (p[0].min(q[0]) - reach, p[0].max(q[0]) + reach);
        let (y0, y1) = (p[1].min(q[1]) - reach, p[1].max(q[1]) + reach);
        eb.clone().any(|(c, d)| {
            c[0].min(d[0]) <= x1
                && c[0].max(d[0]) >= x0
                && c[1].min(d[1]) <= y1
                && c[1].max(d[1]) >= y0
                && (segments_cross(p, q, c, d)
                    || point_segment(p, c, d) <= reach
                    || point_segment(q, c, d) <= reach
                    || point_segment(c, p, q) <= reach
                    || point_segment(d, p, q) <= reach)
        })
    })
}

/// The copper of a net, as items.
fn net_items(board: &Board, net: u32) -> Vec<Item<'_>> {
    let tracks = board.tracks.iter().filter(|t| t.net == net && !t.pad).map(|t| {
        Item::new(
            std::iter::once(t.layer),
            vec![Outline { pts: vec![t.a, t.b].into(), r: t.width * 0.5, closed: false }],
            None,
        )
    });
    let vias = board.vias.iter().filter(|v| v.net == net).map(|v| {
        Item::new(v.from..=v.to, vec![Outline { pts: vec![v.at].into(), r: v.size * 0.5, closed: false }], None)
    });
    let pads = board.pads.iter().enumerate().filter(|(_, p)| p.net == net).map(|(i, p)| {
        let o = pad_polygons(p).into_iter().filter(|r| r.len() >= 3);
        let o = o.map(|r| Outline { pts: r.into(), r: 0.0, closed: true }).collect();
        Item::new(p.layers.iter().copied(), o, Some(i))
    });
    let zones = board.zones.iter().filter(|z| z.net == net && z.pts.len() >= 3).map(|z| {
        let o = Outline { pts: Cow::Borrowed(&z.pts[..]), r: 0.0, closed: true };
        Item::new(std::iter::once(z.layer), vec![o], None)
    });
    pads.chain(tracks).chain(vias).chain(zones).collect()
}

/// The pieces of a net's copper: for every item the number of its piece.
fn pieces(items: &[Item]) -> Vec<usize> {
    let mut of = vec![usize::MAX; items.len()];
    let mut n = 0;
    for start in 0..items.len() {
        if of[start] != usize::MAX {
            continue;
        }
        of[start] = n;
        let mut queue = vec![start];
        while let Some(i) = queue.pop() {
            for j in 0..items.len() {
                if of[j] == usize::MAX && items[i].touches(&items[j]) {
                    of[j] = n;
                    queue.push(j);
                }
            }
        }
        n += 1;
    }
    of
}

/// Copper of other nets lies over or under at least half of these items on a plane's layer: the smallest such
/// distance (mm) per layer the items use, of those the largest. None: a layer has no plane at all.
fn plane_distance(board: &Board, net: u32, items: &[&Item]) -> Option<f64> {
    let stack = board.stackup();
    // from the middle of copper layer a to that of b, less half of both
    let gap = |a: usize, b: usize| {
        let (a, b) = (a.min(b), a.max(b));
        (a..b).map(|l| stack.dielectrics.get(l).map_or(0.0, |d| d.thickness)).sum::<f64>()
            + (a + 1..b).map(|l| stack.copper[l].thickness).sum::<f64>()
    };
    let covered = |layer: usize, on: usize| {
        let zones: Vec<_> =
            board.zones.iter().filter(|z| z.layer as usize == layer && z.net != net && z.pts.len() >= 3).collect();
        let points: Vec<P> = items
            .iter()
            .filter(|x| x.layers >> on & 1 == 1)
            .flat_map(|x| x.outlines.iter().flat_map(|o| o.pts.iter().copied()))
            .collect();
        let over = |p: &P| {
            zones.iter().any(|z| (0..2).all(|k| z.bbox.min[k] <= p[k] && p[k] <= z.bbox.max[k]) && inside(*p, &z.pts))
        };
        !points.is_empty() && 2 * points.iter().filter(|p| over(p)).count() >= points.len()
    };
    let n = stack.copper.len();
    let used = (0..n).filter(|&l| items.iter().any(|x| x.layers >> l & 1 == 1));
    let nearest = used.map(|l| {
        let mut others: Vec<usize> = (0..n).filter(|&o| o != l).collect();
        others.sort_by(|&a, &b| gap(l, a).total_cmp(&gap(l, b)));
        others.into_iter().find(|&o| covered(o, l)).map(|o| gap(l, o))
    });
    nearest.reduce(|a, b| Some(a?.max(b?))).flatten()
}

fn node_margin(board: &Board, net: u32, items: &[&Item]) -> f64 {
    let [lo, hi] = NODE_MARGIN_MM;
    plane_distance(board, net, items).map_or(hi, |d| (PLANE_DISTANCES * d).clamp(lo, hi))
}

fn join(a: &mut BBox, b: &BBox) {
    a.add(b.min);
    a.add(b.max);
}

fn side(b: &BBox) -> f64 {
    (b.max[0] - b.min[0]).max(b.max[1] - b.min[1])
}

fn grown(b: &BBox, m: f64) -> BBox {
    BBox { min: b.min.map(|x| x - m), max: b.max.map(|x| x + m) }
}

/// The part of `b` on the board (nothing is outside its edge), rounded outwards to 0.01 mm.
fn on_board(board: &Board, b: &BBox) -> Result<Window, String> {
    let e = board.bbox.filter(|e| e.is_valid()).map(|e| grown(&e, 0.5));
    let lo = |k: usize| (e.map_or(b.min[k], |e| b.min[k].max(e.min[k])) * 100.0).floor() / 100.0;
    let hi = |k: usize| (e.map_or(b.max[k], |e| b.max[k].min(e.max[k])) * 100.0).ceil() / 100.0;
    Window::try_from([lo(0), lo(1), hi(0), hi(1)])
}

fn pad_name(board: &Board, i: usize) -> String {
    let p = &board.pads[i];
    format!("{}.{}", board.footprints[p.fp as usize].reference, p.number)
}

fn conducts(board: &Board, i: usize) -> bool {
    let p = &board.pads[i];
    !p.number.is_empty() && (p.drill == 0.0 || p.plated)
}

/// The indices of the pads called `REF.PAD`.
fn pads_called(board: &Board, name: &str) -> Result<Vec<usize>, String> {
    let v: Vec<usize> = (0..board.pads.len()).filter(|&i| conducts(board, i) && pad_name(board, i) == name).collect();
    if v.is_empty() {
        return Err(format!("the board has no copper pad '{name}'"));
    }
    Ok(v)
}

fn pad_box(board: &Board, i: usize) -> BBox {
    let mut b = BBox::empty();
    pad_polygons(&board.pads[i]).iter().flatten().for_each(|&p| b.add(p));
    b.add(board.pads[i].at);
    b
}

fn list(names: &[String]) -> String {
    match names.len() {
        0..=8 => names.join(", "),
        n => format!("{}, … ({n})", names[..8].join(", ")),
    }
}

/// The ports along the loop through `parts`: from each part to the next over a net both are on.
/// Returns the ports and, per port, what was chosen and what else it could have been.
fn loop_ports(board: &Board, text: &str) -> Result<(Vec<String>, Vec<Value>), String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    let n = parts.len();
    if n < 2 || parts.iter().any(|p| p.is_empty()) || (1..n).any(|i| parts[..i].contains(&parts[i])) {
        return Err(format!(
            "--loop '{text}' needs two or more different parts in the order of the current, REF,REF[,REF…]"
        ));
    }
    let pads: Vec<Vec<usize>> = parts
        .iter()
        .map(|r| {
            let v: Vec<usize> = (0..board.pads.len())
                .filter(|&i| conducts(board, i) && board.footprints[board.pads[i].fp as usize].reference == *r)
                .collect();
            if v.is_empty() {
                Err(format!("--loop: the board has no part '{r}' with copper pads"))
            } else {
                Ok(v)
            }
        })
        .collect::<Result<_, _>>()?;
    let nets_of = |k: usize| {
        let mut v: Vec<u32> = pads[k].iter().map(|&i| board.pads[i].net).filter(|&x| x != 0).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let name = |net: u32| board.net_name(net).to_string();
    let hops = if n == 2 { vec![(0, 1), (1, 0)] } else { (0..n).map(|k| (k, (k + 1) % n)).collect::<Vec<_>>() };
    let mut nets: Vec<u32> = Vec::new();
    if n == 2 {
        let b = nets_of(1);
        let mut shared: Vec<u32> = nets_of(0).into_iter().filter(|x| b.contains(x)).collect();
        if shared.len() != 2 {
            let names: Vec<String> = shared.iter().map(|&x| name(x)).collect();
            return Err(format!(
                "--loop {text}: a loop of two parts needs exactly two nets that both are on, these share {}{}; name the current path with --port PLUS,MINUS",
                shared.len(),
                if names.is_empty() { String::new() } else { format!(" ({})", list(&names)) }
            ));
        }
        // out over the supply, back over the ground
        shared.sort_by_key(|&x| (is_ground_name(board.net_name(x)), x));
        nets = shared;
    } else {
        for &(a, b) in &hops {
            let other = nets_of(b);
            let shared: Vec<u32> = nets_of(a).into_iter().filter(|x| other.contains(x)).collect();
            // a net carries the current once; a switching or supply net rather than the ground that most parts share
            let mut free: Vec<u32> = shared.iter().copied().filter(|x| !nets.contains(x)).collect();
            if free.iter().any(|&x| !is_ground_name(board.net_name(x))) {
                free.retain(|&x| !is_ground_name(board.net_name(x)));
            }
            if free.len() != 1 {
                let names: Vec<String> = shared.iter().map(|&x| name(x)).collect();
                return Err(format!(
                    "--loop {text}: {} and {} share {}; exactly one net has to carry the current between them. Name the current path with --port PLUS,MINUS",
                    parts[a],
                    parts[b],
                    if names.is_empty() { "no net".to_string() } else { list(&names) }
                ));
            }
            nets.push(free[0]);
        }
    }
    let mut ports = Vec::new();
    let mut said = Vec::new();
    for (&(a, b), &net) in hops.iter().zip(&nets) {
        let on = |k: usize| {
            let v: Vec<usize> = pads[k].iter().copied().filter(|&i| board.pads[i].net == net).collect();
            // (a number that several pads have cannot be a port)
            let single: Vec<usize> = v
                .iter()
                .copied()
                .filter(|&i| pads[k].iter().filter(|&&j| board.pads[j].number == board.pads[i].number).count() == 1)
                .collect();
            if single.is_empty() {
                return Err(format!(
                    "--loop {text}: on {} {} has only pads of one number in several places, which cannot be a port; name the current path with --port PLUS,MINUS, over the neighbouring part",
                    name(net),
                    parts[k]
                ));
            }
            Ok(single)
        };
        let (from, to) = (on(a)?, on(b)?);
        // the pads nearest to each other
        let d = |i: usize, j: usize| len(sub(board.pads[i].at, board.pads[j].at));
        let (i, j) = from
            .iter()
            .flat_map(|&i| to.iter().map(move |&j| (i, j)))
            .min_by(|x, y| d(x.0, x.1).total_cmp(&d(y.0, y.1)))
            .ok_or("--loop: no pad")?;
        let port = format!("{},{}", pad_name(board, i), pad_name(board, j));
        let mut v = json!({"port": port, "net": name(net)});
        let others: Vec<String> = from
            .iter()
            .filter(|&&x| x != i)
            .chain(to.iter().filter(|&&x| x != j))
            .map(|&x| pad_name(board, x))
            .collect();
        if !others.is_empty() {
            v["other_pads_on_the_net"] = json!(others);
        }
        ports.push(port);
        said.push(v);
    }
    Ok((ports, said))
}

/// The net called `text`: its full name, or the last part of a hierarchical one when only one net has it.
fn net_called(board: &Board, text: &str) -> Result<u32, String> {
    if let Some(i) = board.nets.iter().position(|n| n == text && !n.is_empty()) {
        return Ok(i as u32);
    }
    let v: Vec<usize> = (0..board.nets.len()).filter(|&i| board.nets[i].rsplit('/').next() == Some(text)).collect();
    match v[..] {
        [i] if !text.is_empty() => Ok(i as u32),
        [] => Err(format!("--net: the board has no net '{text}'")),
        _ => Err(format!(
            "--net '{text}' fits several nets: {}",
            list(&v.iter().map(|&i| board.nets[i].clone()).collect::<Vec<_>>())
        )),
    }
}

/// Fill in what the options leave to kisi: the pads of `--loop` and `--net`, and the window. The result has
/// `bounds`, `ports`, `pads` and `stage`, and says in `window` how they were found. Unchanged with nothing to fill in.
pub fn resolve(board: &Board, args: &Args, format: Option<&str>) -> Result<Args, String> {
    let mut q = args.clone();
    q.resolve_only = false;
    if !args.needs_window() {
        return Ok(q);
    }
    q.stage = Some(args.stage());
    let mut said = json!({});
    if let Some(parts) = q.current_loop.clone() {
        let (ports, chosen) = loop_ports(board, &parts)?;
        said["loop"] = json!({"parts": parts, "ports": chosen});
        q.ports = ports;
    }
    // the electrodes with the box of their whole copper
    let mut node = BBox::empty();
    let mut cut = Vec::new();
    let mut margins: Vec<f64> = Vec::new();
    let mut add_node = |net: u32, items: &[&Item], pad: &BBox| {
        let mut copper = *pad;
        items.iter().for_each(|x| join(&mut copper, &x.bbox));
        let margin = node_margin(board, net, items);
        if side(&copper) + 2.0 * margin > MAX_SIDE_MM {
            cut.push(board.net_name(net).to_string());
            join(&mut node, &grown(pad, PLANE_MARGIN_MM));
        } else {
            join(&mut node, &grown(&copper, margin));
            margins.push(margin);
        }
    };
    let auto = q.bounds.is_none();
    let mut from_nets = Vec::new();
    for text in std::mem::take(&mut q.nets) {
        let net = net_called(board, &text)?;
        let items = net_items(board, net);
        let piece = pieces(&items);
        let mut chosen = Vec::new();
        for k in 0..piece.iter().max().map_or(0, |m| m + 1) {
            let of: Vec<usize> = (0..items.len()).filter(|&i| piece[i] == k).collect();
            // (a piece without a pad is no terminal of anything)
            let Some(pad) = of.iter().filter_map(|&i| items[i].pad).find(|&i| conducts(board, i)) else { continue };
            let name = pad_name(board, pad);
            if !q.pads.contains(&name) {
                q.pads.push(name.clone());
            }
            add_node(net, &of.iter().map(|&i| &items[i]).collect::<Vec<_>>(), &pad_box(board, pad));
            chosen.push(name);
        }
        if chosen.is_empty() {
            return Err(format!("--net {text}: no pad on this net"));
        }
        from_nets.push(json!({"net": board.net_name(net), "electrodes": chosen}));
    }
    if auto {
        for name in &args.pads {
            for pad in pads_called(board, name)? {
                let net = board.pads[pad].net;
                let items = net_items(board, net);
                let piece = pieces(&items);
                let own = items.iter().position(|x| x.pad == Some(pad)).map(|i| piece[i]);
                let of: Vec<&Item> = (0..items.len()).filter(|&i| Some(piece[i]) == own).map(|i| &items[i]).collect();
                add_node(net, &of, &pad_box(board, pad));
            }
        }
    }
    if !from_nets.is_empty() {
        said["nets"] = json!(from_nets);
        if q.reference_pad.is_none() {
            // the ground as reference, at the pad nearest to the node
            let c = node.is_valid().then(|| [0, 1].map(|k| 0.5 * (node.min[k] + node.max[k])));
            let taken: Vec<u32> =
                q.pads.iter().filter_map(|n| Some(board.pads[*pads_called(board, n).ok()?.first()?].net)).collect();
            let near = (0..board.pads.len())
                .filter(|&i| conducts(board, i) && is_ground_name(board.net_name(board.pads[i].net)))
                .filter(|&i| !taken.contains(&board.pads[i].net))
                .min_by(|&a, &b| {
                    let d = |i: usize| c.map_or(0.0, |c: P| len(sub(board.pads[i].at, c)));
                    d(a).total_cmp(&d(b))
                });
            if let Some(i) = near {
                let name = pad_name(board, i);
                said["reference"] =
                    json!({"pad": name, "net": board.net_name(board.pads[i].net), "chosen": "the nearest ground pad"});
                q.reference_pad = Some(name);
            }
        }
    }
    if auto && node.is_valid() && side(&node) > MAX_SIDE_MM {
        return Err(format!(
            "a window around all electrodes would be {:.0} mm wide (at most {MAX_SIDE_MM} mm): the parts of the net are too far apart or it is a plane; name pads near each other with --pad, or a window with --bounds",
            side(&node)
        ));
    }
    if let (true, Some(name)) = (auto && node.is_valid(), &q.reference_pad) {
        // the reference's pad, and the nearest via of its net that takes it to the plane
        for pad in pads_called(board, name)? {
            join(&mut node, &grown(&pad_box(board, pad), 0.5));
            let (at, net) = (board.pads[pad].at, board.pads[pad].net);
            let via = board
                .vias
                .iter()
                .filter(|v| v.net == net)
                .min_by(|a, b| len(sub(a.at, at)).total_cmp(&len(sub(b.at, at))));
            if let Some(v) = via.filter(|v| len(sub(v.at, at)) < 3.0) {
                join(&mut node, &grown(&BBox::of(&[v.at]), 0.5 * v.size + 0.3));
            }
        }
    }
    if !auto {
        said["bounds"] = json!("given");
    } else if q.ports.is_empty() {
        if !node.is_valid() {
            return Err(NEEDS.into());
        }
        q.bounds = Some(on_board(board, &node)?);
        said["bounds"] = json!("automatic");
        said["rule"] = json!(format!(
            "the whole copper of the electrodes and around it twice its distance to the nearest plane ({} to {} mm)",
            NODE_MARGIN_MM[0], NODE_MARGIN_MM[1]
        ));
        said["margin_mm"] =
            json!(margins.iter().copied().fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))));
        if matches!(q.stage(), Stage::Es | Stage::Export) && q.eqs_at_hz.is_none() && q.cell_mm.is_none() {
            let across = if q.accuracy() == Accuracy::Fast { CELLS_ACROSS[2] } else { CELLS_ACROSS[0] };
            if let Some(cells) = align_raster(board, &mut q, across)? {
                said["cells_across_narrowest"] = json!(cells);
                if q.refine_xy.is_none() {
                    // kept while `coarser` has a next step, instead of a level less
                    q.refine_xy = Some(q.settings(1.0, false, true).refine);
                    said["raster"] = json!("chosen");
                }
            }
        }
    } else {
        grow(board, &mut q, &node, &mut said)?;
    }
    // the other copper as it is connected on the board, not floating
    let own_solver = q.electric_solver.is_none_or(|s| s == ElectricBackend::FiniteVolume)
        && !matches!(format, Some("fastercap" | "fastercap-layered"));
    if own_solver
        && q.other_nets.is_none()
        && !(q.pads.is_empty() && q.reference_pad.is_none())
        && matches!(q.stage(), Stage::Es | Stage::Eqs | Stage::Export)
    {
        q.other_nets = Some(OtherNets::Connected);
    }
    if !cut.is_empty() {
        cut.dedup();
        said["cut_electrodes"] = json!(cut);
    }
    q.window = Some(said);
    Ok(q)
}

/// The raster of a capacitance: its lines on the electrodes' longest edges, and a whole number of the finest cells
/// across their narrowest track or pad. A rounded edge moves the capacitance of a narrow track by several percent,
/// differently for every window.
/// Returns the cells across it.
fn align_raster(board: &Board, q: &mut Args, across: u32) -> Result<Option<u32>, String> {
    let Some(bounds) = q.bounds else { return Ok(None) };
    let mut b = <[f64; 4]>::from(bounds);
    let extent = (b[2] - b[0]).max(b[3] - b[1]);
    let s = q.settings(extent, false, true);
    let mut narrowest = f64::INFINITY;
    // per axis the edge with the most copper along it: (length, position)
    let mut edge = [(0.0, 0.0); 2];
    for name in &q.pads {
        for pad in pads_called(board, name)? {
            let items = net_items(board, board.pads[pad].net);
            let piece = pieces(&items);
            let own = items.iter().position(|x| x.pad == Some(pad)).map(|i| piece[i]);
            for (_, x) in items.iter().enumerate().filter(|&(i, _)| Some(piece[i]) == own) {
                let size = [0, 1].map(|k| x.bbox.max[k] - x.bbox.min[k]);
                let in_window = (0..2).all(|k| x.bbox.min[k] >= b[k] && x.bbox.max[k] <= b[k + 2]);
                // tracks and pads along the axes (a zone's outline has no one width)
                let straight = match (&x.outlines[..], x.pad) {
                    ([o], None) => !o.closed && o.pts.len() == 2 && size[0].min(size[1]) <= 2.0 * o.r + 1e-9,
                    (_, Some(i)) => board.pads[i].angle.rem_euclid(90.0) == 0.0,
                    _ => false,
                };
                if !in_window || !straight {
                    continue;
                }
                narrowest = narrowest.min(size[0].min(size[1]));
                for k in 0..2 {
                    if size[1 - k] > edge[k].0 {
                        edge[k] = (size[1 - k], x.bbox.min[k]);
                    }
                }
            }
        }
    }
    if !(narrowest.is_finite() && narrowest > 0.0) {
        return Ok(None);
    }
    let steps = f64::from(1u32 << s.refine);
    let across = (narrowest * steps / s.cell).ceil().max(f64::from(across));
    let finest = narrowest / across;
    q.cell_mm = Some(finest * steps);
    for k in 0..2 {
        if edge[k].0 > 0.0 {
            b[k] = edge[k].1 - ((edge[k].1 - b[k]) / finest - 1e-6).ceil() * finest;
            b[k] = (b[k] * 1e6).round() / 1e6;
        }
    }
    q.bounds = Some(Window::try_from(b)?);
    Ok(Some(across as u32))
}

/// The next coarser raster for a capacitance whose electric grid exceeds its voxel limit; after the last the
/// refinement at copper edges may come down, then the raster is the default one. False: nothing coarser is left.
pub(crate) fn coarser(board: &Board, q: &mut Args) -> Result<bool, String> {
    let Some(mut said) = q.window.take() else { return Ok(false) };
    let reduced = "chosen, with less refinement";
    let left = said["raster"] == "chosen" || said["raster"] == reduced;
    if said["raster"] == reduced {
        q.cell_mm = None;
        said["raster"] = json!("default");
        said["cells_across_narrowest"] = json!(null);
    } else if left {
        let now = said["cells_across_narrowest"].as_u64().unwrap_or(0);
        // (a step that the raster's upper cell size makes no coarser is skipped)
        let mut found = None;
        for across in CELLS_ACROSS.into_iter().filter(|&a| u64::from(a) < now) {
            let mut next = Args { cell_mm: None, ..q.clone() };
            found = align_raster(board, &mut next, across)?.filter(|&a| u64::from(a) < now);
            if found.is_some() {
                *q = next;
                break;
            }
        }
        match found {
            Some(a) => said["cells_across_narrowest"] = json!(a),
            None => {
                q.refine_xy = None;
                said["raster"] = json!(reduced);
            }
        }
    }
    q.window = Some(said);
    Ok(left)
}

pub(crate) const NEEDS: &str =
    "parasitics needs --bounds XMIN,YMIN,XMAX,YMAX (mm), or terminals to choose the window by: --loop, --net, --port or --pad";

/// A window that has been solved: its values, and how much twice its margin changed them.
struct Step {
    margin: f64,
    window: Window,
    values: Vec<f64>,
}

/// The window for the ports of `q`, around `node` too.
fn grow(board: &Board, q: &mut Args, node: &BBox, said: &mut Value) -> Result<(), String> {
    let mut pads = BBox::empty();
    for p in &q.ports {
        let (a, b) = port_pair(p)?;
        for name in [a, b] {
            for i in pads_called(board, name)? {
                join(&mut pads, &pad_box(board, i));
            }
        }
    }
    let whole = q.current_loop.is_some();
    // the same cell in every step: only the window changes
    let cell = ((side(&pads) + 2.0 * FIRST_MARGIN_MM) / 16.0).clamp(0.25, 0.5);
    let probe = Args {
        ports: q.ports.clone(),
        stage: Some(Stage::Ms),
        accuracy: Some(Accuracy::Fast),
        cell_mm: Some(cell),
        plating_um: q.plating_um,
        ..Args::default()
    };
    let mut steps: Vec<Value> = Vec::new();
    let mut last: Option<Step> = None;
    // the change from the chosen window to one with twice its margin; None: nothing larger was solved
    let mut change = None;
    let mut settled = false;
    let mut stopped = None;
    let mut margin = FIRST_MARGIN_MM;
    loop {
        let w = on_board(board, &grown(&pads, margin))?;
        let [x0, y0, x1, y1] = <[f64; 4]>::from(w);
        if last.as_ref().is_some_and(|l| <[f64; 4]>::from(l.window) == [x0, y0, x1, y1]) {
            // the whole board
            (settled, change) = (true, Some(0.0));
            break;
        }
        if margin > FIRST_MARGIN_MM && (x1 - x0).max(y1 - y0) > MAX_SIDE_MM {
            stopped = Some(format!("a larger window would exceed {MAX_SIDE_MM} mm"));
            break;
        }
        let v = match crate::solve(board, &Args { bounds: Some(w), ..probe.clone() }, None, None) {
            Ok(v) => v,
            // the way between a port's pads leaves this window
            Err(e) if last.is_none() && e.contains("no galvanic path") => {
                steps.push(json!({"margin_mm": margin, "bounds_mm": w, "path": "leaves the window"}));
                margin *= 2.0;
                continue;
            }
            Err(e) if last.is_some() => {
                stopped = Some(e);
                break;
            }
            Err(e) => return Err(e),
        };
        let matrix = |key: &str| serde_json::from_value::<Vec<Vec<f64>>>(v[key].clone()).map_err(|e| e.to_string());
        // a loop's R and L as a whole, else every port's own
        let own = |m: Vec<Vec<f64>>| -> Vec<f64> {
            if whole {
                vec![m.iter().flatten().sum()]
            } else {
                (0..m.len()).map(|i| m[i][i]).collect()
            }
        };
        let (r, l) = (own(matrix("r_dc_ohm")?), own(matrix("l_dc_h")?));
        let mut step = json!({"margin_mm": margin, "bounds_mm": w, "r_dc_ohm": r, "l_dc_h": l});
        let now = Step { margin, window: w, values: r.into_iter().chain(l).collect() };
        if let Some(old) = &last {
            let c = now.values.iter().zip(&old.values).map(|(a, b)| ((a - b) / a).abs()).fold(0.0, f64::max);
            let c = (c * 1000.0).round() / 1000.0;
            step["change"] = json!(c);
            if c <= SETTLED {
                steps.push(step);
                (settled, change) = (true, Some(c));
                break; // `last`, the smaller window, is enough
            }
        }
        steps.push(step);
        last = Some(now);
        if v["model"]["cut_nets"].as_array().is_none_or(Vec::is_empty) {
            // all copper of the current's nets is inside
            (settled, change) = (true, Some(0.0));
            break;
        }
        margin *= 2.0;
    }
    let Some(chosen) = last else {
        return Err(format!(
            "no window up to {MAX_SIDE_MM} mm holds the way between the pads of every port; is another part or net in between?"
        ));
    };
    let mut b = <[f64; 4]>::from(chosen.window);
    if node.is_valid() {
        let n = <[f64; 4]>::from(on_board(board, node)?);
        b = union(b, n);
        said["electrodes_mm"] = json!(n);
    }
    q.bounds = Some(Window::try_from(b)?);
    said["bounds"] = json!("automatic");
    said["rule"] = json!(format!(
        "the margin around the ports' pads was doubled until that changed R and L at DC by less than {} %",
        SETTLED * 100.0
    ));
    said["margin_mm"] = json!(chosen.margin);
    said["settled"] = json!(settled);
    said["change_at_twice_the_margin"] = json!(change);
    if let Some(s) = stopped {
        said["stopped"] = json!(s);
    }
    said["steps"] = json!(steps);
    Ok(())
}

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The next smaller window of `grow` for a high-frequency solution whose filaments do not fit its budget, with the
/// distance of its R and L at DC from those of the largest window that was solved. False: there is none.
pub(crate) fn shrink(q: &mut Args, why: &str) -> bool {
    let Some(said) = &mut q.window else { return false };
    let margin = said["margin_mm"].as_f64().unwrap_or(0.0);
    let steps = said["steps"].as_array().cloned().unwrap_or_default();
    let solved: Vec<&Value> = steps.iter().filter(|s| s["r_dc_ohm"].is_array()).collect();
    let Some(next) = solved.iter().rev().find(|s| s["margin_mm"].as_f64().is_some_and(|m| m < margin)) else {
        return false;
    };
    let Ok(mut b) = serde_json::from_value::<[f64; 4]>(next["bounds_mm"].clone()) else { return false };
    if let Ok(n) = serde_json::from_value::<[f64; 4]>(said["electrodes_mm"].clone()) {
        b = union(b, n);
    }
    let Ok(w) = Window::try_from(b) else { return false };
    let values = |s: &Value| -> Vec<f64> {
        ["r_dc_ohm", "l_dc_h"]
            .iter()
            .flat_map(|k| s[*k].as_array().into_iter().flatten().filter_map(Value::as_f64))
            .collect()
    };
    let far = values(solved[solved.len() - 1]);
    let off = values(next).iter().zip(&far).map(|(a, b)| ((a - b) / b).abs()).fold(0.0, f64::max);
    said["margin_mm"] = next["margin_mm"].clone();
    said["settled"] = json!(false);
    said["change_to_the_largest"] = json!((off * 1000.0).round() / 1000.0);
    said["change_at_twice_the_margin"] = json!(null);
    said["stopped"] = json!(why.split(';').next());
    q.bounds = Some(w);
    true
}

/// The sentence for a result whose window cuts copper that matters, when kisi chose the window.
pub(crate) fn cut_warning(said: &Value, names: &str) -> Option<String> {
    if said["bounds"] != "automatic" {
        return None;
    }
    let mut out = Vec::new();
    if let Some(settled) = said["settled"].as_bool() {
        let mut changes = said["steps"].as_array().into_iter().flatten().filter_map(|s| s["change"].as_f64());
        let off = said["change_to_the_largest"].as_f64();
        out.push(match (settled, off.or(changes.next_back())) {
            (_, Some(c)) if off.is_some() => format!(
                "the window cuts the copper of {names}: a larger one is beyond the high-frequency solution's budget. At DC the largest window solved changes R and L by {:.0} % (window.steps); take that as the error of the window",
                100.0 * c
            ),
            (true, c) => format!(
                "the window cuts the copper of {names}, as any window does with planes; twice its margin changes R and L at DC by {:.1} % (window.steps)",
                100.0 * c.unwrap_or(0.0)
            ),
            (false, Some(c)) => format!(
                "the window cuts the copper of {names} and R and L have not settled: the last doubling of its margin still changed them by {:.0} %; expect a larger window to change them further",
                100.0 * c
            ),
            (false, None) => format!(
                "the window cuts the copper of {names} and no larger one could be solved: how much that changes R and L is not known"
            ),
        });
    }
    if let Some(cut) = said["cut_electrodes"].as_array() {
        let cut: Vec<&str> = cut.iter().filter_map(Value::as_str).collect();
        out.push(format!(
            "the copper of {} is larger than a window ({MAX_SIDE_MM} mm): the capacitance is that of the part within {PLANE_MARGIN_MM} mm of its pad, not of the whole net",
            cut.join(", ")
        ));
    }
    (!out.is_empty()).then(|| out.join("; "))
}
