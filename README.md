# pd2 — reader and DXF-AAMA converter for PatternMagic II / CREACOMPO `.pd2` files

A standalone, clean-room Rust crate that reads the native pattern format of CREACOMPO GLOBAL /
PatternMagic II (Toray ACS) and writes the pattern pieces out as **DXF-AAMA** (`.aam`), the
industry interchange format that apparel CAD systems read. It exists so people can get their own
patterns out of `.pd2` files and into other software.

It is written from an independently derived specification of the byte layout (`docs/pd2-format.md`,
`docs/piece-schema.md`), not by copying any code from the original application. See
[Provenance](#provenance).

## Install and use

```
cargo install --path .
pd2aam pattern.pd2                 # writes pattern.aam next to it
pd2aam pattern.pd2 -o out.aam -v   # verbose: walk trace and per-piece details
pd2aam --help
```

Options: `--inches` (write inches; millimetres by default), `--flip-y` (mirror the Y axis),
`--tolerance <mm>` (curve flattening tolerance, default 0.25 mm), `--style <name>`, `--size <name>`,
`--name <text>` (piece names in piece order, repeatable), `--stdout`.

The output is a release-12 DXF with one BLOCK per piece on the usual AAMA layers: 1 cut line
(closed POLYLINE) with the Piece System Text (`Piece Name:`, `Quantity:`), 2 turn points, 3 curve
points, 4 notches (POINT), 8 internal lines, 15 annotation. The Style System Text (`Style Name:`,
`Creation Date:`, `Author:`, `Sample Size:`, `Units: METRIC|ENGLISH`, `Curve Tolerance:`) is in the
ENTITIES section. Curves (cubic Béziers) and arcs are flattened within the tolerance.

Other binaries: `pd2dump` (header + record stream), `pd2pieces` (piece summary), `pd2geom`
(geometry-block scan). As a library: `pd2::Pd2File::open`, `pd2::walk::Walker::pieces`,
`pd2::aama::write`.

## Status

| Layer | State |
|---|---|
| Container header, body codec (RC2-CBC → raw DEFLATE, both key variants) | complete, validated on file versions 1.00 / 5.00 / 8.00 |
| Tagged record stream, top-of-file tables (`model::Summary`) | complete |
| MF geometry and the Line / Curve / Arc boundary blocks | complete, unit-tested |
| Structural piece extractor (`walk.rs`) | reaches every piece on the graded blouse sample (5 pieces, byte-exact walk); the v8 3D-model sample and the v1 sample stop in document subtrees not mapped yet (`docs/piece-schema.md`, "Remaining") |
| DXF-AAMA writer (`aama.rs`) | complete for cut lines, internal lines, notches and texts |

Known limitations of the conversion:

- **Piece names** are not decoded from the document yet; pieces are called `Piece 1`, `Piece 2`, …
  unless given with `--name`. Grain lines, seam lines, grade rules and sizes other than the drawn
  one are not written.
- **Y orientation.** `.pd2` coordinates are millimetres; whether their Y axis points up like DXF's
  is not established. If pieces import upside down, use `--flip-y`.
- **Arcs.** No sample file holds an arc segment, so the arc direction convention is unverified.
- **Notches** are written as points at the decoded notch position, without depth or angle.

Tests: `cargo test`. The regression tests over real sample files are gated on
`PD2_SAMPLES=<directory>` and skip when it is unset. `cargo run --example synthetic -- out.aam`
writes a small synthetic pattern to try other readers on.

## Provenance

The `.pd2` format is proprietary and undocumented. This reader implements the format
specification in `docs/`, which was derived by reverse engineering for interoperability; the Rust
code is an independent implementation of that specification and contains no code from the
original application. The specification documents name the components of the original application
they describe, so that the field orders can be checked; those documents are the record of where the
knowledge came from. Sample pattern files used in the tests are third-party material and are not
part of this repository.

This crate began as `crates/pd2` on a feature branch of
[FashionCraft](https://github.com/opopina/fashioncraft) (pull request 89) and was moved out into
its own repository when that project decided not to take the feature.

## License

MIT, see `LICENSE`.
