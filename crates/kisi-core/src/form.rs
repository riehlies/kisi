//! The small fields of the "Prepare PCB" forms: one value inside a power field (the current of a rail in PI_LOAD, the
//! `rdc=` of a PI_SERIES, …) read and written by the rules of the fields' readers. What a user types there is stored
//! as one readable token; a plain number has the unit of its column (`Column`), and the form shows it with the unit.

use crate::board::Board;
use crate::field_syntax as fs;
use crate::pdn_ic::{read_pi_cap, read_pi_series};
use serde_json::{json, Value};

/// How a column reads a plain number and shows a value.
struct Column {
    /// other names of the key in the field
    alias: &'static [&'static str],
    /// the unit of its values
    unit: &'static str,
    /// what a plain number means where that is not `unit` itself ("mA": `5` → `5mA`); else its head names the unit
    plain: &'static str,
}

fn column(name: &str, key: &str) -> Column {
    let c = |alias, unit, plain| Column { alias, unit, plain };
    match (name, key) {
        ("PI_LOAD", _) => c(&[], "A", "mA"),
        ("PI_CAP", "rated") => c(&["rated", "v", "vr"], "V", "V"),
        ("PI_CAP", "esr") => c(&[], "Ω", "m"),
        ("PI_CAP", "esl") => c(&[], "H", "nH"),
        ("PI_SERIES", "rdc") => c(&["rdc", "r", "dcr"], "Ω", ""),
        ("PI_SERIES", "z100") => c(&[], "Ω", ""),
        ("PI_SERIES", "irated") => c(&[], "A", "A"),
        ("PI_THERMAL", "tj_max") => c(&[], "°C", ""),
        ("PI_THERMAL", _) => c(&[], "K/W", ""),
        _ => c(&[], "", ""),
    }
}

const PREFIX: [char; 9] = ['p', 'n', 'u', 'µ', 'μ', 'm', 'k', 'K', 'M'];

/// The unit off the end of a value; the fields' readers take Ω, K/W and °C without it.
fn bare(c: &Column, t: &str) -> (String, bool) {
    let units: &[&str] = match c.unit {
        "Ω" => &["ohms", "ohm", "ω"],
        "K/W" => &["°c/w", "k/w", "c/w"],
        "°C" => &["°c", "c"],
        _ => &[],
    };
    let low = t.to_lowercase();
    match units.iter().find(|u| low.ends_with(*u)) {
        Some(u) => (t.chars().take(t.chars().count() - u.chars().count()).collect(), true),
        None => (t.to_string(), false),
    }
}

/// A typed value as it is stored: no spaces, a decimal point, a plain number with the column's unit. Text that is no
/// number with a unit stays (the check names it).
fn typed(c: &Column, text: &str) -> String {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace(',', ".");
    let (t, unit) = bare(c, &t);
    let number = |t: &str| crate::quantity::number(t).is_some();
    if number(&t) {
        let zero = crate::quantity::number(&t) == Some(0.0) && c.unit == "A";
        return format!(
            "{t}{}",
            if unit {
                ""
            } else if zero {
                "A"
            } else {
                c.plain
            }
        );
    }
    // "5m" for 5 mA: some readers want the unit
    match t.strip_suffix(PREFIX) {
        Some(n) if number(n) && matches!(c.unit, "A" | "V" | "H") => t + c.unit,
        _ => t,
    }
}

/// A stored value as the form shows it: "5mA" → "5 mA", "100m" in a column of Ω → "100 mΩ"; a plain number alone only
/// where the column's head names its unit.
fn shown(c: &Column, v: &str) -> String {
    let (v, _) = bare(c, v);
    let n = v.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-'))).unwrap_or(v.len());
    let (num, rest) = v.split_at(n);
    let mut r = rest.chars();
    match (num.is_empty(), r.next(), r.next()) {
        (true, ..) => v,
        (_, None, _) if c.plain.is_empty() => v,
        (_, None, _) => format!("{num} {}", c.unit),
        (_, Some(p), None) if PREFIX.contains(&p) => format!("{num} {p}{}", c.unit),
        // "4R7", "4.5e-10"
        _ if rest.chars().any(|c| c.is_ascii_digit()) => v,
        _ => format!("{num} {rest}"),
    }
}

/// One value of a field: `{"now": as shown, "at": load point}` and with `set` the field with it (`value`; an empty text takes
/// it out) – `name` the field, `key` the rail (PI_LOAD) or the key ("diel": the dielectric of PI_CAP).
pub fn edit(board: &Board, name: &str, refdes: &str, value: &str, key: &str, set: Option<&str>) -> Value {
    let col = column(name, key);
    let set = set.map(|s| typed(&col, s));
    if name == "PI_LOAD" {
        return load(board, refdes, value, key, set, &col);
    }
    let mut toks = fs::values(value);
    let is = |t: &str| match t.split_once('=') {
        Some((k, _)) => {
            let k = k.to_ascii_lowercase();
            k == key || col.alias.contains(&k.as_str())
        }
        None => key == "diel" && read_pi_cap(t).0.dielectric.is_some(),
    };
    let val = |t: &str| t.split_once('=').map_or(t, |x| x.1).to_string();
    let now = toks.iter().rev().find(|t| is(t)).map(|t| shown(&col, &val(t))).unwrap_or_default();
    let Some(set) = set else { return json!({"now": now}) };
    // the key once, where it stood; pieces of a value that was typed with spaces go
    let i = toks.iter().position(|t| is(t)).unwrap_or(toks.len());
    let stray = |t: &str| {
        !t.contains('=')
            && match name {
                "PI_CAP" => !read_pi_cap(t).1.is_empty(),
                "PI_SERIES" => !read_pi_series(t).1.is_empty(),
                _ => true,
            }
    };
    let before = toks[..i].iter().filter(|t| !stray(t)).count();
    toks.retain(|t| !is(t) && !stray(t));
    if !set.is_empty() {
        toks.insert(before, if key == "diel" { set.clone() } else { format!("{key}={set}") });
    }
    json!({"now": if set.is_empty() { String::new() } else { shown(&col, &set) }, "value": toks.join(" ")})
}

/// `edit` for the current of a rail in PI_LOAD.
fn load(board: &Board, refdes: &str, value: &str, rail: &str, set: Option<String>, col: &Column) -> Value {
    let want = crate::pi::resolve_net(board, rail, &[refdes]).ok();
    let mut items: Vec<String> = fs::items(value).into_iter().map(str::to_string).collect();
    let split = |item: &str| {
        let (n, q) = fs::split_once_unquoted(item, '=').unwrap_or((item, ""));
        let (q, at) = q.split_once('@').map_or((q.trim(), ""), |(q, a)| (q.trim(), a.trim()));
        (fs::unquote(n), q.to_string(), at.to_string())
    };
    let nets = |item: &str| -> Vec<u32> {
        let (n, _, at) = split(item);
        let parts: Vec<&str> = at.split(['/', '+']).map(str::trim).chain([refdes]).collect();
        crate::pi::resolve_net(board, &n, &parts).map_or_else(|_| crate::pi::nets_named(board, &n), |n| vec![n])
    };
    // the entry of this rail, else one whose name also fits others: the edit gives it the name it needs
    let one = |item: &String| want.is_some_and(|w| nets(item) == [w]);
    let maybe = |item: &String| want.is_some_and(|w| nets(item).contains(&w));
    let i = items.iter().position(one).or_else(|| items.iter().position(maybe).filter(|_| set.is_some()));
    let old = i.map(|i| split(&items[i]));
    let now = old.as_ref().map(|o| shown(col, &o.1.replace(' ', ""))).unwrap_or_default();
    let at = old.as_ref().map(|o| o.2.clone()).unwrap_or_default();
    let Some(set) = set else { return json!({"now": now, "at": at}) };
    let to = if at.is_empty() { String::new() } else { format!("@{at}") };
    let clear = i.is_some_and(|i| one(&items[i]));
    let named = old.map(|o| o.0).filter(|_| clear).unwrap_or_else(|| rail.to_string());
    let new = (!set.is_empty()).then(|| format!("{}={set}{to}", fs::quote_name(&named)));
    match (i, new) {
        (Some(i), Some(t)) => items[i] = t,
        (Some(i), None) => {
            items.remove(i);
        }
        (None, t) => items.extend(t),
    }
    json!({"now": if set.is_empty() { String::new() } else { shown(col, &set) }, "at": at, "value": items.join(", ")})
}

/// The power fields that the board file itself has: `[{ref, name, value}]`.
pub fn board_fields(board: &Board) -> Value {
    let known = |k: &&str| crate::config::KNOWN_FIELDS.iter().any(|n| n.eq_ignore_ascii_case(k));
    let of = |f: &crate::board::Footprint| -> Vec<Value> {
        f.props
            .iter()
            .filter(|(k, v)| known(&k.as_str()) && !v.trim().is_empty())
            .map(|(k, v)| json!({"ref": f.reference, "name": k.to_ascii_uppercase(), "value": v.trim()}))
            .collect()
    };
    json!(board.footprints.iter().flat_map(of).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        let nets = ["+5V", "+3V3", "/A/VDD", "/B/VDD", "/P/A B"];
        let pads: String = nets
            .iter()
            .enumerate()
            .map(|(i, n)| {
                format!("(pad \"{i}\" smd rect (at 0 {}) (size 1 1) (layers \"F.Cu\") (net {} \"{n}\"))", 2 * i, i + 1)
            })
            .collect();
        let list: String = nets.iter().enumerate().map(|(i, n)| format!("(net {} \"{n}\")", i + 1)).collect();
        crate::load_pcb(&format!(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew") (layers (0 "F.Cu" signal) (31 "B.Cu" signal)) (net 0 "") {list}
  (footprint "U" (layer "F.Cu") (at 0 0) (property "Reference" "U1") (property "pi_load" "+5V=1A") (property "MPN" "x") {pads}))"#
        ))
        .unwrap()
    }

    /// A typed current is what the field shows: a plain number mA; the list keeps its other entries.
    #[test]
    fn load_currents() {
        let b = board();
        let e = |v: &str, rail: &str, t: &str| {
            let r = edit(&b, "PI_LOAD", "U1", v, rail, Some(t));
            let v2 = r["value"].as_str().unwrap().to_string();
            // what is shown after the edit is what a new reading shows, and typing it again changes nothing
            assert_eq!(edit(&b, "PI_LOAD", "U1", &v2, rail, None)["now"], r["now"], "{v2}");
            let again = edit(&b, "PI_LOAD", "U1", &v2, rail, r["now"].as_str());
            assert_eq!(again["value"], r["value"]);
            (v2, r["now"].as_str().unwrap().to_string())
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        for (t, stored, shown) in [
            ("5", "5mA", "5 mA"),
            (" 118 mA ", "118mA", "118 mA"),
            ("1,5", "1.5mA", "1.5 mA"),
            ("0.08A", "0.08A", "0.08 A"),
            ("2 W", "2W", "2 W"),
            ("0", "0A", "0 A"),
            ("300 µA", "300µA", "300 µA"),
            ("5m", "5mA", "5 mA"),
            ("much", "much", "much"),
        ] {
            assert_eq!(e("", "+3V3", t), s(&format!("+3V3={stored}"), shown), "{t}");
        }
        assert_eq!(e("+5V=1,5A, +3V3=2A", "+3V3", "1A"), s("+5V=1,5A, +3V3=1A", "1 A"));
        assert_eq!(e("+5V=60mA@L1/L2; +3V3=2A", "+5V", "70"), s("+5V=70mA@L1/L2, +3V3=2A", "70 mA"));
        assert_eq!(e("+5V=1A, +3V3=2A", "+5V", ""), s("+3V3=2A", ""));
        assert_eq!(e("", "/P/A B", "1"), s("\"/P/A B\"=1mA", "1 mA"));
        // two rails with one last part; the ambiguous old entry gets the name of the first one typed
        assert_eq!(e("/A/VDD=1mA", "/B/VDD", "2"), s("/A/VDD=1mA, /B/VDD=2mA", "2 mA"));
        assert_eq!(edit(&b, "PI_LOAD", "U1", "VDD=1mA", "/B/VDD", None)["now"], "");
        assert_eq!(e("VDD=1mA", "/B/VDD", "2"), s("/B/VDD=2mA", "2 mA"));
    }

    #[test]
    fn keys() {
        let b = board();
        let e = |n: &str, v: &str, k: &str, t: &str| {
            let r = edit(&b, n, "U1", v, k, Some(t));
            let v2 = r["value"].as_str().unwrap().to_string();
            assert_eq!(edit(&b, n, "U1", &v2, k, None)["now"], r["now"], "{v2}");
            assert_eq!(edit(&b, n, "U1", &v2, k, r["now"].as_str())["value"], r["value"]);
            (v2, r["now"].as_str().unwrap().to_string())
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(e("PI_SERIES", "", "z100", "600 Ω"), s("z100=600", "600"));
        assert_eq!(e("PI_SERIES", "z100=600,rdc=0.15", "rdc", "0,2 "), s("z100=600 rdc=0.2", "0.2"));
        assert_eq!(
            e("PI_SERIES", "z100=600 r=0.15 irated=1A", "rdc", "100 mOhm"),
            s("z100=600 rdc=100m irated=1A", "100 mΩ")
        );
        assert_eq!(e("PI_SERIES", "z100=600", "irated", "1.5"), s("z100=600 irated=1.5A", "1.5 A"));
        // a value damaged by an earlier version ("600 Ω" stored with its space) is whole again after an edit
        assert_eq!(e("PI_SERIES", "z100=600 Ω rdc=0.1", "z100", "600"), s("z100=600 rdc=0.1", "600"));
        assert_eq!(e("PI_SERIES", "z100=600 x rdc=0.1", "rdc", "0.2"), s("z100=600 rdc=0.2", "0.2"));
        assert_eq!(e("PI_SERIES", "z100=600 rdc=0.1", "z100", ""), s("rdc=0.1", ""));
        assert_eq!(e("PI_CAP", "X5R", "rated", "10"), s("X5R rated=10V", "10 V"));
        assert_eq!(e("PI_CAP", "vr=16V X5R", "rated", "6,3 V"), s("rated=6.3V X5R", "6.3 V"));
        assert_eq!(e("PI_CAP", "rated=10V", "esr", "5"), s("rated=10V esr=5m", "5 mΩ"));
        assert_eq!(e("PI_CAP", "rated=10V", "esl", "0.45"), s("rated=10V esl=0.45nH", "0.45 nH"));
        assert_eq!(e("PI_CAP", "", "esr", "0.005 Ω"), s("esr=0.005", "0.005 Ω"));
        let now = |n: &str, v: &str, k: &str| edit(&b, n, "U1", v, k, None)["now"].as_str().unwrap().to_string();
        // values of a file, which no column's unit stands for
        assert_eq!((now("PI_CAP", "esl=0.45n", "esl"), now("PI_CAP", "esr=0.005", "esr")), s("0.45 nH", "0.005 Ω"));
        assert_eq!((now("PI_LOAD", "+5V=0.5", "+5V"), now("PI_SERIES", "irated=2", "irated")), s("0.5 A", "2 A"));
        assert_eq!((now("PI_SERIES", "dcr=4R7", "rdc"), now("PI_SERIES", "dcr=50mOhm", "rdc")), s("4R7", "50 mΩ"));
        assert_eq!(e("PI_CAP", "rated=10V X5R esr=5m", "diel", "X7R"), s("rated=10V X7R esr=5m", "X7R"));
        assert_eq!(e("PI_THERMAL", "theta_jb=17", "theta_jc", "53,6 K/W"), s("theta_jb=17 theta_jc=53.6", "53.6"));
        assert_eq!(e("PI_THERMAL", "", "tj_max", "125 °C"), s("tj_max=125", "125"));
        for (n, v) in [("PI_SERIES", "z100=600 rdc=100m irated=1.5A"), ("PI_CAP", "rated=6.3V X5R esr=5m esl=0.45nH")] {
            let bad = if n == "PI_CAP" { read_pi_cap(v).1 } else { read_pi_series(v).1 };
            assert!(bad.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn fields_of_the_board_file() {
        assert_eq!(board_fields(&board()), json!([{"ref": "U1", "name": "PI_LOAD", "value": "+5V=1A"}]));
    }
}
