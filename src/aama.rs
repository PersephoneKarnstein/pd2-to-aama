//! Writing decoded pieces as DXF-AAMA (`.aam` / `.dxf`): a release-12 drawing with one block per
//! piece, laid out in a row and inserted once each.
//!
//! Layers follow the apparel-DXF convention: 1 is the cut line (a closed POLYLINE) and carries the
//! piece's system text, 2 and 3 are the turn and curve points on it, 4 holds the notches (POINT),
//! 8 the internal lines, 15 the annotation. Curves and arcs are flattened to polylines within
//! [`WriteOptions::curve_tolerance_mm`]. The Style System Text (style name, dates, author, sample
//! size, units, curve tolerance) is written once in the ENTITIES section. All text is 7-bit ASCII.
//!
//! `.pd2` coordinates are millimetres. Whether their Y axis points up (as DXF's does) or down is
//! not established; [`WriteOptions::flip_y`] mirrors the drawing when a file comes out upside down.

use crate::geom::Point;
use crate::piece::Segment;
use crate::walk::Piece;
use std::fmt::Write as _;

/// Layer numbers of the AAMA apparel-DXF convention.
pub mod layer {
    pub const BOUNDARY: u32 = 1;
    pub const TURN_POINTS: u32 = 2;
    pub const CURVE_POINTS: u32 = 3;
    pub const NOTCHES: u32 = 4;
    pub const INTERNAL: u32 = 8;
    pub const ANNOTATION: u32 = 15;
}

/// The unit the file is written in. Pieces are always millimetres in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Units {
    #[default]
    Millimetres,
    Inches,
}

impl Units {
    /// The `Units:` word of the Style System Text.
    pub fn word(self) -> &'static str {
        match self {
            Units::Millimetres => "METRIC",
            Units::Inches => "ENGLISH",
        }
    }
    fn per_mm(self) -> f64 {
        match self {
            Units::Millimetres => 1.0,
            Units::Inches => 1.0 / 25.4,
        }
    }
    fn decimals(self) -> usize {
        match self {
            Units::Millimetres => 3,
            Units::Inches => 4,
        }
    }
    /// `$INSUNITS` for general CAD viewers (4 = millimetres, 1 = inches).
    fn insunits(self) -> i32 {
        match self {
            Units::Millimetres => 4,
            Units::Inches => 1,
        }
    }
}

/// Drawing-wide settings.
#[derive(Debug, Clone)]
pub struct WriteOptions {
    pub units: Units,
    /// `Style Name:` of the Style System Text.
    pub style: String,
    /// `Author:` — `<vendor>;<application>;<release>` by convention.
    pub author: String,
    /// `Sample Size:` — the size the pieces are drawn in.
    pub sample_size: String,
    /// Creation date (`dd-mm-yyyy`) and time (`hh:mm`); `None` leaves them empty.
    pub created: Option<(String, String)>,
    /// How far a flattened curve's points may be from the curve, in millimetres.
    pub curve_tolerance_mm: f64,
    /// Mirror the Y axis (for files whose model Y points down).
    pub flip_y: bool,
    /// Space between pieces laid out in a row, in millimetres.
    pub gap_mm: f64,
    /// Names for the pieces, in order; missing names become `Piece n`.
    pub piece_names: Vec<String>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            units: Units::Millimetres,
            style: String::new(),
            author: format!("pd2;pd2aam;{}", env!("CARGO_PKG_VERSION")),
            sample_size: String::new(),
            created: None,
            curve_tolerance_mm: 0.25,
            flip_y: false,
            gap_mm: 20.0,
            piece_names: Vec::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AamaError {
    #[error("there are no pieces to write")]
    NoPieces,
    #[error("piece {0}: its segments do not chain into a closed boundary")]
    OpenBoundary(usize),
    #[error("piece {0}: non-finite coordinate")]
    NonFinite(usize),
}

/// Distance under which two segment ends count as the same point, in millimetres. Coordinates
/// are stored with five decimals, so this is generous without merging real vertices.
pub const JOIN_EPS_MM: f64 = 0.01;

/// A flattened line: its points and, per point, whether it is a turn point (a segment junction)
/// rather than a point sampled along a curve.
#[derive(Debug, Clone, PartialEq)]
pub struct Polyline {
    pub points: Vec<Point>,
    pub turns: Vec<bool>,
    pub closed: bool,
}

/// A piece's lines sorted by role: the cut line and whatever else its segments chained into.
#[derive(Debug, Clone)]
pub struct Outline {
    pub cut: Polyline,
    pub internal: Vec<Polyline>,
    pub notches: Vec<Point>,
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// Flatten one segment to points, both ends included, within `tol` millimetres of the true curve.
pub fn flatten(seg: &Segment, tol: f64) -> Vec<Point> {
    let tol = tol.max(1e-4);
    match seg {
        Segment::Line { start, end } => vec![*start, *end],
        Segment::Curve { start, start_ctrl, end_ctrl, end } => {
            let mut out = vec![*start];
            bezier_flatten([*start, *start_ctrl, *end_ctrl, *end], tol, 0, &mut out);
            out
        }
        Segment::Arc { center, radius, start_deg, sweep_deg, clockwise } => {
            // The arc graphic stores a signed sweep and a direction flag; with no sample holding
            // an arc, the direction convention is taken as: the sweep's magnitude is traversed
            // clockwise (decreasing angle) when the flag says so, else counter-clockwise.
            let r = radius.abs();
            let sweep = if *clockwise { -sweep_deg.abs() } else { sweep_deg.abs() }.to_radians();
            let start = start_deg.to_radians();
            let step = if r <= tol { std::f64::consts::PI } else { 2.0 * (1.0 - tol / r).acos() };
            let n = ((sweep.abs() / step).ceil() as usize).max(1);
            (0..=n)
                .map(|i| {
                    let a = start + sweep * (i as f64 / n as f64);
                    Point { x: center.x + r * a.cos(), y: center.y + r * a.sin() }
                })
                .collect()
        }
    }
}

/// Recursive de Casteljau subdivision until the control polygon is flat within `tol`.
fn bezier_flatten(c: [Point; 4], tol: f64, depth: u32, out: &mut Vec<Point>) {
    let [p0, p1, p2, p3] = c;
    let chord = dist(p0, p3);
    let flat = if chord < 1e-9 {
        dist(p1, p0).max(dist(p2, p0)) <= tol
    } else {
        // Distance of the control points from the chord line.
        let (dx, dy) = (p3.x - p0.x, p3.y - p0.y);
        let d = |p: Point| ((p.x - p0.x) * dy - (p.y - p0.y) * dx).abs() / chord;
        d(p1) <= tol && d(p2) <= tol
    };
    if flat || depth >= 16 {
        out.push(p3);
        return;
    }
    let mid = |a: Point, b: Point| Point { x: (a.x + b.x) * 0.5, y: (a.y + b.y) * 0.5 };
    let p01 = mid(p0, p1);
    let p12 = mid(p1, p2);
    let p23 = mid(p2, p3);
    let p012 = mid(p01, p12);
    let p123 = mid(p12, p23);
    let m = mid(p012, p123);
    bezier_flatten([p0, p01, p012, m], tol, depth + 1, out);
    bezier_flatten([m, p123, p23, p3], tol, depth + 1, out);
}

/// Chain segments end to end into polylines. Segments may come in any order and either
/// direction; a chain that returns to its start is closed. Junctions are turn points, sampled
/// curve points are not.
pub fn chain(segments: &[Segment], tol: f64, eps: f64) -> Vec<Polyline> {
    let parts: Vec<Vec<Point>> = segments.iter().map(|s| flatten(s, tol)).collect();
    let mut used = vec![false; parts.len()];
    let mut out = Vec::new();
    let flags = |pts: &[Point]| -> Vec<bool> {
        let n = pts.len();
        (0..n).map(|i| i == 0 || i + 1 == n).collect()
    };
    for i in 0..parts.len() {
        if used[i] || parts[i].is_empty() {
            continue;
        }
        used[i] = true;
        let mut pts = parts[i].clone();
        let mut turns = flags(&pts);
        loop {
            let tail = *pts.last().unwrap();
            let head = pts[0];
            // Extend at the tail: a part starting (or, reversed, ending) at the tail.
            let at_tail = (0..parts.len()).find_map(|j| {
                if used[j] || parts[j].is_empty() {
                    return None;
                }
                if dist(parts[j][0], tail) <= eps {
                    Some((j, false))
                } else if dist(*parts[j].last().unwrap(), tail) <= eps {
                    Some((j, true))
                } else {
                    None
                }
            });
            if let Some((j, rev)) = at_tail {
                used[j] = true;
                let mut p = parts[j].clone();
                if rev {
                    p.reverse();
                }
                let f = flags(&p);
                pts.extend_from_slice(&p[1..]);
                turns.extend_from_slice(&f[1..]);
                continue;
            }
            // Extend at the head.
            let at_head = (0..parts.len()).find_map(|j| {
                if used[j] || parts[j].is_empty() {
                    return None;
                }
                if dist(*parts[j].last().unwrap(), head) <= eps {
                    Some((j, false))
                } else if dist(parts[j][0], head) <= eps {
                    Some((j, true))
                } else {
                    None
                }
            });
            if let Some((j, rev)) = at_head {
                used[j] = true;
                let mut p = parts[j].clone();
                if rev {
                    p.reverse();
                }
                let f = flags(&p);
                let n = p.len() - 1;
                pts.splice(0..0, p[..n].iter().copied());
                turns.splice(0..0, f[..n].iter().copied());
                continue;
            }
            break;
        }
        let closed = pts.len() >= 3 && dist(pts[0], *pts.last().unwrap()) <= eps;
        if closed {
            pts.pop();
            turns.pop();
            turns[0] = true;
        }
        // Drop consecutive duplicates left by zero-length segments.
        let mut dedup_pts: Vec<Point> = Vec::with_capacity(pts.len());
        let mut dedup_turns = Vec::with_capacity(pts.len());
        for (p, t) in pts.into_iter().zip(turns) {
            match dedup_pts.last() {
                Some(q) if dist(*q, p) <= eps => {
                    if t {
                        *dedup_turns.last_mut().unwrap() = true;
                    }
                }
                _ => {
                    dedup_pts.push(p);
                    dedup_turns.push(t);
                }
            }
        }
        out.push(Polyline { points: dedup_pts, turns: dedup_turns, closed });
    }
    out
}

/// Twice the signed area of a closed polyline (shoelace).
fn area2(points: &[Point]) -> f64 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let a = points[i];
            let b = points[(i + 1) % n];
            a.x * b.y - b.x * a.y
        })
        .sum()
}

/// Sort a piece's chained lines: the largest closed ring is the cut line; everything else is an
/// internal line.
pub fn outline(index: usize, piece: &Piece, tol: f64) -> Result<Outline, AamaError> {
    let finite = |p: &Point| p.x.is_finite() && p.y.is_finite();
    for s in &piece.boundary {
        let ok = match s {
            Segment::Line { start, end } => finite(start) && finite(end),
            Segment::Curve { start, start_ctrl, end_ctrl, end } => {
                finite(start) && finite(start_ctrl) && finite(end_ctrl) && finite(end)
            }
            Segment::Arc { center, radius, start_deg, sweep_deg, .. } => {
                finite(center) && radius.is_finite() && start_deg.is_finite() && sweep_deg.is_finite()
            }
        };
        if !ok {
            return Err(AamaError::NonFinite(index));
        }
    }
    let mut lines = chain(&piece.boundary, tol, JOIN_EPS_MM);
    let best = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.closed && l.points.len() >= 3)
        .max_by(|a, b| {
            area2(&a.1.points)
                .abs()
                .partial_cmp(&area2(&b.1.points).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .ok_or(AamaError::OpenBoundary(index))?;
    let cut = lines.remove(best);
    Ok(Outline { cut, internal: lines, notches: piece.notches.iter().copied().filter(finite).collect() })
}

/// Distance from a point to a closed or open polyline.
pub fn distance_to_polyline(p: Point, line: &Polyline) -> f64 {
    let pts = &line.points;
    let n = pts.len();
    if n == 0 {
        return f64::INFINITY;
    }
    let segs = if line.closed { n } else { n - 1 };
    let mut best = dist(p, pts[0]);
    for i in 0..segs {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 0.0 { 0.0 } else { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0) };
        let q = Point { x: a.x + t * dx, y: a.y + t * dy };
        best = best.min(dist(p, q));
    }
    best
}

/// 7-bit ASCII: accented Latin letters lose their accent, anything else unprintable becomes `?`.
pub fn ascii(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            'ç' => 'c',
            'Ç' => 'C',
            '–' | '—' => '-',
            c if c.is_ascii() && !c.is_ascii_control() => c,
            _ => '?',
        })
        .collect()
}

/// A block name: upper-case letters, digits, `-` and `_`, at most 31 characters, unique.
pub fn block_name(name: &str, taken: &[String]) -> String {
    let mut base: String = ascii(name)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_uppercase() } else { '_' })
        .collect();
    if base.trim_matches('_').is_empty() {
        base = "PIECE".into();
    }
    base.truncate(27);
    let mut out = base.clone();
    let mut serial = 2;
    while taken.contains(&out) {
        out = format!("{base}_{serial}");
        serial += 1;
    }
    out
}

struct Out {
    text: String,
    per_mm: f64,
    decimals: usize,
}

impl Out {
    fn pair(&mut self, code: i32, value: impl std::fmt::Display) {
        writeln!(self.text, "{code:>3}\n{value}").unwrap();
    }
    fn number(&mut self, code: i32, mm: f64) {
        let v = mm * self.per_mm;
        let mut s = format!("{v:.*}", self.decimals);
        if s.starts_with('-') && s[1..].bytes().all(|b| b == b'0' || b == b'.') {
            s.remove(0);
        }
        self.pair(code, s);
    }
    fn xy(&mut self, code: i32, p: Point) {
        self.number(code, p.x);
        self.number(code + 10, p.y);
        self.number(code + 20, 0.0);
    }
    fn polyline(&mut self, layer: u32, line: &Polyline) {
        self.pair(0, "POLYLINE");
        self.pair(8, layer);
        self.pair(66, 1);
        self.xy(10, Point { x: 0.0, y: 0.0 });
        self.pair(70, i32::from(line.closed));
        for p in &line.points {
            self.pair(0, "VERTEX");
            self.pair(8, layer);
            self.xy(10, *p);
        }
        self.pair(0, "SEQEND");
        self.pair(8, layer);
        for (p, turn) in line.points.iter().zip(&line.turns) {
            self.point(if *turn { layer::TURN_POINTS } else { layer::CURVE_POINTS }, *p);
        }
    }
    fn point(&mut self, layer: u32, p: Point) {
        self.pair(0, "POINT");
        self.pair(8, layer);
        self.xy(10, p);
    }
    fn label(&mut self, layer: u32, at: Point, height_mm: f64, text: &str) {
        self.pair(0, "TEXT");
        self.pair(8, layer);
        self.xy(10, at);
        self.number(40, height_mm);
        let text: String = ascii(text).chars().take(250).collect();
        self.pair(1, text);
    }
}

/// Text height, millimetres.
const TEXT_MM: f64 = 5.0;

fn bounds<'a>(points: impl Iterator<Item = &'a Point>) -> (Point, Point) {
    points.fold(
        (Point { x: f64::INFINITY, y: f64::INFINITY }, Point { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY }),
        |(lo, hi), p| {
            (
                Point { x: lo.x.min(p.x), y: lo.y.min(p.y) },
                Point { x: hi.x.max(p.x), y: hi.y.max(p.y) },
            )
        },
    )
}

/// Write the pieces as a DXF-AAMA drawing. Each piece becomes a block whose cut line starts at
/// the block origin; the inserts lay them out in a row, with the Style System Text beneath.
pub fn write(pieces: &[Piece], options: &WriteOptions) -> Result<String, AamaError> {
    if pieces.is_empty() {
        return Err(AamaError::NoPieces);
    }
    let flip = |p: Point| if options.flip_y { Point { x: p.x, y: -p.y } } else { p };
    let mut outlines = Vec::with_capacity(pieces.len());
    for (i, piece) in pieces.iter().enumerate() {
        let mut o = outline(i, piece, options.curve_tolerance_mm)?;
        let map = |l: &mut Polyline| l.points.iter_mut().for_each(|p| *p = flip(*p));
        map(&mut o.cut);
        o.internal.iter_mut().for_each(map);
        o.notches.iter_mut().for_each(|p| *p = flip(*p));
        outlines.push(o);
    }

    // Place each piece with its cut line's lower-left corner at the block origin, in a row.
    let mut placed = Vec::with_capacity(outlines.len());
    let mut x = 0.0;
    let mut extent_hi = Point { x: 0.0, y: 0.0 };
    for o in &outlines {
        let (lo, hi) = bounds(o.cut.points.iter());
        placed.push((lo, Point { x, y: 0.0 }));
        extent_hi = Point { x: extent_hi.x.max(x + hi.x - lo.x), y: extent_hi.y.max(hi.y - lo.y) };
        x += hi.x - lo.x + options.gap_mm;
    }

    let mut style_text = vec![
        format!("Style Name: {}", options.style),
        format!("Creation Date: {}", options.created.as_ref().map_or("", |c| c.0.as_str())),
        format!("Creation Time: {}", options.created.as_ref().map_or("", |c| c.1.as_str())),
        format!("Author: {}", options.author),
        format!("Sample Size: {}", options.sample_size),
        "Grade Rule Table:".to_string(),
        format!("Units: {}", options.units.word()),
    ];
    let tol = options.curve_tolerance_mm * options.units.per_mm();
    style_text.push(format!("Curve Tolerance: {tol:.*}", options.units.decimals()));
    let extent_lo = Point { x: 0.0, y: -(style_text.len() as f64 + 1.0) * TEXT_MM * 1.6 };

    let mut out = Out { text: String::new(), per_mm: options.units.per_mm(), decimals: options.units.decimals() };
    out.pair(999, "pd2aam apparel pattern export (DXF-AAMA)");
    out.pair(0, "SECTION");
    out.pair(2, "HEADER");
    out.pair(9, "$ACADVER");
    out.pair(1, "AC1009");
    out.pair(9, "$INSBASE");
    out.xy(10, Point { x: 0.0, y: 0.0 });
    out.pair(9, "$EXTMIN");
    out.xy(10, extent_lo);
    out.pair(9, "$EXTMAX");
    out.xy(10, extent_hi);
    out.pair(9, "$MEASUREMENT");
    out.pair(70, i32::from(options.units == Units::Millimetres));
    out.pair(9, "$INSUNITS");
    out.pair(70, options.units.insunits());
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "TABLES");
    out.pair(0, "TABLE");
    out.pair(2, "LTYPE");
    out.pair(70, 1);
    out.pair(0, "LTYPE");
    out.pair(2, "CONTINUOUS");
    out.pair(70, 0);
    out.pair(3, "Solid line");
    out.pair(72, 65);
    out.pair(73, 0);
    out.pair(40, "0.0");
    out.pair(0, "ENDTAB");
    let mut layers = vec![layer::BOUNDARY, layer::TURN_POINTS, layer::CURVE_POINTS, layer::ANNOTATION];
    if outlines.iter().any(|o| !o.notches.is_empty()) {
        layers.push(layer::NOTCHES);
    }
    if outlines.iter().any(|o| !o.internal.is_empty()) {
        layers.push(layer::INTERNAL);
    }
    layers.sort_unstable();
    out.pair(0, "TABLE");
    out.pair(2, "LAYER");
    out.pair(70, layers.len() + 1);
    for name in std::iter::once("0".to_string()).chain(layers.iter().map(u32::to_string)) {
        out.pair(0, "LAYER");
        out.pair(2, name);
        out.pair(70, 0);
        out.pair(62, 7);
        out.pair(6, "CONTINUOUS");
    }
    out.pair(0, "ENDTAB");
    out.pair(0, "TABLE");
    out.pair(2, "STYLE");
    out.pair(70, 1);
    out.pair(0, "STYLE");
    out.pair(2, "STANDARD");
    out.pair(70, 0);
    out.pair(40, "0.0");
    out.pair(41, "1.0");
    out.pair(50, "0.0");
    out.pair(71, 0);
    out.number(42, TEXT_MM);
    out.pair(3, "txt");
    out.pair(4, "");
    out.pair(0, "ENDTAB");
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "BLOCKS");
    let mut names: Vec<String> = Vec::with_capacity(outlines.len());
    for (i, (o, (lo, _))) in outlines.iter().zip(&placed).enumerate() {
        let piece_name = options
            .piece_names
            .get(i)
            .filter(|n| !n.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("Piece {}", i + 1));
        let name = block_name(&piece_name, &names);
        names.push(name.clone());
        let shift = |p: Point| Point { x: p.x - lo.x, y: p.y - lo.y };
        let moved = |l: &Polyline| Polyline {
            points: l.points.iter().map(|p| shift(*p)).collect(),
            turns: l.turns.clone(),
            closed: l.closed,
        };
        out.pair(0, "BLOCK");
        out.pair(8, 0);
        out.pair(2, &name);
        out.pair(70, 0);
        out.xy(10, Point { x: 0.0, y: 0.0 });
        out.pair(3, &name);
        out.polyline(layer::BOUNDARY, &moved(&o.cut));
        for l in &o.internal {
            if l.points.len() >= 2 {
                out.polyline(layer::INTERNAL, &moved(l));
            }
        }
        for n in &o.notches {
            out.point(layer::NOTCHES, shift(*n));
        }
        let (a, b) = bounds(o.cut.points.iter().map(|p| shift(*p)).collect::<Vec<_>>().iter());
        let mut at = Point { x: a.x + (b.x - a.x) * 0.25, y: (a.y + b.y) * 0.5 + TEXT_MM * 2.0 };
        for text in [format!("Piece Name: {piece_name}"), "Quantity: 1".to_string()] {
            out.label(layer::BOUNDARY, at, TEXT_MM, &text);
            at.y -= TEXT_MM * 1.6;
        }
        out.pair(0, "ENDBLK");
        out.pair(8, 0);
    }
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "ENTITIES");
    let mut at = Point { x: 0.0, y: -TEXT_MM * 1.6 };
    for text in style_text {
        out.label(layer::BOUNDARY, at, TEXT_MM, &text);
        at.y -= TEXT_MM * 1.6;
    }
    for (name, (_, insert)) in names.iter().zip(&placed) {
        out.pair(0, "INSERT");
        out.pair(8, layer::BOUNDARY);
        out.pair(2, name);
        out.xy(10, *insert);
    }
    out.pair(0, "ENDSEC");
    out.pair(0, "EOF");
    Ok(out.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }
    fn line(a: Point, b: Point) -> Segment {
        Segment::Line { start: a, end: b }
    }

    #[test]
    fn chains_unordered_and_reversed_segments_into_a_closed_ring() {
        // A unit square given out of order, with one edge reversed.
        let segs = vec![
            line(p(0., 0.), p(1., 0.)),
            line(p(0., 1.), p(0., 0.)),
            line(p(1., 1.), p(1., 0.)), // reversed
            line(p(1., 1.), p(0., 1.)),
        ];
        let lines = chain(&segs, 0.25, JOIN_EPS_MM);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].closed);
        assert_eq!(lines[0].points.len(), 4);
        assert!(lines[0].turns.iter().all(|t| *t));
        assert!((area2(&lines[0].points).abs() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn open_chains_stay_open() {
        let segs = vec![line(p(0., 0.), p(1., 0.)), line(p(1., 0.), p(2., 1.))];
        let lines = chain(&segs, 0.25, JOIN_EPS_MM);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].closed);
        assert_eq!(lines[0].points.len(), 3);
    }

    #[test]
    fn curve_flattening_respects_tolerance() {
        let seg = Segment::Curve {
            start: p(0., 0.),
            start_ctrl: p(0., 100.),
            end_ctrl: p(100., 100.),
            end: p(100., 0.),
        };
        let coarse = flatten(&seg, 5.0);
        let fine = flatten(&seg, 0.05);
        assert!(coarse.len() >= 3 && fine.len() > coarse.len());
        assert_eq!(fine[0], p(0., 0.));
        assert_eq!(*fine.last().unwrap(), p(100., 0.));
        // Every sampled point lies on the curve: check the midpoint of the parameter range.
        let on = fine.iter().any(|q| (q.x - 50.0).abs() < 2.0 && (q.y - 75.0).abs() < 2.0);
        assert!(on, "the curve's apex (50,75) is sampled");
    }

    #[test]
    fn arc_flattening_spans_the_sweep() {
        let seg = Segment::Arc { center: p(0., 0.), radius: 10., start_deg: 0., sweep_deg: 90., clockwise: false };
        let pts = flatten(&seg, 0.1);
        assert!((pts[0].x - 10.).abs() < 1e-9 && pts[0].y.abs() < 1e-9);
        let last = pts.last().unwrap();
        assert!(last.x.abs() < 1e-9 && (last.y - 10.).abs() < 1e-9);
        for q in &pts {
            assert!((dist(*q, p(0., 0.)) - 10.).abs() < 1e-9);
        }
    }

    #[test]
    fn largest_ring_is_the_cut_line() {
        let outer: Vec<Segment> = vec![
            line(p(0., 0.), p(10., 0.)),
            line(p(10., 0.), p(10., 10.)),
            line(p(10., 10.), p(0., 10.)),
            line(p(0., 10.), p(0., 0.)),
        ];
        let inner: Vec<Segment> = vec![
            line(p(2., 2.), p(4., 2.)),
            line(p(4., 2.), p(4., 4.)),
            line(p(4., 4.), p(2., 2.)),
        ];
        let open = vec![line(p(5., 5.), p(6., 7.))];
        let piece = Piece {
            serial: 0,
            kind: 100,
            boundary: inner.into_iter().chain(open).chain(outer).collect(),
            notches: vec![p(5., 0.)],
        };
        let o = outline(0, &piece, 0.25).unwrap();
        assert_eq!(o.cut.points.len(), 4);
        assert_eq!(o.internal.len(), 2);
        assert_eq!(o.internal.iter().filter(|l| l.closed).count(), 1);
        assert!(distance_to_polyline(o.notches[0], &o.cut) < 1e-9);
    }

    #[test]
    fn piece_without_a_closed_ring_is_an_error() {
        let piece = Piece { serial: 0, kind: 100, boundary: vec![line(p(0., 0.), p(1., 1.))], notches: vec![] };
        assert!(matches!(outline(3, &piece, 0.25), Err(AamaError::OpenBoundary(3))));
    }

    #[test]
    fn block_names_are_clean_and_unique() {
        let a = block_name("Front bodice", &[]);
        assert_eq!(a, "FRONT_BODICE");
        let b = block_name("Front bodice", &[a.clone()]);
        assert_eq!(b, "FRONT_BODICE_2");
        assert_eq!(block_name("   ", &[]), "PIECE");
    }
}
