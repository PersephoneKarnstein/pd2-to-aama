//! The DXF-AAMA writer, on synthetic pieces and (env-gated) on the real blouse sample.
use pd2::aama::{self, Units, WriteOptions};
use pd2::geom::Point;
use pd2::piece::Segment;
use pd2::walk::Piece;

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn square(x0: f64, y0: f64, s: f64) -> Piece {
    let c = [p(x0, y0), p(x0 + s, y0), p(x0 + s, y0 + s), p(x0, y0 + s)];
    Piece {
        serial: 0,
        kind: 100,
        boundary: (0..4).map(|i| Segment::Line { start: c[i], end: c[(i + 1) % 4] }).collect(),
        notches: vec![p(x0 + s / 2.0, y0)],
    }
}

/// Count DXF entities of one type.
fn count(text: &str, entity: &str) -> usize {
    text.lines().collect::<Vec<_>>().windows(2).filter(|w| w[0].trim() == "0" && w[1] == entity).count()
}

#[test]
fn writes_one_block_per_piece_with_texts_and_layers() {
    let pieces = vec![square(100.0, 200.0, 50.0), square(-10.0, -10.0, 20.0)];
    let opts = WriteOptions { style: "Test style".into(), piece_names: vec!["Front".into()], ..Default::default() };
    let text = aama::write(&pieces, &opts).unwrap();
    assert!(text.starts_with("999\n"));
    assert!(text.trim_end().ends_with("EOF"));
    assert_eq!(count(&text, "BLOCK"), 2);
    assert_eq!(count(&text, "INSERT"), 2);
    assert_eq!(count(&text, "POLYLINE"), 2);
    assert_eq!(count(&text, "VERTEX"), 8);
    assert!(text.contains("Piece Name: Front\n"));
    assert!(text.contains("Piece Name: Piece 2\n"));
    assert!(text.contains("\nFRONT\n"));
    assert!(text.contains("Style Name: Test style\n"));
    assert!(text.contains("Units: METRIC\n"));
    assert!(text.contains("Curve Tolerance: 0.250\n"));
    // Both notches land on layer 4 and the cut line is closed (flag 70 = 1).
    assert_eq!(count(&text, "POINT"), 8 + 2);
    assert!(text.contains(" 70\n1\n"));
    // The first piece's lower-left corner is the block origin: a vertex at 0,0 and one at 50,50.
    assert!(text.contains(" 10\n0.000\n 20\n0.000\n"));
    assert!(text.contains(" 10\n50.000\n 20\n50.000\n"));
    // Non-ASCII in a text becomes ASCII.
    let opts = WriteOptions { style: "Été — ü".into(), ..Default::default() };
    let text = aama::write(&pieces, &opts).unwrap();
    assert!(text.contains("Style Name: Ete - u\n"));
}

#[test]
fn inches_scale_and_flip_mirror() {
    let pieces = vec![square(0.0, 0.0, 25.4)];
    let text = aama::write(&pieces, &WriteOptions { units: Units::Inches, ..Default::default() }).unwrap();
    assert!(text.contains("Units: ENGLISH\n"));
    assert!(text.contains(" 10\n1.0000\n 20\n1.0000\n"));
    // A notch at the bottom edge (y = 0) moves to the top edge (y = s) when Y is flipped.
    let text = aama::write(&pieces, &WriteOptions { flip_y: true, ..Default::default() }).unwrap();
    let notch = text.find("  8\n4\n").expect("notch layer");
    assert!(text[notch..].starts_with("  8\n4\n 10\n12.700\n 20\n25.400\n"), "{}", &text[notch..notch + 40]);
}

#[test]
fn empty_input_is_an_error() {
    assert!(matches!(aama::write(&[], &WriteOptions::default()), Err(aama::AamaError::NoPieces)));
}

#[test]
fn blouse_sample_converts_to_five_blocks() {
    // Needs the third-party sample: PD2_SAMPLES=<dir> (skips otherwise).
    let Ok(dir) = std::env::var("PD2_SAMPLES") else { return };
    let path = std::path::Path::new(&dir).join("PMGR__ACS-Blouse(GR).pd2");
    if !path.exists() {
        eprintln!("skip: {} not found", path.display());
        return;
    }
    let file = pd2::Pd2File::open(&path).expect("sample parses");
    let pieces = pd2::walk::Walker::new(&file).pieces().expect("walk reaches the pieces");
    assert_eq!(pieces.len(), 5);
    for (i, piece) in pieces.iter().enumerate() {
        let o = aama::outline(i, piece, 0.25).expect("every piece chains into a closed cut line");
        assert!(o.cut.points.len() >= 20, "piece {i}: {} cut points", o.cut.points.len());
        for n in &o.notches {
            let d = aama::distance_to_polyline(*n, &o.cut);
            assert!(d < 1.0, "piece {i}: notch {d:.3} mm off the cut line");
        }
    }
    let text = aama::write(&pieces, &WriteOptions::default()).unwrap();
    assert_eq!(count(&text, "BLOCK"), 5);
    assert_eq!(count(&text, "INSERT"), 5);
}
