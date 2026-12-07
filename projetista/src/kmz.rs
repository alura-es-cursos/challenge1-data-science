// SPDX-License-Identifier: GPL-3.0-or-later
//! Structured KML model shared by the KMZ editor, the rules mapper, the CAD
//! export and the in-app viewer.
//!
//! Reading resolves styles (shared `Style`, `StyleMap` "normal" pairs and
//! inline styles), keeps the folder hierarchy as a group name and parses
//! geometry. Elements the model cannot rewrite (overlays, network links,
//! 3D models, tracks) are counted in `dropped` so the user is told about them.

use crate::geo;
use crate::kml::{self, esc};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Coordinates are (lon, lat).
#[derive(Debug, Clone, PartialEq)]
pub enum Geom {
    Point((f64, f64)),
    Line(Vec<(f64, f64)>),
    /// Outer ring first, then holes.
    Polygon(Vec<Vec<(f64, f64)>>),
    Multi(Vec<Geom>),
}

impl Geom {
    pub fn vertices(&self) -> usize {
        match self {
            Geom::Point(_) => 1,
            Geom::Line(v) => v.len(),
            Geom::Polygon(r) => r.iter().map(|x| x.len()).sum(),
            Geom::Multi(g) => g.iter().map(|x| x.vertices()).sum(),
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Geom::Point(_) => "point",
            Geom::Line(_) => "line",
            Geom::Polygon(_) => "polygon",
            Geom::Multi(g) => g.first().map(|x| x.kind()).unwrap_or("point"),
        }
    }
    fn simplify(&mut self, tol_m: f64) {
        let simp = |v: &Vec<(f64, f64)>, min: usize| -> Vec<(f64, f64)> {
            if v.len() <= min {
                return v.clone();
            }
            let lat0 = v[0].1.to_radians();
            let local: Vec<(f64, f64)> = v
                .iter()
                .map(|p| (p.0 * 111_320.0 * lat0.cos(), p.1 * 110_540.0))
                .collect();
            let keep = geo::simplify(&local, tol_m);
            if keep.len() < min {
                v.clone()
            } else {
                keep.into_iter().map(|i| v[i]).collect()
            }
        };
        match self {
            Geom::Point(_) => {}
            Geom::Line(v) => *v = simp(v, 2),
            Geom::Polygon(r) => r.iter_mut().for_each(|ring| *ring = simp(ring, 4)),
            Geom::Multi(g) => g.iter_mut().for_each(|x| x.simplify(tol_m)),
        }
    }
    fn to_kml(&self, dec: usize) -> String {
        let c = |v: &[(f64, f64)]| {
            v.iter()
                .map(|p| format!("{:.*},{:.*},0", dec, p.0, dec, p.1))
                .collect::<Vec<_>>()
                .join(" ")
        };
        match self {
            Geom::Point(p) => format!("<Point><coordinates>{}</coordinates></Point>", c(&[*p])),
            Geom::Line(v) => format!(
                "<LineString><tessellate>1</tessellate><coordinates>{}</coordinates></LineString>",
                c(v)
            ),
            Geom::Polygon(r) => {
                let mut s = String::from("<Polygon><tessellate>1</tessellate>");
                for (i, ring) in r.iter().enumerate() {
                    let tag = if i == 0 {
                        "outerBoundaryIs"
                    } else {
                        "innerBoundaryIs"
                    };
                    s += &format!(
                        "<{tag}><LinearRing><coordinates>{}</coordinates></LinearRing></{tag}>",
                        c(ring)
                    );
                }
                s + "</Polygon>"
            }
            Geom::Multi(g) => format!(
                "<MultiGeometry>{}</MultiGeometry>",
                g.iter().map(|x| x.to_kml(dec)).collect::<String>()
            ),
        }
    }
    pub fn to_geojson(&self) -> Value {
        let c = |v: &[(f64, f64)]| v.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>();
        match self {
            Geom::Point(p) => json!({"type":"Point","coordinates":[p.0,p.1]}),
            Geom::Line(v) => json!({"type":"LineString","coordinates":c(v)}),
            Geom::Polygon(r) => {
                json!({"type":"Polygon","coordinates":r.iter().map(|x| c(x)).collect::<Vec<_>>()})
            }
            Geom::Multi(g) => {
                json!({"type":"GeometryCollection","geometries":g.iter().map(|x| x.to_geojson()).collect::<Vec<_>>()})
            }
        }
    }
}

/// Visual style. Colours are KML `aabbggrr`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub line_color: Option<String>,
    pub width: Option<f64>,
    pub fill_color: Option<String>,
    pub icon_color: Option<String>,
    pub icon_href: Option<String>,
    pub icon_scale: Option<f64>,
    pub label_scale: Option<f64>,
}

impl Style {
    /// Fills unset fields from `base`.
    fn inherit(mut self, base: &Style) -> Style {
        macro_rules! take {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = base.$f.clone(); } )* };
        }
        take!(
            line_color,
            width,
            fill_color,
            icon_color,
            icon_href,
            icon_scale,
            label_scale
        );
        self
    }
    fn to_kml(&self, id: &str) -> String {
        let mut s = format!("<Style id=\"{}\">", esc(id));
        if self.icon_color.is_some() || self.icon_href.is_some() || self.icon_scale.is_some() {
            s += "<IconStyle>";
            if let Some(c) = &self.icon_color {
                s += &format!("<color>{c}</color>");
            }
            if let Some(x) = self.icon_scale {
                s += &format!("<scale>{x}</scale>");
            }
            if let Some(h) = &self.icon_href {
                s += &format!("<Icon><href>{}</href></Icon>", esc(h));
            }
            s += "</IconStyle>";
        }
        if let Some(x) = self.label_scale {
            s += &format!("<LabelStyle><scale>{x}</scale></LabelStyle>");
        }
        if self.line_color.is_some() || self.width.is_some() {
            s += "<LineStyle>";
            if let Some(c) = &self.line_color {
                s += &format!("<color>{c}</color>");
            }
            if let Some(w) = self.width {
                s += &format!("<width>{w}</width>");
            }
            s += "</LineStyle>";
        }
        if let Some(c) = &self.fill_color {
            s += &format!("<PolyStyle><color>{c}</color></PolyStyle>");
        }
        s + "</Style>\n"
    }
    /// The colour that best represents this style, as "#rrggbb".
    pub fn main_hex(&self, kind: &str) -> String {
        let c = if kind == "point" {
            self.icon_color.as_ref().or(self.line_color.as_ref())
        } else {
            self.line_color.as_ref().or(self.icon_color.as_ref())
        };
        c.map(|c| kml::to_hex(c))
            .unwrap_or_else(|| "#f5c518".into())
    }
    /// A ready-made style for a group: same colour for lines, icons and a translucent fill.
    pub fn for_color(kml_color: &str) -> Style {
        Style {
            line_color: Some(kml_color.to_string()),
            width: Some(2.5),
            fill_color: Some(kml::with_alpha(kml_color, 0.35)),
            icon_color: Some(kml_color.to_string()),
            icon_href: Some(ICONS[0].1.to_string()),
            icon_scale: Some(0.9),
            label_scale: Some(0.8),
        }
    }
}

/// Icon presets offered in the editor.
pub const ICONS: &[(&str, &str)] = &[
    (
        "circle",
        "http://maps.google.com/mapfiles/kml/shapes/placemark_circle.png",
    ),
    (
        "square",
        "http://maps.google.com/mapfiles/kml/shapes/placemark_square.png",
    ),
    (
        "dot",
        "http://maps.google.com/mapfiles/kml/shapes/shaded_dot.png",
    ),
    (
        "triangle",
        "http://maps.google.com/mapfiles/kml/shapes/triangle.png",
    ),
    (
        "star",
        "http://maps.google.com/mapfiles/kml/shapes/star.png",
    ),
    (
        "target",
        "http://maps.google.com/mapfiles/kml/shapes/target.png",
    ),
    (
        "flag",
        "http://maps.google.com/mapfiles/kml/shapes/flag.png",
    ),
    (
        "pushpin",
        "http://maps.google.com/mapfiles/kml/pushpin/wht-pushpin.png",
    ),
    (
        "electric",
        "http://maps.google.com/mapfiles/kml/shapes/electronics.png",
    ),
    (
        "cross",
        "http://maps.google.com/mapfiles/kml/shapes/cross-hairs.png",
    ),
];

#[derive(Debug, Clone)]
pub struct Placemark {
    pub name: String,
    pub description: String,
    pub group: String,
    pub fields: BTreeMap<String, String>,
    pub style: Style,
    pub geom: Geom,
}

impl Placemark {
    /// Fields plus the special `_name`, `_folder`, `_description` (and `_table`)
    /// used by mapper rules.
    pub fn rule_fields(&self) -> BTreeMap<String, String> {
        let mut f = self.fields.clone();
        f.insert("_name".into(), self.name.clone());
        f.insert(
            "_folder".into(),
            self.group.rsplit(" / ").next().unwrap_or("").to_string(),
        );
        f.insert("_path".into(), self.group.clone());
        if !self.description.is_empty() {
            f.insert("_description".into(), self.description.clone());
        }
        f
    }
}

#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub name: String,
    pub placemarks: Vec<Placemark>,
    /// Groups in first-seen order.
    pub groups: Vec<String>,
    /// Elements the model cannot keep, by tag name.
    pub dropped: BTreeMap<String, usize>,
}

pub const ROOT_GROUP: &str = "(no folder)";

fn coords(s: &str) -> Vec<(f64, f64)> {
    s.split_whitespace()
        .filter_map(|t| {
            let mut it = t.split(',').map(|x| x.parse::<f64>());
            match (it.next(), it.next()) {
                (Some(Ok(x)), Some(Ok(y))) => Some((x, y)),
                _ => None,
            }
        })
        .collect()
}

fn child<'a>(n: roxmltree::Node<'a, 'a>, tag: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.tag_name().name() == tag)
}

fn child_text(n: roxmltree::Node, tag: &str) -> String {
    child(n, tag)
        .and_then(|c| c.text())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn parse_geom(n: roxmltree::Node) -> Option<Geom> {
    let ring = |r: roxmltree::Node| {
        r.descendants()
            .find(|c| c.tag_name().name() == "coordinates")
            .and_then(|c| c.text())
            .map(coords)
    };
    match n.tag_name().name() {
        "Point" => ring(n).and_then(|v| v.first().copied()).map(Geom::Point),
        "LineString" => ring(n).filter(|v| v.len() > 1).map(Geom::Line),
        "LinearRing" => ring(n)
            .filter(|v| v.len() > 2)
            .map(|v| Geom::Polygon(vec![v])),
        "Polygon" => {
            let mut rings = vec![];
            for tag in ["outerBoundaryIs", "innerBoundaryIs"] {
                for b in n.children().filter(|c| c.tag_name().name() == tag) {
                    if let Some(v) = ring(b) {
                        rings.push(v);
                    }
                }
            }
            (!rings.is_empty()).then_some(Geom::Polygon(rings))
        }
        "MultiGeometry" => {
            let g: Vec<Geom> = n
                .children()
                .filter(|c| c.is_element())
                .filter_map(parse_geom)
                .collect();
            match g.len() {
                0 => None,
                1 => g.into_iter().next(),
                _ => Some(Geom::Multi(g)),
            }
        }
        _ => None,
    }
}

fn parse_style(n: roxmltree::Node) -> Style {
    let sub = |tag: &str, field: &str| {
        child(n, tag)
            .map(|c| child_text(c, field))
            .filter(|s| !s.is_empty())
    };
    let num = |tag: &str, field: &str| sub(tag, field).and_then(|s| s.parse::<f64>().ok());
    let mut st = Style {
        line_color: sub("LineStyle", "color"),
        width: num("LineStyle", "width"),
        fill_color: sub("PolyStyle", "color"),
        icon_color: sub("IconStyle", "color"),
        icon_href: child(n, "IconStyle")
            .and_then(|i| child(i, "Icon"))
            .map(|i| child_text(i, "href"))
            .filter(|s| !s.is_empty()),
        icon_scale: num("IconStyle", "scale"),
        label_scale: num("LabelStyle", "scale"),
    };
    // <PolyStyle><fill>0</fill> means outline only
    if child(n, "PolyStyle")
        .map(|p| child_text(p, "fill") == "0")
        .unwrap_or(false)
    {
        st.fill_color = Some("00000000".into());
    }
    st
}

/// Attribute tables that GIS exports put in the description as HTML.
fn html_table_fields(desc: &str) -> BTreeMap<String, String> {
    let re = regex::Regex::new(
        r"(?is)<t[dh][^>]*>\s*([^<]{1,60}?)\s*</t[dh]>\s*<td[^>]*>\s*([^<]*?)\s*</td>",
    )
    .unwrap();
    re.captures_iter(desc)
        .map(|c| (c[1].trim().to_string(), c[2].trim().to_string()))
        .collect()
}

pub fn parse(kml_text: &str, fallback_name: &str) -> Result<Doc> {
    let doc = roxmltree::Document::parse_with_options(
        kml_text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .context("invalid KML")?;
    let root = doc.root_element();
    let mut styles: HashMap<String, Style> = HashMap::new();
    for s in root
        .descendants()
        .filter(|n| n.tag_name().name() == "Style")
    {
        if let Some(id) = s.attribute("id") {
            styles.insert(id.to_string(), parse_style(s));
        }
    }
    // StyleMap: use the "normal" pair
    let mut maps: HashMap<String, String> = HashMap::new();
    for m in root
        .descendants()
        .filter(|n| n.tag_name().name() == "StyleMap")
    {
        let Some(id) = m.attribute("id") else {
            continue;
        };
        for p in m.children().filter(|c| c.tag_name().name() == "Pair") {
            if child_text(p, "key") == "normal" {
                let url = child_text(p, "styleUrl");
                maps.insert(id.to_string(), url.trim_start_matches('#').to_string());
                if let Some(inline) = child(p, "Style") {
                    styles.insert(format!("{id}#normal"), parse_style(inline));
                    maps.insert(id.to_string(), format!("{id}#normal"));
                }
            }
        }
    }
    let resolve = |url: &str| -> Style {
        let id = url.rsplit('#').next().unwrap_or("");
        let id = maps.get(id).map(|s| s.as_str()).unwrap_or(id);
        styles.get(id).cloned().unwrap_or_default()
    };

    let top_doc = root
        .descendants()
        .find(|n| n.tag_name().name() == "Document");
    let name = top_doc
        .map(|d| child_text(d, "name"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    let mut out = Doc {
        name,
        ..Default::default()
    };
    for tag in [
        "GroundOverlay",
        "ScreenOverlay",
        "PhotoOverlay",
        "NetworkLink",
        "Model",
        "Track",
        "MultiTrack",
        "Tour",
    ] {
        let n = root
            .descendants()
            .filter(|n| n.tag_name().name() == tag)
            .count();
        if n > 0 {
            out.dropped.insert(tag.to_string(), n);
        }
    }
    for pm in root
        .descendants()
        .filter(|n| n.tag_name().name() == "Placemark")
    {
        let Some(geom) = pm
            .children()
            .filter(|c| c.is_element())
            .find_map(parse_geom)
        else {
            continue;
        };
        let mut path: Vec<String> = pm
            .ancestors()
            .skip(1)
            .filter(|a| {
                a.tag_name().name() == "Folder"
                    || (a.tag_name().name() == "Document" && Some(*a) != top_doc)
            })
            .map(|a| child_text(a, "name"))
            .filter(|s| !s.is_empty())
            .collect();
        path.reverse();
        let group = if path.is_empty() {
            ROOT_GROUP.to_string()
        } else {
            path.join(" / ")
        };
        let mut style = child(pm, "Style").map(parse_style).unwrap_or_default();
        let url = child_text(pm, "styleUrl");
        if !url.is_empty() {
            style = style.inherit(&resolve(&url));
        }
        let description = child_text(pm, "description");
        let mut fields = BTreeMap::new();
        for d in pm.descendants() {
            match d.tag_name().name() {
                "Data" => {
                    let v = child_text(d, "value");
                    fields.insert(d.attribute("name").unwrap_or("").to_string(), v);
                }
                "SimpleData" => {
                    fields.insert(
                        d.attribute("name").unwrap_or("").to_string(),
                        d.text().unwrap_or("").trim().to_string(),
                    );
                }
                "SchemaData" => {
                    fields.insert(
                        "_table".into(),
                        d.attribute("schemaUrl")
                            .unwrap_or("")
                            .trim_start_matches('#')
                            .to_string(),
                    );
                }
                _ => {}
            }
        }
        if fields.is_empty() && description.contains("<t") {
            fields = html_table_fields(&description);
        }
        if !out.groups.contains(&group) {
            out.groups.push(group.clone());
        }
        out.placemarks.push(Placemark {
            name: child_text(pm, "name"),
            description,
            group,
            fields,
            style,
            geom,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------ editing

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GroupEdit {
    pub rename: Option<String>,
    pub hidden: bool,
    /// "#rrggbb" — lines and icons.
    pub color: Option<String>,
    pub fill_color: Option<String>,
    /// 0..1
    pub fill_opacity: Option<f64>,
    pub width: Option<f64>,
    /// Preset name from `ICONS`.
    pub icon: Option<String>,
    pub icon_scale: Option<f64>,
    /// Field shown as the label (placemark name).
    pub label_field: Option<String>,
    pub show_labels: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Legend {
    pub title: String,
    /// PNG rendered by the UI, base64.
    pub png_b64: String,
    /// "top-left" | "top-right" | "bottom-left" | "bottom-right"
    pub position: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Edits {
    pub name: Option<String>,
    pub groups: BTreeMap<String, GroupEdit>,
    /// Douglas–Peucker tolerance in metres (0 = off).
    pub simplify_m: f64,
    /// Coordinate decimals (default 7 ≈ 1 cm).
    pub decimals: Option<usize>,
    pub drop_fields: Vec<String>,
    pub drop_descriptions: bool,
    pub legend: Option<Legend>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EditReport {
    pub placemarks_in: usize,
    pub placemarks_out: usize,
    pub vertices_in: usize,
    pub vertices_out: usize,
    pub groups: Vec<(String, usize)>,
    pub dropped: BTreeMap<String, usize>,
}

/// Applies `edits` to `doc` (hidden groups removed, styles and names changed, geometry simplified).
pub fn apply(doc: &Doc, e: &Edits) -> (Doc, EditReport) {
    let mut rep = EditReport {
        placemarks_in: doc.placemarks.len(),
        vertices_in: doc.placemarks.iter().map(|p| p.geom.vertices()).sum(),
        dropped: doc.dropped.clone(),
        ..Default::default()
    };
    let mut out = Doc {
        name: e
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| doc.name.clone()),
        ..Default::default()
    };
    let none = GroupEdit::default();
    for p in &doc.placemarks {
        let g = e.groups.get(&p.group).unwrap_or(&none);
        if g.hidden {
            continue;
        }
        let mut p = p.clone();
        if let Some(r) = g.rename.as_ref().filter(|r| !r.trim().is_empty()) {
            p.group = r.trim().to_string();
        }
        let st = &mut p.style;
        if let Some(c) = &g.color {
            let k = kml::to_kml_color(c);
            st.line_color = Some(k.clone());
            st.icon_color = Some(k.clone());
            if g.fill_color.is_none()
                && st
                    .fill_color
                    .as_ref()
                    .map(|f| kml::alpha(f) > 0.0)
                    .unwrap_or(true)
            {
                st.fill_color = Some(kml::with_alpha(&k, g.fill_opacity.unwrap_or(0.35)));
            }
        }
        if let Some(c) = &g.fill_color {
            st.fill_color = Some(kml::with_alpha(c, g.fill_opacity.unwrap_or(0.35)));
        } else if let (Some(o), Some(f)) = (g.fill_opacity, st.fill_color.clone()) {
            st.fill_color = Some(format!(
                "{:02x}{}",
                (o.clamp(0.0, 1.0) * 255.0).round() as u8,
                &f[2..]
            ));
        }
        if let Some(w) = g.width {
            st.width = Some(w);
        }
        if let Some(i) = &g.icon
            && let Some((_, href)) = ICONS.iter().find(|(n, _)| n == i)
        {
            st.icon_href = Some(href.to_string());
        }
        if let Some(s) = g.icon_scale {
            st.icon_scale = Some(s);
        }
        if let Some(show) = g.show_labels {
            st.label_scale = Some(if show { 0.8 } else { 0.0 });
        }
        if let Some(f) = &g.label_field
            && let Some(v) = p.fields.get(f)
        {
            p.name = v.clone();
        }
        for f in &e.drop_fields {
            p.fields.remove(f);
        }
        if e.drop_descriptions {
            p.description.clear();
        }
        if e.simplify_m > 0.0 {
            p.geom.simplify(e.simplify_m);
        }
        if !out.groups.contains(&p.group) {
            out.groups.push(p.group.clone());
        }
        out.placemarks.push(p);
    }
    rep.placemarks_out = out.placemarks.len();
    rep.vertices_out = out.placemarks.iter().map(|p| p.geom.vertices()).sum();
    rep.groups = out
        .groups
        .iter()
        .map(|g| {
            (
                g.clone(),
                out.placemarks.iter().filter(|p| &p.group == g).count(),
            )
        })
        .collect();
    (out, rep)
}

// ------------------------------------------------------------------ writing

/// Serialises a document. Groups become (nested) folders; identical styles are shared.
pub fn to_kml(doc: &Doc, decimals: usize, legend: Option<&Legend>) -> String {
    let mut style_ids: Vec<Style> = vec![];
    let mut styles = String::new();
    let mut id_of = |s: &Style| -> String {
        if let Some(i) = style_ids.iter().position(|x| x == s) {
            return format!("s{i}");
        }
        style_ids.push(s.clone());
        let id = format!("s{}", style_ids.len() - 1);
        styles += &s.to_kml(&id);
        id
    };
    // group -> placemark xml
    let mut body: BTreeMap<&str, String> = BTreeMap::new();
    for p in &doc.placemarks {
        let sid = id_of(&p.style);
        let mut x = format!("<Placemark><name>{}</name>", esc(&p.name));
        if !p.description.is_empty() {
            x += &format!("<description>{}</description>", esc(&p.description));
        }
        x += &format!("<styleUrl>#{sid}</styleUrl>");
        let fields: Vec<_> = p
            .fields
            .iter()
            .filter(|(k, _)| !k.starts_with('_') && !k.is_empty())
            .collect();
        if !fields.is_empty() {
            x += "<ExtendedData>";
            for (k, v) in fields {
                x += &format!("<Data name=\"{}\"><value>{}</value></Data>", esc(k), esc(v));
            }
            x += "</ExtendedData>";
        }
        x += &p.geom.to_kml(decimals);
        x += "</Placemark>\n";
        body.entry(p.group.as_str()).or_default().push_str(&x);
    }
    // Build nested folders from "A / B" paths, in group order.
    let mut out = String::new();
    let mut open: Vec<String> = vec![];
    for g in &doc.groups {
        let Some(content) = body.get(g.as_str()) else {
            continue;
        };
        let path: Vec<String> = if g == ROOT_GROUP {
            vec![]
        } else {
            g.split(" / ").map(|s| s.to_string()).collect()
        };
        let common = open.iter().zip(&path).take_while(|(a, b)| a == b).count();
        while open.len() > common {
            open.pop();
            out += "</Folder>\n";
        }
        for name in &path[common..] {
            out += &format!("<Folder><name>{}</name>\n", esc(name));
            open.push(name.clone());
        }
        out += content;
    }
    for _ in &open {
        out += "</Folder>\n";
    }
    let mut overlay = String::new();
    if let Some(l) = legend.filter(|l| !l.png_b64.is_empty()) {
        let (x, y, ox, oy) = match l.position.as_str() {
            "top-left" => (0.0, 1.0, 0.0, 1.0),
            "bottom-left" => (0.0, 0.0, 0.0, 0.0),
            "bottom-right" => (1.0, 0.0, 1.0, 0.0),
            _ => (1.0, 1.0, 1.0, 1.0),
        };
        overlay = format!(
            "<ScreenOverlay><name>{}</name><Icon><href>files/legend.png</href></Icon>\
<overlayXY x=\"{ox}\" y=\"{oy}\" xunits=\"fraction\" yunits=\"fraction\"/><screenXY x=\"{x}\" y=\"{y}\" xunits=\"fraction\" yunits=\"fraction\"/>\
<size x=\"0\" y=\"0\" xunits=\"pixels\" yunits=\"pixels\"/></ScreenOverlay>\n",
            esc(if l.title.is_empty() {
                "Legend"
            } else {
                &l.title
            })
        );
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document><name>{}</name>\n{styles}{overlay}{out}</Document></kml>\n",
        esc(&doc.name)
    )
}

/// KMZ bytes, including the legend image when present.
pub fn to_kmz(doc: &Doc, decimals: usize, legend: Option<&Legend>) -> Result<Vec<u8>> {
    use base64::Engine;
    let mut extra = vec![];
    if let Some(l) = legend.filter(|l| !l.png_b64.is_empty()) {
        let b64 = l.png_b64.split(',').next_back().unwrap_or("");
        extra.push((
            "files/legend.png".to_string(),
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .context("invalid legend image")?,
        ));
    }
    kml::kmz_bytes(&to_kml(doc, decimals, legend), &extra)
}

/// GeoJSON for the in-app viewer. Properties carry the fields plus `_group`,
/// `_name`, `_color`, `_fill`, `_fill_opacity`, `_width`, `_i` (placemark index).
pub fn to_geojson(doc: &Doc) -> Value {
    let feats: Vec<Value> = doc
        .placemarks
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut props = serde_json::to_value(&p.fields).unwrap_or(json!({}));
            let kind = p.geom.kind();
            props["_i"] = json!(i);
            props["_group"] = json!(p.group);
            props["_name"] = json!(p.name);
            props["_color"] = json!(p.style.main_hex(kind));
            props["_fill"] = json!(
                p.style
                    .fill_color
                    .as_deref()
                    .map(kml::to_hex)
                    .unwrap_or_else(|| p.style.main_hex(kind))
            );
            props["_fill_opacity"] = json!(
                p.style
                    .fill_color
                    .as_deref()
                    .map(kml::alpha)
                    .unwrap_or(0.35)
            );
            props["_width"] = json!(p.style.width.unwrap_or(2.0));
            json!({"type":"Feature","geometry":p.geom.to_geojson(),"properties":props})
        })
        .collect();
    json!({"type":"FeatureCollection","features":feats})
}

/// Summary of groups for the editor sidebar.
pub fn group_summary(doc: &Doc) -> Vec<Value> {
    doc.groups
        .iter()
        .map(|g| {
            let items: Vec<&Placemark> = doc.placemarks.iter().filter(|p| &p.group == g).collect();
            let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
            let mut fields: Vec<String> = vec![];
            for p in &items {
                *kinds.entry(p.geom.kind()).or_default() += 1;
                for k in p.fields.keys() {
                    if !k.starts_with('_') && !fields.contains(k) {
                        fields.push(k.clone());
                    }
                }
            }
            let first = items.first();
            let kind = kinds.iter().max_by_key(|x| x.1).map(|x| *x.0).unwrap_or("point");
            json!({
                "name": g,
                "count": items.len(),
                "kinds": kinds,
                "color": first.map(|p| p.style.main_hex(kind)).unwrap_or_default(),
                "width": first.and_then(|p| p.style.width).unwrap_or(2.0),
                "fill_opacity": first.and_then(|p| p.style.fill_color.as_deref().map(kml::alpha)).unwrap_or(0.35),
                "fields": fields,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r##"<?xml version="1.0"?><kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Net</name>
<Style id="red"><LineStyle><color>ff0000ff</color><width>3</width></LineStyle></Style>
<StyleMap id="m"><Pair><key>normal</key><styleUrl>#red</styleUrl></Pair><Pair><key>highlight</key><styleUrl>#red</styleUrl></Pair></StyleMap>
<Folder><name>Poles</name><Folder><name>Old</name>
<Placemark><name>P1</name><styleUrl>#m</styleUrl><ExtendedData><Data name="state"><value>bad</value></Data></ExtendedData><Point><coordinates>-46.6,-23.5,0</coordinates></Point></Placemark>
</Folder></Folder>
<Folder><name>Cables</name><Placemark><name>C1</name><Style><LineStyle><width>5</width></LineStyle></Style><styleUrl>#red</styleUrl>
<LineString><coordinates>-46.6,-23.5 -46.59999,-23.50001 -46.59998,-23.5 -46.5,-23.5</coordinates></LineString></Placemark></Folder>
<GroundOverlay><name>img</name></GroundOverlay>
</Document></kml>"##;

    #[test]
    fn parses_styles_groups_and_fields() {
        let d = parse(SAMPLE, "x").unwrap();
        assert_eq!(d.groups, vec!["Poles / Old", "Cables"]);
        assert_eq!(
            d.placemarks[0].style.line_color.as_deref(),
            Some("ff0000ff")
        );
        assert_eq!(
            d.placemarks[1].style.width,
            Some(5.0),
            "inline overrides shared"
        );
        assert_eq!(d.placemarks[0].fields["state"], "bad");
        assert_eq!(d.dropped["GroundOverlay"], 1);
    }

    #[test]
    fn edits_round_trip() {
        let d = parse(SAMPLE, "x").unwrap();
        let mut e = Edits {
            simplify_m: 5.0,
            ..Default::default()
        };
        e.groups.insert(
            "Cables".into(),
            GroupEdit {
                rename: Some("Fibre".into()),
                color: Some("#00ff00".into()),
                ..Default::default()
            },
        );
        e.groups.insert(
            "Poles / Old".into(),
            GroupEdit {
                hidden: true,
                ..Default::default()
            },
        );
        e.legend = Some(Legend {
            title: "Legend".into(),
            png_b64: "iVBORw0KGgo=".into(),
            position: "top-right".into(),
        });
        let (out, rep) = apply(&d, &e);
        assert_eq!(rep.placemarks_out, 1);
        assert!(rep.vertices_out < rep.vertices_in);
        let bytes = to_kmz(&out, 7, e.legend.as_ref()).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).unwrap();
        assert!(z.by_name("files/legend.png").is_ok());
        let back = parse(&kml::read_bytes(&bytes).unwrap(), "x").unwrap();
        assert_eq!(back.groups, vec!["Fibre"]);
        assert_eq!(
            back.placemarks[0].style.line_color.as_deref(),
            Some("ff00ff00")
        );
        assert!(kml::read_bytes(&bytes).unwrap().contains("ScreenOverlay"));
    }

    #[test]
    fn nested_folders_are_rebuilt() {
        let d = parse(SAMPLE, "x").unwrap();
        let back = parse(&to_kml(&d, 7, None), "x").unwrap();
        assert_eq!(back.groups, d.groups);
    }
}
