//! Write a small synthetic pattern as DXF-AAMA, to check the writer against other readers
//! without a `.pd2` file: `cargo run --example synthetic -- out.aam`.
use pd2::aama::{self, WriteOptions};
use pd2::geom::Point;
use pd2::piece::Segment;
use pd2::walk::Piece;

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "synthetic.aam".into());
    // A 300 x 400 mm panel with one curved (neckline-like) edge, an internal line and a notch.
    let front = Piece {
        serial: 1,
        kind: 100,
        boundary: vec![
            Segment::Line { start: p(0., 0.), end: p(300., 0.) },
            Segment::Line { start: p(300., 0.), end: p(300., 400.) },
            Segment::Curve { start: p(300., 400.), start_ctrl: p(200., 330.), end_ctrl: p(100., 330.), end: p(0., 400.) },
            Segment::Line { start: p(0., 400.), end: p(0., 0.) },
            Segment::Line { start: p(150., 50.), end: p(150., 300.) },
        ],
        notches: vec![p(300., 200.), p(0., 200.)],
    };
    let back = Piece {
        serial: 2,
        kind: 100,
        boundary: vec![
            Segment::Line { start: p(0., 0.), end: p(250., 0.) },
            Segment::Arc { center: p(250., 100.), radius: 100., start_deg: -90., sweep_deg: 90., clockwise: false },
            Segment::Line { start: p(350., 100.), end: p(350., 400.) },
            Segment::Line { start: p(350., 400.), end: p(0., 400.) },
            Segment::Line { start: p(0., 400.), end: p(0., 0.) },
        ],
        notches: vec![p(175., 400.)],
    };
    let opts = WriteOptions {
        style: "Synthetic sample".into(),
        sample_size: "M".into(),
        piece_names: vec!["Front".into(), "Back".into()],
        ..Default::default()
    };
    let text = aama::write(&[front, back], &opts).expect("write");
    std::fs::write(&out, text).expect("write file");
    eprintln!("wrote {out}");
}
