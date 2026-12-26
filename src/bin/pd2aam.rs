//! Convert a PatternMagic II / CREACOMPO `.pd2` pattern file to DXF-AAMA (`.aam`).
use pd2::aama::{self, Units, WriteOptions};
use pd2::walk::Walker;
use pd2::Pd2File;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
usage: pd2aam <file.pd2> [options]

  -o, --output <file.aam>   output path (default: the input with an .aam extension)
      --inches              write inches instead of millimetres
      --flip-y              mirror the Y axis (if pieces come out upside down)
      --tolerance <mm>      curve flattening tolerance in millimetres (default 0.25)
      --style <name>        Style Name of the drawing (default: the document name)
      --size <name>         Sample Size text (default: empty)
      --name <text>         a piece name, in piece order; repeat for each piece
      --stdout              write the drawing to standard output instead of a file
  -v, --verbose             print the walk trace and per-piece details
  -h, --help                this text";

fn main() {
    let mut args = std::env::args().skip(1);
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut to_stdout = false;
    let mut verbose = false;
    let mut opts = WriteOptions::default();
    let mut style: Option<String> = None;
    let next = |args: &mut dyn Iterator<Item = String>, flag: &str| -> String {
        args.next().unwrap_or_else(|| {
            eprintln!("error: {flag} needs a value\n{USAGE}");
            std::process::exit(2);
        })
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "-o" | "--output" => output = Some(PathBuf::from(next(&mut args, "--output"))),
            "--inches" => opts.units = Units::Inches,
            "--flip-y" => opts.flip_y = true,
            "--tolerance" => {
                let v = next(&mut args, "--tolerance");
                opts.curve_tolerance_mm = v.parse().unwrap_or_else(|_| {
                    eprintln!("error: --tolerance expects a number of millimetres, got {v:?}");
                    std::process::exit(2);
                });
            }
            "--style" => style = Some(next(&mut args, "--style")),
            "--size" => opts.sample_size = next(&mut args, "--size"),
            "--name" => opts.piece_names.push(next(&mut args, "--name")),
            "--stdout" => to_stdout = true,
            "-v" | "--verbose" => verbose = true,
            s if s.starts_with('-') => {
                eprintln!("error: unknown option {s}\n{USAGE}");
                std::process::exit(2);
            }
            _ if input.is_none() => input = Some(PathBuf::from(a)),
            _ => {
                eprintln!("error: more than one input file\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let Some(input) = input else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };

    let file = Pd2File::open(&input).unwrap_or_else(|e| {
        eprintln!("error: {}: {e}", input.display());
        std::process::exit(1);
    });
    eprintln!(
        "{}: document {:?}, file version {}, dated {}",
        input.display(),
        file.document_name,
        file.version,
        file.date
    );

    let mut walker = Walker::new(&file);
    walker.verbose = verbose;
    let pieces = walker.pieces().unwrap_or_else(|e| {
        let last = walker.trace.last().cloned().unwrap_or_default();
        eprintln!(
            "error: could not reach the pieces: {e}\n  walk stopped at byte {} of {}; last step: {last}\n  \
             (this file version or content uses a document subtree the reader does not map yet)",
            walker.pos(),
            file.payload.len()
        );
        std::process::exit(1);
    });
    if pieces.is_empty() {
        eprintln!("error: the document holds no pattern pieces");
        std::process::exit(1);
    }

    opts.style = style.unwrap_or_else(|| file.document_name.clone());
    if opts.created.is_none() {
        // The file header's date is YYYY/MM/DD; AAMA wants dd-mm-yyyy.
        let parts: Vec<&str> = file.date.split('/').collect();
        if parts.len() == 3 {
            opts.created = Some((format!("{}-{}-{}", parts[2], parts[1], parts[0]), String::new()));
        }
    }

    if verbose {
        for (i, piece) in pieces.iter().enumerate() {
            match aama::outline(i, piece, opts.curve_tolerance_mm) {
                Ok(o) => {
                    let far = o
                        .notches
                        .iter()
                        .map(|n| aama::distance_to_polyline(*n, &o.cut))
                        .fold(0.0f64, f64::max);
                    eprintln!(
                        "  piece {}: {} segments -> cut line {} points, {} internal line(s), {} notch(es){}",
                        i + 1,
                        piece.boundary.len(),
                        o.cut.points.len(),
                        o.internal.len(),
                        o.notches.len(),
                        if o.notches.is_empty() { String::new() } else { format!(", farthest notch {far:.3} mm from the cut line") }
                    );
                }
                Err(e) => eprintln!("  piece {}: {e}", i + 1),
            }
        }
    }

    let text = aama::write(&pieces, &opts).unwrap_or_else(|e| {
        eprintln!("error: {e}");
        std::process::exit(1);
    });

    if to_stdout {
        print!("{text}");
        return;
    }
    let output = output.unwrap_or_else(|| default_output(&input));
    std::fs::write(&output, text.as_bytes()).unwrap_or_else(|e| {
        eprintln!("error: writing {}: {e}", output.display());
        std::process::exit(1);
    });
    eprintln!("wrote {} piece(s) to {}", pieces.len(), output.display());
}

fn default_output(input: &Path) -> PathBuf {
    input.with_extension("aam")
}
