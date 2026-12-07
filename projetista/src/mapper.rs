// SPDX-License-Identifier: GPL-3.0-or-later
//! Rule-based KMZ mapper: sorts and colours placemarks into folders according
//! to conditions on their fields (ExtendedData), name, folder and table.
//!
//! Rules file (JSON):
//! ```json
//! { "first_match": true, "keep_unmatched": true,
//!   "rules": [
//!     { "name": "Critical poles", "color": "#FF0000", "label": "ID",
//!       "if": { "all": [ {"field": "_table", "equals": "poles"},
//!                        {"any": [ {"field": "state", "in": ["bad","critical"]},
//!                                  {"field": "height", "gt": 12} ]} ] } } ] }
//! ```
//! Operators: equals, not_equals, in, not_in, contains, starts_with, gt, lt,
//! gte, lte, empty (true/false), regex. Combinators: all, any, not.
//! Special fields: `_name`, `_folder`, `_path`, `_table`, `_description`.
//! The Portuguese keys of earlier versions (regras, se, e, ou, igual, …) are
//! still accepted.

use crate::kml;
use crate::kmz::{Doc, Placemark, Style};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub struct RuleSet {
    #[serde(alias = "regras")]
    pub rules: Vec<Rule>,
    /// Put placemarks that match no rule into an "Unmatched" folder.
    #[serde(default = "yes", alias = "manter_resto")]
    pub keep_unmatched: bool,
    /// Each placemark goes only into the first rule it matches.
    #[serde(default, alias = "primeira_regra")]
    pub first_match: bool,
}
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub struct Rule {
    #[serde(alias = "nome")]
    pub name: String,
    #[serde(alias = "cor")]
    pub color: Option<String>,
    /// Field used as the placemark label in the output.
    #[serde(alias = "rotulo")]
    pub label: Option<String>,
    #[serde(rename = "if", alias = "se")]
    pub condition: Value,
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn number(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok()
}

fn canonical(key: &str) -> &str {
    match key {
        "e" => "all",
        "ou" => "any",
        "nao" | "não" => "not",
        "campo" => "field",
        "igual" => "equals",
        "diferente" => "not_equals",
        "em" => "in",
        "fora" => "not_in",
        "contem" => "contains",
        "comeca" => "starts_with",
        "maior" => "gt",
        "menor" => "lt",
        "maior_igual" => "gte",
        "menor_igual" => "lte",
        "vazio" => "empty",
        other => other,
    }
}

fn field_alias(f: &str) -> &str {
    match f {
        "_nome" => "_name",
        "_pasta" => "_folder",
        "_tabela" => "_table",
        "_descricao" => "_description",
        other => other,
    }
}

fn num_eq(val: &str, target: &Value) -> bool {
    matches!((number(val), target.as_f64()), (Some(a), Some(b)) if (a - b).abs() < 1e-9)
}

/// Evaluates a condition. Text comparison ignores case and surrounding spaces.
pub fn eval(c: &Value, fields: &BTreeMap<String, String>) -> Result<bool> {
    let obj = c.as_object().context("a condition must be a JSON object")?;
    let get = |k: &str| {
        obj.iter()
            .find(|(key, _)| canonical(key) == k)
            .map(|(_, v)| v)
    };
    if let Some(v) = get("all") {
        for x in v.as_array().context("\"all\" expects a list")? {
            if !eval(x, fields)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if let Some(v) = get("any") {
        for x in v.as_array().context("\"any\" expects a list")? {
            if eval(x, fields)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    if let Some(v) = get("not") {
        return Ok(!eval(v, fields)?);
    }
    let field = field_alias(
        get("field")
            .and_then(|v| v.as_str())
            .context("condition without \"field\"")?,
    );
    let value = fields.get(field).or_else(|| {
        fields
            .iter()
            .find(|(k, _)| norm(k) == norm(field))
            .map(|(_, v)| v)
    });
    let val = value.map(|s| s.as_str()).unwrap_or("");
    for (op, target) in obj.iter().filter(|(k, _)| canonical(k) != "field") {
        let ok = match canonical(op) {
            "equals" => norm(val) == norm(&as_text(target)) || num_eq(val, target),
            "not_equals" => !(norm(val) == norm(&as_text(target)) || num_eq(val, target)),
            o @ ("in" | "not_in") => {
                let list = target.as_array().context("\"in\" expects a list")?;
                let inside = list
                    .iter()
                    .any(|a| norm(val) == norm(&as_text(a)) || num_eq(val, a));
                if o == "in" { inside } else { !inside }
            }
            "contains" => norm(val).contains(&norm(&as_text(target))),
            "starts_with" => norm(val).starts_with(&norm(&as_text(target))),
            o @ ("gt" | "lt" | "gte" | "lte") => {
                let (Some(a), Some(b)) = (
                    number(val),
                    target.as_f64().or_else(|| number(&as_text(target))),
                ) else {
                    return Ok(false);
                };
                match o {
                    "gt" => a > b,
                    "lt" => a < b,
                    "gte" => a >= b,
                    _ => a <= b,
                }
            }
            "empty" => val.trim().is_empty() == target.as_bool().unwrap_or(true),
            "regex" => regex::Regex::new(&as_text(target))?.is_match(val),
            other => bail!("unknown operator: {other}"),
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

pub const UNMATCHED: &str = "Unmatched";

/// Returns a new document with one group per rule (plus "Unmatched").
pub fn map(doc: &Doc, rules: &RuleSet) -> Result<(Doc, Vec<(String, usize)>)> {
    let mut out = Doc {
        name: doc.name.clone(),
        ..Default::default()
    };
    let mut used = vec![false; doc.placemarks.len()];
    let all_fields: Vec<_> = doc.placemarks.iter().map(|p| p.rule_fields()).collect();
    let mut counts = vec![];
    for r in &rules.rules {
        let color = kml::to_kml_color(
            r.color
                .as_deref()
                .unwrap_or(&kml::to_hex(&kml::color_for(&r.name))),
        );
        let style = Style::for_color(&color);
        let mut n = 0;
        for (i, p) in doc.placemarks.iter().enumerate() {
            if rules.first_match && used[i] {
                continue;
            }
            if eval(&r.condition, &all_fields[i]).with_context(|| format!("rule \"{}\"", r.name))? {
                used[i] = true;
                n += 1;
                let name = r
                    .label
                    .as_ref()
                    .and_then(|c| p.fields.get(c))
                    .cloned()
                    .unwrap_or_else(|| p.name.clone());
                out.placemarks.push(Placemark {
                    name,
                    group: r.name.clone(),
                    style: style.clone(),
                    ..p.clone()
                });
            }
        }
        out.groups.push(r.name.clone());
        counts.push((r.name.clone(), n));
    }
    if rules.keep_unmatched {
        let style = Style::for_color("ff9e9e9e");
        let rest: Vec<Placemark> = doc
            .placemarks
            .iter()
            .enumerate()
            .filter(|(i, _)| !used[*i])
            .map(|(_, p)| Placemark {
                group: UNMATCHED.into(),
                style: style.clone(),
                ..p.clone()
            })
            .collect();
        counts.push((UNMATCHED.into(), rest.len()));
        out.groups.push(UNMATCHED.into());
        out.placemarks.extend(rest);
    }
    Ok((out, counts))
}

/// Field names and up to 40 sample values, for the rule builder.
pub fn field_samples(doc: &Doc) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in &doc.placemarks {
        for (k, v) in p.rule_fields() {
            if k == "_description" {
                continue;
            }
            let list = out.entry(k).or_default();
            if list.len() < 40 && !v.is_empty() && !list.contains(&v) {
                list.push(v);
            }
        }
    }
    out.values_mut().for_each(|v| v.sort());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fields() -> BTreeMap<String, String> {
        [("_table", "poles"), ("State", "Bad"), ("height", "11,5")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }
    #[test]
    fn english_conditions() {
        let c = fields();
        let r = json!({"all":[{"field":"_table","equals":"POLES"},{"any":[{"field":"state","in":["bad","critical"]},{"field":"height","gt":12}]}]});
        assert!(eval(&r, &c).unwrap());
        assert!(!eval(&json!({"field":"height","gt":12}), &c).unwrap());
        assert!(eval(&json!({"not":{"field":"state","equals":"good"}}), &c).unwrap());
    }
    #[test]
    fn portuguese_aliases_still_work() {
        let c = fields();
        let r = json!({"e":[{"campo":"_tabela","igual":"postes2"}]});
        assert!(!eval(&r, &c).unwrap());
        assert!(
            eval(
                &json!({"ou":[{"campo":"estado","vazio":true},{"campo":"altura","menor":12}]}),
                &c
            )
            .unwrap()
        );
        let set: RuleSet = serde_json::from_value(
            json!({"regras":[{"nome":"x","se":{"campo":"a","igual":1}}],"primeira_regra":true}),
        )
        .unwrap();
        assert!(set.first_match && set.keep_unmatched);
    }
}
