// SPDX-License-Identifier: GPL-3.0-or-later
//! Projetista — everyday tools for network designers.
//! Copyright (C) 2026 the Projetista contributors.
//!
//! This program is free software: you can redistribute it and/or modify it
//! under the terms of the GNU General Public License as published by the Free
//! Software Foundation, either version 3 of the License, or (at your option)
//! any later version. It is distributed WITHOUT ANY WARRANTY; see the LICENSE
//! file for details.

mod cad;
mod geo;
mod georef;
mod kml;
mod kmz;
mod locate;
mod mapper;
mod ops;
mod pptx;
mod ui;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use geo::Datum;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "projetista",
    version,
    about = "Everyday tools for network designers. Run without arguments to open the graphical interface."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the graphical interface in the browser (default)
    Ui {
        #[arg(long, default_value_t = 7878)]
        port: u16,
        /// Do not open the browser automatically
        #[arg(long)]
        no_browser: bool,
    },
    /// Convert DWG/DXF to KMZ; layers, blocks and attributes become fields.
    /// The location is detected automatically when possible.
    CadToKmz {
        file: PathBuf,
        /// Project address (street, number, city)
        #[arg(long)]
        address: Option<String>,
        /// Known reference point: "-23.55,-46.63"
        #[arg(long, allow_hyphen_values = true)]
        latlon: Option<String>,
        /// UTM zone of the drawing (1-60), when known
        #[arg(long)]
        zone: Option<u8>,
        /// Northern hemisphere
        #[arg(long)]
        north: bool,
        /// Southern hemisphere (default when --zone is given)
        #[arg(long, conflicts_with = "north")]
        south: bool,
        /// Datum of the drawing (detected from the drawing text when omitted)
        #[arg(long, value_enum)]
        datum: Option<Datum>,
        /// How far (km) the drawing may be from the address and still count as real UTM
        #[arg(long, default_value_t = 30.0)]
        tolerance_km: f64,
        /// Treat the drawing as local coordinates and centre it on the reference
        #[arg(long)]
        local: bool,
        /// Only these layers (comma separated)
        #[arg(long, value_delimiter = ',')]
        layers: Vec<String>,
        /// Leave texts (TEXT/MTEXT) out of the KMZ
        #[arg(long)]
        skip_texts: bool,
        /// Do not search addresses found in the drawing online
        #[arg(long)]
        offline: bool,
        /// Output KMZ (default: next to the input)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Sort and colour KMZ placemarks into folders using a rules file (JSON)
    Map {
        kmz: PathBuf,
        /// Rules file (JSON)
        #[arg(short, long)]
        rules: PathBuf,
        /// Output KMZ (default: <input>_mapped.kmz)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Edit/simplify a KMZ with an edits file (JSON): colours, names, labels, simplification
    EditKmz {
        kmz: PathBuf,
        /// Edits file (JSON)
        #[arg(short, long)]
        edits: PathBuf,
        /// Output KMZ (default: <input>_edited.kmz)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Build presentations from a PowerPoint template with {{placeholders}}
    Slides {
        /// PowerPoint template with {{placeholders}}
        #[arg(short, long)]
        template: PathBuf,
        /// CSV or JSON
        #[arg(short, long)]
        data: PathBuf,
        /// Folder (one file per row) or .pptx file (with --repeat-slide)
        #[arg(short, long, default_value = "presentations")]
        output: PathBuf,
        /// Duplicate template slide N for each row, in a single file
        #[arg(long)]
        repeat_slide: Option<usize>,
        /// File name pattern, e.g. "Proposal_{{client}}.pptx"
        #[arg(long, default_value = "presentation_{{_n}}.pptx")]
        name: String,
    },
    /// Convert a coordinate and show it in SIRGAS 2000, SAD69 and Córrego Alegre
    Coord {
        /// "lat,lon" or "E N zoneS"
        #[arg(allow_hyphen_values = true, num_args = 1..)]
        value: Vec<String>,
        /// Datum of the given coordinate
        #[arg(long, value_enum, default_value_t = Datum::Sirgas2000)]
        datum: Datum,
    },
    /// Address -> latitude/longitude + UTM
    Geocode { address: String },
    /// Quantity takeoff: length per layer, areas and block counts (CSV)
    Takeoff {
        file: PathBuf,
        /// Factor to metres (e.g. 0.001 if the drawing is in millimetres)
        #[arg(long)]
        scale: Option<f64>,
        /// Output CSV (default: printed)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Spreadsheet of points (CSV/JSON) -> KMZ
    CsvToKmz {
        csv: PathBuf,
        /// "lat,lon" or "E,N" (UTM, needs --zone)
        #[arg(long, default_value = "lat,lon")]
        columns: String,
        /// UTM zone, when the columns are E/N
        #[arg(long)]
        zone: Option<u8>,
        #[arg(long)]
        north: bool,
        #[arg(long, value_enum, default_value_t = Datum::Sirgas2000)]
        datum: Datum,
        /// Column used as the point name
        #[arg(long)]
        name: Option<String>,
        /// Column used to group into folders/colours
        #[arg(long)]
        group_by: Option<String>,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

fn main() {
    let cli = Cli::parse();
    let r = match cli.cmd {
        None => ui::start(7878, true),
        Some(c) => run(c),
    };
    if let Err(e) = r {
        eprintln!("error: {}", ui::strip_code(&format!("{e:#}")));
        std::process::exit(1);
    }
}

fn stem(p: &std::path::Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "output".into())
}

fn print_coords(rows: &[ops::CoordRow]) {
    for r in rows {
        println!(
            "{:<15} lat {:>12}  lon {:>12}  UTM {}  EPSG {}",
            r.datum, r.lat, r.lon, r.utm, r.epsg
        );
    }
}

fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Ui { port, no_browser } => ui::start(port, !no_browser)?,
        Cmd::CadToKmz {
            file,
            address,
            latlon,
            zone,
            north,
            south,
            datum,
            tolerance_km,
            local,
            layers,
            skip_texts,
            offline,
            output,
        } => {
            let mut d = cad::open(&file)?;
            ops::filter(&mut d, &layers, skip_texts);
            let input = locate::Input {
                reference: latlon.as_deref().map(georef::parse_latlon).transpose()?,
                address,
                zone,
                south: if north {
                    Some(false)
                } else if south {
                    Some(true)
                } else {
                    None
                },
                datum,
                tolerance_km: Some(tolerance_km),
                force_local: local,
                file_name: file
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
                online: !offline,
                ..Default::default()
            };
            let rep = locate::locate(&d, &input)?;
            for s in &rep.steps {
                eprintln!("{} {}", if s.ok { "✓" } else { "·" }, s.text);
            }
            let Some(t) = rep.transform else {
                let mut msg = String::from(
                    "could not locate the drawing automatically. Give --address, --latlon or --zone.",
                );
                if !rep.candidates.is_empty() {
                    msg += "\nPossible zones:";
                    for c in rep.candidates.iter().take(8) {
                        msg += &format!(
                            "\n  --zone {} {}  → near {:.4}, {:.4}",
                            c.zone,
                            if c.south { "--south" } else { "--north" },
                            c.lat,
                            c.lon
                        );
                    }
                }
                bail!(msg);
            };
            let doc = ops::cad_to_doc(&d, &t, &stem(&file));
            let out = output.unwrap_or_else(|| file.with_extension("kmz"));
            kml::save(&out, &kmz::to_kml(&doc, 8, None), &[])?;
            eprintln!(
                "{} entities → {} (confidence: {})",
                d.entities.len(),
                out.display(),
                rep.confidence
            );
        }
        Cmd::Map {
            kmz: input,
            rules,
            output,
        } => {
            let doc = kmz::parse(&kml::read_text(&input)?, &stem(&input))?;
            let r: mapper::RuleSet = serde_json::from_str(&std::fs::read_to_string(&rules)?)
                .context("invalid rules JSON")?;
            let (out_doc, counts) = mapper::map(&doc, &r)?;
            let out = output
                .unwrap_or_else(|| input.with_file_name(format!("{}_mapped.kmz", stem(&input))));
            kml::save(&out, &kmz::to_kml(&out_doc, 8, None), &[])?;
            for (n, c) in counts {
                println!("{c:>6}  {n}");
            }
            eprintln!(
                "{} placemarks read → {}",
                doc.placemarks.len(),
                out.display()
            );
        }
        Cmd::EditKmz {
            kmz: input,
            edits,
            output,
        } => {
            let doc = kmz::parse(&kml::read_text(&input)?, &stem(&input))?;
            let e: kmz::Edits = serde_json::from_str(&std::fs::read_to_string(&edits)?)
                .context("invalid edits JSON")?;
            let (out_doc, rep) = kmz::apply(&doc, &e);
            let out = output
                .unwrap_or_else(|| input.with_file_name(format!("{}_edited.kmz", stem(&input))));
            let bytes = kmz::to_kmz(&out_doc, e.decimals.unwrap_or(7), e.legend.as_ref())?;
            std::fs::write(&out, &bytes)?;
            eprintln!(
                "{} → {} placemarks, {} → {} vertices, {} → {} bytes → {}",
                rep.placemarks_in,
                rep.placemarks_out,
                rep.vertices_in,
                rep.vertices_out,
                std::fs::metadata(&input)?.len(),
                bytes.len(),
                out.display()
            );
            for (k, n) in rep.dropped {
                eprintln!("warning: {n} {k} element(s) could not be kept");
            }
        }
        Cmd::Slides {
            template,
            data,
            output,
            repeat_slide,
            name,
        } => {
            let rows = pptx::read_rows(&data)?;
            if rows.is_empty() {
                bail!("the data file is empty");
            }
            if let Some(n) = repeat_slide {
                let out = if output.extension().is_some() {
                    output
                } else {
                    output.with_extension("pptx")
                };
                pptx::render_repeated(&template, &rows, n, &out)?;
                eprintln!("{} slides → {}", rows.len(), out.display());
            } else {
                std::fs::create_dir_all(&output)?;
                for (i, r) in rows.iter().enumerate() {
                    let mut r = r.clone();
                    r.insert("_n".into(), (i + 1).to_string());
                    r.insert("total_items".into(), rows.len().to_string());
                    let f = output.join(pptx::file_name(&name, &r, i));
                    pptx::render_one(&template, &r, &f)?;
                    println!("{}", f.display());
                }
            }
        }
        Cmd::Coord {
            mut value,
            mut datum,
        } => {
            // `--datum` typed after the coordinate arrives together with the values
            if let Some(i) = value.iter().position(|v| v == "--datum") {
                let d = value.get(i + 1).context("give the datum after --datum")?;
                datum =
                    <Datum as clap::ValueEnum>::from_str(d, true).map_err(anyhow::Error::msg)?;
                value.drain(i..=i + 1);
            }
            print_coords(&ops::coord(&value.join(" "), datum)?);
        }
        Cmd::Geocode { address } => {
            let p = georef::geocode(&address)?;
            println!("{}", p.label);
            print_coords(&ops::coord(
                &format!("{},{}", p.lat, p.lon),
                Datum::Sirgas2000,
            )?);
        }
        Cmd::Takeoff {
            file,
            scale,
            output,
        } => {
            let d = cad::open(&file)?;
            let rows = ops::takeoff(&d, scale.or(d.unit_metres).unwrap_or(1.0));
            let csv = ops::takeoff_csv(&rows);
            match output {
                Some(o) => {
                    std::fs::write(&o, csv)?;
                    eprintln!("takeoff → {}", o.display());
                }
                None => print!("{}", csv.trim_start_matches('\u{feff}')),
            }
        }
        Cmd::CsvToKmz {
            csv,
            columns,
            zone,
            north,
            datum,
            name,
            group_by,
            output,
        } => {
            let rows = pptx::read_rows(&csv)?;
            let cols: Vec<&str> = columns.split(',').map(|s| s.trim()).collect();
            if cols.len() != 2 {
                bail!("--columns needs two columns, e.g. lat,lon");
            }
            let op = ops::PointOptions {
                col_a: cols[0].into(),
                col_b: cols[1].into(),
                zone,
                south: !north,
                datum,
                name,
                group_by,
            };
            let (doc, msg) = ops::points_to_doc(&rows, &stem(&csv), &op)?;
            let out = output.unwrap_or_else(|| csv.with_extension("kmz"));
            kml::save(&out, &kmz::to_kml(&doc, 8, None), &[])?;
            eprintln!("{msg} → {}", out.display());
        }
    }
    Ok(())
}
