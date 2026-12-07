// SPDX-License-Identifier: GPL-3.0-or-later
//! Automatic location of drawings.
//!
//! The user should only be asked for anything after every automatic strategy
//! has been tried. Strategies, in order:
//! 1. explicit user input (reference point, address, zone);
//! 2. coordinates already in degrees;
//! 3. AutoCAD `GEODATA` embedded in the drawing;
//! 4. clues written in the drawing: coordinate labels (control points), UTM
//!    zone / central meridian / EPSG, datum, addresses and postal codes;
//! 5. the file name;
//! 6. priors from the user's machine (recent projects, time zone) to choose
//!    among UTM zones;
//! 7. otherwise: ask, offering the plausible zone candidates on a map.

use crate::cad::{Drawing, GeoData, Kind};
use crate::geo::{self, Crs, Datum, Similarity};
use crate::georef::{self, FitOptions, Transform};
use anyhow::{Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    /// Known (lat, lon) of the project, e.g. a click on the map.
    pub reference: Option<(f64, f64)>,
    pub address: Option<String>,
    pub zone: Option<u8>,
    pub south: Option<bool>,
    /// `None` = detect automatically.
    pub datum: Option<Datum>,
    pub tolerance_km: Option<f64>,
    pub force_local: bool,
    pub file_name: String,
    /// Recent project locations (lat, lon), newest first.
    pub recent: Vec<(f64, f64)>,
    /// IANA time zone of the user's computer.
    pub timezone: Option<String>,
    /// Allow internet geocoding of addresses found in the drawing.
    pub online: bool,
}

/// One attempt, for the "how it was located" panel. `key` + `vars` let the UI
/// translate; `text` is the English rendering.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub key: &'static str,
    pub vars: BTreeMap<&'static str, String>,
    pub text: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub zone: u8,
    pub south: bool,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub steps: Vec<Step>,
    pub transform: Option<Transform>,
    pub candidates: Vec<Candidate>,
    pub needs_input: bool,
    /// "high" | "medium" | "low"
    pub confidence: &'static str,
}

struct Log(Vec<Step>);

impl Log {
    fn add(&mut self, ok: bool, key: &'static str, text: String, vars: &[(&'static str, String)]) {
        self.0.push(Step {
            key,
            vars: vars.iter().cloned().collect(),
            text,
            ok,
        });
    }
}

// ---------------------------------------------------------------- clues

#[derive(Debug, Default, Clone)]
pub struct Clues {
    pub datum: Option<Datum>,
    pub zone: Option<(u8, Option<bool>)>,
    /// Drawing position -> projected metres (E, N).
    pub utm_points: Vec<((f64, f64), (f64, f64))>,
    /// Drawing position -> (lat, lon).
    pub geo_points: Vec<((f64, f64), (f64, f64))>,
    pub addresses: Vec<String>,
}

fn parse_num(s: &str, lo: f64, hi: f64) -> Option<f64> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    // "7.394.600,00" (Brazilian) / "7,394,600.00" / "7394600.00" / "333.400"
    let opts = [
        s.replace('.', "").replace(',', "."),
        s.replace(',', ""),
        s.replace(',', "."),
    ];
    opts.into_iter()
        .filter_map(|x| x.parse::<f64>().ok())
        .find(|v| (lo..=hi).contains(v))
}

fn dms(deg: &str, min: &str, sec: &str, hemi: &str) -> f64 {
    let v = deg.parse::<f64>().unwrap_or(0.0)
        + min.parse::<f64>().unwrap_or(0.0) / 60.0
        + sec.replace(',', ".").parse::<f64>().unwrap_or(0.0) / 3600.0;
    if matches!(hemi.to_ascii_uppercase().as_str(), "S" | "W" | "O") {
        -v
    } else {
        v
    }
}

/// Extracts location clues from the texts and block attributes of a drawing.
pub fn clues(d: &Drawing) -> Clues {
    let mut c = Clues::default();
    let re_datum =
        Regex::new(r"(?i)\b(sirgas|wgs\s*-?\s*84|sad\s*[-_ ]?\s*69|c[óo]rrego\s+alegre)").unwrap();
    let re_zone =
        Regex::new(r"(?i)\b(?:fuso|zona|zone|utm)\s*[:=\-]?\s*(\d{1,2})\s*([NS])?\b").unwrap();
    let re_mc = Regex::new(
        r"(?i)\b(?:MC|meridiano\s+central|central\s+meridian)\s*[:=]?\s*(-?\d{2})\s*°?\s*([WO])?",
    )
    .unwrap();
    let re_epsg = Regex::new(r"(?i)\bEPSG\s*[:=]?\s*(\d{4,5})").unwrap();
    let re_e =
        Regex::new(r"(?i)(?:^|[^A-Z])(?:E|X|ESTE|LESTE)\s*[:=]?\s*([0-9][0-9.,\s]{4,14}[0-9])")
            .unwrap();
    let re_n =
        Regex::new(r"(?i)(?:^|[^A-Z])(?:N|Y|NORTE)\s*[:=]?\s*([0-9][0-9.,\s]{5,15}[0-9])").unwrap();
    let re_lat = Regex::new(
        r#"(\d{1,2})\s*°\s*(\d{1,2})\s*['’]\s*(\d{1,2}(?:[.,]\d+)?)\s*(?:"|''|”)?\s*([NSns])\b"#,
    )
    .unwrap();
    let re_lon = Regex::new(
        r#"(\d{1,3})\s*°\s*(\d{1,2})\s*['’]\s*(\d{1,2}(?:[.,]\d+)?)\s*(?:"|''|”)?\s*([WOEwoe])\b"#,
    )
    .unwrap();
    let re_street = Regex::new(r"(?i)\b(rua|r\.|av\.|avenida|rodovia|rod\.|estrada|travessa|tv\.|alameda|al\.|pra[çc]a|largo|street|avenue|road)\s+\S").unwrap();
    let re_city =
        Regex::new(r"(?i)\b(?:munic[íi]pio|cidade|city)\s*[:\-]\s*([^\n;]{3,60})").unwrap();
    let re_cep = Regex::new(r"\b(\d{5})-?(\d{3})\b").unwrap();

    let mut cities = vec![];
    let mut ceps = vec![];
    for e in &d.entities {
        let pos = e.pts[0];
        // Block attributes such as E/N or COORD_E/COORD_N on survey marks.
        if e.kind == Kind::Block {
            let get = |names: &[&str]| {
                e.attributes
                    .iter()
                    .find(|(k, _)| {
                        names.contains(&k.to_uppercase().replace([' ', '-'], "_").as_str())
                    })
                    .map(|(_, v)| v.clone())
            };
            let ee = get(&["E", "X", "ESTE", "COORD_E", "UTM_E", "COORDENADA_E"])
                .and_then(|v| parse_num(&v, 100_000.0, 900_000.0));
            let nn = get(&["N", "Y", "NORTE", "COORD_N", "UTM_N", "COORDENADA_N"])
                .and_then(|v| parse_num(&v, 0.0, 10_000_000.0));
            if let (Some(ee), Some(nn)) = (ee, nn) {
                c.utm_points.push((pos, (ee, nn)));
            }
        }
        let Some(t) = e.text.as_deref() else { continue };
        if c.datum.is_none()
            && let Some(m) = re_datum.captures(t)
        {
            let s = m[1].to_lowercase();
            c.datum = Some(if s.starts_with("sad") {
                Datum::Sad69
            } else if s.starts_with('c') {
                Datum::CorregoAlegre
            } else {
                Datum::Sirgas2000
            });
        }
        if c.zone.is_none()
            && let Some(m) = re_epsg.captures(t)
        {
            match m[1].parse().ok().and_then(geo::crs_from_epsg) {
                Some(Crs::Utm { datum, zone, south }) => {
                    c.zone = Some((zone, Some(south)));
                    c.datum.get_or_insert(datum);
                }
                Some(Crs::Geographic { datum }) => {
                    c.datum.get_or_insert(datum);
                }
                None => {}
            }
        }
        if c.zone.is_none() {
            if let Some(m) = re_zone.captures(t) {
                if let Ok(z) = m[1].parse::<u8>()
                    && (1..=60).contains(&z)
                {
                    c.zone = Some((z, m.get(2).map(|h| h.as_str().eq_ignore_ascii_case("S"))));
                }
            } else if let Some(m) = re_mc.captures(t)
                && let Ok(mut mc) = m[1].parse::<f64>()
            {
                if m.get(2).is_some() && mc > 0.0 {
                    mc = -mc;
                }
                c.zone = Some((geo::zone_of(mc), None));
            }
        }
        if let (Some(me), Some(mn)) = (re_e.captures(t), re_n.captures(t))
            && let (Some(ee), Some(nn)) = (
                parse_num(&me[1], 100_000.0, 900_000.0),
                parse_num(&mn[1], 0.0, 10_000_000.0),
            )
        {
            c.utm_points.push((pos, (ee, nn)));
        }
        if let (Some(a), Some(o)) = (re_lat.captures(t), re_lon.captures(t)) {
            let lat = dms(&a[1], &a[2], &a[3], &a[4]);
            let lon = dms(&o[1], &o[2], &o[3], &o[4]);
            if lat.abs() <= 90.0 && lon.abs() <= 180.0 {
                c.geo_points.push((pos, (lat, lon)));
            }
        }
        if let Some(m) = re_street.find(t) {
            let s: String = t[m.start()..].chars().take(120).collect();
            if !c.addresses.contains(&s) {
                c.addresses.push(s);
            }
        }
        if let Some(m) = re_city.captures(t) {
            cities.push(m[1].trim().to_string());
        }
        for m in re_cep.captures_iter(t) {
            ceps.push(format!("{}-{}", &m[1], &m[2]));
        }
    }
    if let Some(city) = cities.first() {
        for a in c.addresses.iter_mut() {
            if !a.to_lowercase().contains(&city.to_lowercase()) {
                *a = format!("{a}, {city}");
            }
        }
    }
    c.addresses
        .extend(ceps.into_iter().map(|cep| format!("{cep}, Brasil")));
    c
}

/// Builds a transform from the AutoCAD GEODATA object.
fn from_geodata(g: &GeoData, datum: Option<Datum>) -> Option<(Transform, String)> {
    let re_epsg = Regex::new(r"(?i)EPSG\D{0,3}(\d{4,5})").unwrap();
    let re_utm = Regex::new(r"(?i)UTM[^0-9]{0,6}(\d{1,2})\s*([NS])").unwrap();
    let re_datum = Regex::new(r"(?i)(sirgas|wgs\s*84|sad\s*-?69|corrego|córrego)").unwrap();
    let mut crs = re_epsg
        .captures(&g.crs)
        .and_then(|m| m[1].parse().ok())
        .and_then(geo::crs_from_epsg);
    if crs.is_none()
        && let Some(m) = re_utm.captures(&g.crs)
    {
        let d = re_datum
            .captures(&g.crs)
            .map(|m| {
                let s = m[1].to_lowercase();
                if s.starts_with("sad") {
                    Datum::Sad69
                } else if s.starts_with('c') {
                    Datum::CorregoAlegre
                } else {
                    Datum::Sirgas2000
                }
            })
            .or(datum)
            .unwrap_or_default();
        crs = Some(Crs::Utm {
            datum: d,
            zone: m[1].parse().ok()?,
            south: m[2].eq_ignore_ascii_case("S"),
        });
    }
    // Reference point given as lon/lat (geographic CRS or no CRS but degrees).
    let geographic_ref = matches!(crs, Some(Crs::Geographic { .. }))
        || (crs.is_none() && g.reference.0.abs() <= 180.0 && g.reference.1.abs() <= 90.0);
    let (datum, zone, south, ref_m) = match crs {
        Some(Crs::Utm { datum, zone, south }) if !geographic_ref => {
            (datum, zone, south, g.reference)
        }
        _ if geographic_ref => {
            let d = match crs {
                Some(Crs::Geographic { datum }) => datum,
                _ => datum.unwrap_or_default(),
            };
            let (la, lo) = d.to_sirgas(g.reference.1, g.reference.0);
            let (z, s) = (geo::zone_of(lo), la < 0.0);
            (d, z, s, geo::sirgas_to_utm(la, lo, z, s, d))
        }
        _ => return None,
    };
    // Rotate so that the drawing's north vector points to +Y.
    let rot = 90.0 - g.north.1.atan2(g.north.0).to_degrees();
    let s = g.unit_scale;
    let (sn, cs) = rot.to_radians().sin_cos();
    let (a, b) = (s * cs, s * sn);
    let pre = Similarity {
        a,
        b,
        tx: ref_m.0 - (a * g.design.0 - b * g.design.1),
        ty: ref_m.1 - (b * g.design.0 + a * g.design.1),
    };
    let desc = format!(
        "AutoCAD geographic location: UTM zone {zone}{} {}",
        if south { "S" } else { "N" },
        datum.name()
    );
    Some((
        Transform {
            pre,
            description: desc.clone(),
            ..Transform::utm(zone, south, datum)
        },
        desc,
    ))
}

fn plausible_utm(p: (f64, f64)) -> bool {
    (100_000.0..=900_000.0).contains(&p.0) && (0.0..=10_000_000.0).contains(&p.1)
}

/// Rough South America + Central America box: where this tool's users work.
fn in_region(lat: f64, lon: f64) -> bool {
    (-56.0..=15.0).contains(&lat) && (-93.0..=-30.0).contains(&lon)
}

/// UTM zones that a Brazilian time zone covers.
fn zones_for_timezone(tz: &str) -> &'static [u8] {
    match tz {
        "America/Rio_Branco" | "America/Eirunepe" => &[18, 19],
        "America/Porto_Velho" | "America/Boa_Vista" => &[20],
        "America/Manaus" => &[19, 20, 21],
        "America/Cuiaba" | "America/Campo_Grande" => &[21],
        "America/Santarem" => &[21, 22],
        "America/Belem" | "America/Araguaina" => &[22, 23],
        "America/Sao_Paulo" => &[22, 23, 24],
        "America/Bahia" | "America/Fortaleza" => &[23, 24],
        "America/Recife" | "America/Maceio" => &[24, 25],
        "America/Noronha" => &[25],
        _ => &[],
    }
}

fn summary(t: &Transform, pts: &[(f64, f64)]) -> (f64, f64) {
    t.to_geo(georef::center(pts))
}

/// Runs every strategy and returns what happened.
pub fn locate(d: &Drawing, inp: &Input) -> Result<Report> {
    let pts: Vec<(f64, f64)> = d
        .entities
        .iter()
        .flat_map(|e| e.pts.iter().copied())
        .collect();
    if pts.is_empty() {
        bail!("EMPTY_DRAWING: the drawing has no entities with coordinates");
    }
    let mut log = Log(vec![]);
    let cl = clues(d);
    let tol = inp.tolerance_km.unwrap_or(30.0);
    let datum = inp.datum.or(cl.datum).unwrap_or_default();
    if inp.datum.is_none()
        && let Some(dd) = cl.datum
    {
        log.add(
            true,
            "datum_detected",
            format!("Datum {} found in the drawing text", dd.name()),
            &[("datum", dd.name().into())],
        );
    }
    if let Some(u) = d.unit_metres.filter(|u| *u != 1.0) {
        log.add(
            true,
            "units_detected",
            format!("Drawing units declared as {u} m"),
            &[("units", u.to_string())],
        );
    }
    let zone_hint = inp.zone.map(|z| (z, inp.south)).or(cl.zone);
    let fit_opts = |zone: Option<(u8, Option<bool>)>| FitOptions {
        zone: zone.map(|z| z.0),
        south: zone.and_then(|z| z.1).or(inp.south),
        datum,
        tolerance_km: tol,
        force_local: inp.force_local,
        unit_metres: d.unit_metres,
    };
    let done = |log: Log, t: Transform, confidence: &'static str| Report {
        steps: log.0,
        transform: Some(t),
        candidates: vec![],
        needs_input: false,
        confidence,
    };

    // 1. Explicit input -------------------------------------------------
    let mut reference = inp
        .reference
        .map(|r| (r, "the point you chose".to_string()));
    if reference.is_none()
        && let Some(a) = inp.address.as_deref().filter(|a| !a.trim().is_empty())
    {
        let p = georef::geocode(a)?;
        log.add(
            true,
            "address_found",
            format!("Address found: {}", p.label),
            &[("place", p.label.clone())],
        );
        reference = Some(((p.lat, p.lon), p.label));
    }
    if let Some((r, _)) = &reference {
        let (t, dist) = georef::fit_to_reference(&pts, *r, &fit_opts(zone_hint))?;
        log.add(true, "fit_reference", t.description.clone(), &[]);
        return Ok(done(log, t, if dist.is_some() { "high" } else { "medium" }));
    }
    if let Some(z) = inp.zone {
        let south = inp.south.unwrap_or(true);
        let mut t = Transform::utm(z, south, datum);
        if let Some(u) = d.unit_metres {
            t.pre.a = u;
        }
        t.description = format!(
            "UTM zone {z}{} {} (chosen by you)",
            if south { "S" } else { "N" },
            datum.name()
        );
        log.add(true, "zone_given", t.description.clone(), &[]);
        return Ok(done(log, t, "high"));
    }

    // 2. Degrees ---------------------------------------------------------
    if georef::looks_geographic(&pts) && !inp.force_local {
        let c = georef::center(&pts);
        let t = Transform {
            geographic: true,
            description: "Coordinates are already latitude/longitude".into(),
            ..Transform::utm(geo::zone_of(c.0), c.1 < 0.0, datum)
        };
        log.add(true, "degrees", t.description.clone(), &[]);
        return Ok(done(log, t, "high"));
    }
    log.add(
        false,
        "not_degrees",
        "Coordinates are not latitude/longitude".into(),
        &[],
    );

    // 3. GEODATA -----------------------------------------------------------
    match d
        .geodata
        .as_ref()
        .and_then(|g| from_geodata(g, inp.datum.or(cl.datum)))
    {
        Some((t, desc)) => {
            log.add(true, "geodata", desc, &[]);
            return Ok(done(log, t, "high"));
        }
        None => log.add(
            false,
            "no_geodata",
            "No AutoCAD geographic location in the file".into(),
            &[],
        ),
    }

    // 4a. Lat/lon labels (control points) ------------------------------------
    if !cl.geo_points.is_empty() {
        let (lat0, lon0) = cl.geo_points[0].1;
        let (zone, south) = (geo::zone_of(lon0), lat0 < 0.0);
        let pairs: Vec<_> = cl
            .geo_points
            .iter()
            .map(|(p, (la, lo))| {
                (
                    *p,
                    geo::sirgas_to_utm(*la, *lo, zone, south, Datum::Sirgas2000),
                )
            })
            .collect();
        if let Some(pre) = Similarity::fit(&pairs) {
            let t = Transform {
                pre,
                description: format!(
                    "{} latitude/longitude label(s) in the drawing used as control points",
                    pairs.len()
                ),
                ..Transform::utm(zone, south, Datum::Sirgas2000)
            };
            log.add(
                true,
                "geo_labels",
                t.description.clone(),
                &[("count", pairs.len().to_string())],
            );
            return Ok(done(
                log,
                t,
                if pairs.len() > 1 { "high" } else { "medium" },
            ));
        }
    }

    // 4b. E/N labels -> drawing units to projected metres ------------------------
    let mut pre: Option<Similarity> = None;
    if !cl.utm_points.is_empty() {
        let self_labelled = cl
            .utm_points
            .iter()
            .all(|(p, q)| (p.0 - q.0).abs() < 5.0 && (p.1 - q.1).abs() < 5.0);
        if self_labelled {
            log.add(
                true,
                "utm_confirmed",
                "Coordinate labels match their positions: the drawing is in real UTM coordinates"
                    .into(),
                &[],
            );
            pre = Some(Similarity::default());
        } else if let Some(s) =
            Similarity::fit(&cl.utm_points).filter(|s| (0.0005..=2000.0).contains(&s.scale()))
        {
            log.add(
                true,
                "utm_labels",
                format!(
                    "{} E/N coordinate label(s) used as control points",
                    cl.utm_points.len()
                ),
                &[("count", cl.utm_points.len().to_string())],
            );
            pre = Some(s);
        }
    }
    let unit = d.unit_metres.unwrap_or(1.0);
    let projected_pre = pre.or_else(|| {
        let c = georef::center(&pts);
        [unit, 1.0, 0.001, 0.01]
            .into_iter()
            .find(|s| plausible_utm((c.0 * s, c.1 * s)))
            .map(|s| Similarity {
                a: s,
                ..Default::default()
            })
    });

    // 4c. Zone written in the drawing -------------------------------------------
    if let (Some(pre), Some((zone, south))) = (projected_pre, cl.zone) {
        let c = pre.apply(georef::center(&pts));
        let south = south.unwrap_or(c.1 > 5_000_000.0);
        let t = Transform {
            pre,
            description: format!(
                "UTM zone {zone}{} {} written in the drawing",
                if south { "S" } else { "N" },
                datum.name()
            ),
            ..Transform::utm(zone, south, datum)
        };
        let (la, lo) = summary(&t, &pts);
        if la.is_finite() && lo.is_finite() {
            log.add(
                true,
                "zone_in_text",
                t.description.clone(),
                &[("zone", format!("{zone}{}", if south { "S" } else { "N" }))],
            );
            return Ok(done(log, t, "high"));
        }
    }
    if cl.zone.is_none() {
        log.add(
            false,
            "no_zone_text",
            "No UTM zone, EPSG code or central meridian written in the drawing".into(),
            &[],
        );
    }

    // 4d/5. Addresses in the drawing, then the file name ---------------------------
    let mut queries: Vec<(String, &'static str)> = cl
        .addresses
        .iter()
        .take(3)
        .map(|a| (a.clone(), "address_in_text"))
        .collect();
    let re_name = Regex::new(r"(?i)\b(rua|r|av|avenida|rodovia|estrada|travessa|alameda|praca|praça|bairro)\b|[_\- ](AC|AL|AP|AM|BA|CE|DF|ES|GO|MA|MT|MS|MG|PA|PB|PR|PE|PI|RJ|RN|RS|RO|RR|SC|SP|SE|TO)$").unwrap();
    let stem = std::path::Path::new(&inp.file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if re_name.is_match(&stem) {
        queries.push((stem.replace(['_', '-'], " "), "address_in_name"));
    }
    if queries.is_empty() {
        log.add(
            false,
            "no_address",
            "No address or postal code found in the drawing or file name".into(),
            &[],
        );
    }
    if inp.online {
        for (i, (q, key)) in queries.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(1100)); // Nominatim usage policy
            }
            match georef::geocode(q) {
                Ok(p) => {
                    let (mut t, dist) =
                        georef::fit_to_reference(&pts, (p.lat, p.lon), &fit_opts(cl.zone))?;
                    if dist.is_none() && projected_pre.is_some() && !inp.force_local {
                        // The drawing has real UTM coordinates that cannot be anywhere near this
                        // place: the address text is vague or wrong, so trust the coordinates.
                        log.add(
                            false,
                            "address_far",
                            format!(
                                "\"{}\" does not match the drawing's coordinates; ignored",
                                p.label
                            ),
                            &[("place", p.label.clone())],
                        );
                        continue;
                    }
                    let source = if *key == "address_in_text" {
                        "found in the drawing"
                    } else {
                        "taken from the file name"
                    };
                    t.description = format!("Address {source}: {} — {}", p.label, t.description);
                    log.add(
                        true,
                        key,
                        t.description.clone(),
                        &[("place", p.label.clone())],
                    );
                    let conf = match (key, dist) {
                        (&"address_in_text", Some(_)) => "high",
                        (&"address_in_text", None) | (_, Some(_)) => "medium",
                        _ => "low",
                    };
                    return Ok(done(log, t, conf));
                }
                Err(e) => log.add(
                    false,
                    "geocode_failed",
                    format!("Could not find \"{q}\": {e}"),
                    &[("query", q.clone())],
                ),
            }
        }
    } else if !queries.is_empty() {
        log.add(
            false,
            "offline",
            "Addresses found, but online search is off".into(),
            &[],
        );
    }

    // 6. Zone candidates + priors -------------------------------------------------
    let mut candidates = vec![];
    if let Some(pre) = projected_pre {
        let c = pre.apply(georef::center(&pts));
        for zone in 17..=25u8 {
            for south in [true, false] {
                let (la, lo) = geo::utm_to_sirgas(c.0, c.1, zone, south, datum);
                if la.is_finite() && in_region(la, lo) {
                    candidates.push(Candidate {
                        zone,
                        south,
                        lat: la,
                        lon: lo,
                    });
                }
            }
        }
        let near_recent = |cd: &Candidate| {
            inp.recent
                .iter()
                .map(|r| geo::distance(cd.lat, cd.lon, r.0, r.1))
                .fold(f64::MAX, f64::min)
        };
        let mut by_recent: Vec<&Candidate> = candidates
            .iter()
            .filter(|cd| near_recent(cd) < 300_000.0)
            .collect();
        by_recent.sort_by(|a, b| near_recent(a).total_cmp(&near_recent(b)));
        let tz_zones = inp
            .timezone
            .as_deref()
            .map(zones_for_timezone)
            .unwrap_or(&[]);
        let by_tz: Vec<&Candidate> = candidates
            .iter()
            .filter(|cd| tz_zones.contains(&cd.zone) && cd.south == (c.1 > 5_000_000.0))
            .collect();
        let pick =
            |cd: &Candidate, why: String, key: &'static str, conf: &'static str, mut log: Log| {
                let t = Transform {
                    pre,
                    description: format!(
                        "UTM zone {}{} {} — {why}",
                        cd.zone,
                        if cd.south { "S" } else { "N" },
                        datum.name()
                    ),
                    ..Transform::utm(cd.zone, cd.south, datum)
                };
                log.add(
                    true,
                    key,
                    t.description.clone(),
                    &[(
                        "zone",
                        format!("{}{}", cd.zone, if cd.south { "S" } else { "N" }),
                    )],
                );
                Report {
                    steps: log.0,
                    transform: Some(t),
                    candidates: candidates.clone(),
                    needs_input: false,
                    confidence: conf,
                }
            };
        if let Some(cd) = by_recent.first() {
            return Ok(pick(
                cd,
                "placed near one of your recent projects".into(),
                "near_recent",
                "medium",
                log,
            ));
        }
        if by_tz.len() == 1 {
            return Ok(pick(
                by_tz[0],
                "chosen from your computer's time zone".into(),
                "from_timezone",
                "low",
                log,
            ));
        }
        if candidates.len() == 1 {
            return Ok(pick(
                &candidates[0],
                "the only zone that falls in South America".into(),
                "single_zone",
                "low",
                log,
            ));
        }
        log.add(
            false,
            "zone_ambiguous",
            format!(
                "Valid UTM coordinates, but the zone is unknown ({} possible places)",
                candidates.len()
            ),
            &[("count", candidates.len().to_string())],
        );
        // Put time-zone-compatible candidates first.
        candidates.sort_by_key(|cd| !tz_zones.contains(&cd.zone));
    } else {
        log.add(
            false,
            "local_coords",
            "Local coordinates (not UTM) and no clue about the location".into(),
            &[],
        );
    }

    // 7. Ask -------------------------------------------------------------------------
    Ok(Report {
        steps: log.0,
        transform: None,
        candidates,
        needs_input: true,
        confidence: "low",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read_dxf;

    fn dxf(texts: &[(f64, f64, &str)], extra: &str) -> String {
        let mut s = String::from("0\nSECTION\n2\nENTITIES\n");
        for (x, y, t) in texts {
            s += &format!("0\nTEXT\n8\nTB\n10\n{x}\n20\n{y}\n1\n{t}\n");
        }
        s += extra;
        s + "0\nENDSEC\n0\nEOF\n"
    }
    fn line(a: (f64, f64), b: (f64, f64)) -> String {
        format!(
            "0\nLINE\n8\nNET\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
            a.0, a.1, b.0, b.1
        )
    }

    #[test]
    fn clues_from_text() {
        let d = read_dxf(&dxf(
            &[
                (0.0, 0.0, "DATUM SAD-69 - FUSO 23 S"),
                (10.0, 10.0, "E=333.400,00 N=7.394.600,00"),
                (0.0, -5.0, "Rua Augusta, 1500"),
                (0.0, -9.0, "Município: São Paulo - SP"),
            ],
            "",
        ));
        let c = clues(&d);
        assert_eq!(c.datum, Some(Datum::Sad69));
        assert_eq!(c.zone, Some((23, Some(true))));
        assert_eq!(c.utm_points, vec![((10.0, 10.0), (333_400.0, 7_394_600.0))]);
        assert_eq!(c.addresses[0], "Rua Augusta, 1500, São Paulo - SP");
    }

    #[test]
    fn local_drawing_with_labels_needs_no_input() {
        // Local drawing: (0,0) is E 333400 N 7394600; (100,0) is E 333500 N 7394600.
        let d = read_dxf(&dxf(
            &[
                (0.0, 0.0, "E 333400 N 7394600"),
                (100.0, 0.0, "E 333500 N 7394600"),
                (50.0, 80.0, "SIRGAS 2000 - Fuso 23S"),
            ],
            &line((0.0, 0.0), (100.0, 0.0)),
        ));
        let r = locate(&d, &Input::default()).unwrap();
        assert!(!r.needs_input, "{:?}", r.steps);
        let t = r.transform.unwrap();
        let (la, lo) = t.to_geo((0.0, 0.0));
        let (e, n) = geo::sirgas_to_utm(la, lo, 23, true, Datum::Sirgas2000);
        assert!((e - 333_400.0).abs() < 0.01 && (n - 7_394_600.0).abs() < 0.01);
    }

    #[test]
    fn utm_without_zone_uses_recent_project() {
        let d = read_dxf(&dxf(
            &[],
            &line((333_000.0, 7_394_000.0), (333_100.0, 7_394_050.0)),
        ));
        let r = locate(&d, &Input::default()).unwrap();
        assert!(r.needs_input && r.candidates.len() > 1);
        let inp = Input {
            recent: vec![(-23.0, -46.5)],
            ..Default::default()
        };
        let r = locate(&d, &inp).unwrap();
        let t = r.transform.unwrap();
        assert_eq!((t.zone, t.south), (23, true));
        let inp = Input {
            timezone: Some("America/Manaus".into()),
            ..Default::default()
        };
        assert!(
            locate(&d, &inp).unwrap().needs_input,
            "Manaus spans 3 zones"
        );
        let inp = Input {
            timezone: Some("America/Cuiaba".into()),
            ..Default::default()
        };
        assert_eq!(locate(&d, &inp).unwrap().transform.unwrap().zone, 21);
    }

    #[test]
    fn geodata_is_used() {
        let objects = "0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nGEODATA\n90\n2\n10\n0\n20\n0\n11\n333000\n21\n7394000\n12\n1\n22\n0\n40\n1\n301\nEPSG:31983\n";
        let d = read_dxf(&dxf(&[], &(line((0.0, 0.0), (0.0, 10.0)) + objects)));
        let r = locate(&d, &Input::default()).unwrap();
        let t = r.transform.unwrap();
        // north vector points to +X in the drawing, so drawing +X becomes +N
        let m = t.to_metres((0.0, 10.0));
        assert!(
            (m.0 - 332_990.0).abs() < 1e-6 && (m.1 - 7_394_000.0).abs() < 1e-6,
            "{m:?}"
        );
        let m = t.to_metres((10.0, 0.0));
        assert!(
            (m.0 - 333_000.0).abs() < 1e-6 && (m.1 - 7_394_010.0).abs() < 1e-6,
            "{m:?}"
        );
    }
}
