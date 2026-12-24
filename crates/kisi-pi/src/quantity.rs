//! Numbers typed in the power fields: one reading for all of them.
//!
//! A value is finite and lies in its key's range (`Range`); a decimal comma counts as a point (`1,5A`).
//! "nan", "inf" and anything else that is no number is not readable – never a value that reaches a solver.
//! A key whose value is not readable is ignored; the reader says which text it was and what is used instead
//! (`problem`), and `kisi config-check` makes that an error.

/// A plain number (`0.5`, `0,5`, `1.2e-5`): finite.
pub fn number(s: &str) -> Option<f64> {
    let t = s.trim().replace(',', ".");
    t.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// What a value may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Range {
    /// above 0
    Positive,
    /// 0 or above
    NotNegative,
    /// a share above 0, at most 1 (100 %)
    Share,
    Any,
}

impl Range {
    pub fn holds(self, x: f64) -> bool {
        x.is_finite()
            && match self {
                Range::Positive => x > 0.0,
                Range::NotNegative => x >= 0.0,
                Range::Share => x > 0.0 && x <= 1.0,
                Range::Any => true,
            }
    }
    fn text(self) -> &'static str {
        match self {
            Range::Positive => "above 0",
            Range::NotNegative => "0 or above",
            Range::Share => "above 0 and at most 100 %",
            Range::Any => "a number",
        }
    }
}

/// `x`, read from the text `v` of `key`, if it is a number in its range; else why not.
pub fn in_range(key: &str, v: &str, x: Option<f64>, r: Range) -> Result<f64, String> {
    match x {
        Some(x) if r.holds(x) => Ok(x),
        Some(_) => Err(format!("{key} '{v}' out of range ({})", r.text())),
        None => Err(format!("{key} '{v}' not readable")),
    }
}

/// A key left out because of its value, and what stands in for it.
pub fn problem(why: &str, instead: &str) -> String {
    format!("{why} – ignored: {instead}")
}

/// A current: "3A", "500mA", "12.5uA", "0.5".
pub fn amps(s: &str) -> Option<f64> {
    let t = s.trim().trim_end_matches(['A', 'a']).trim_end();
    let (n, m) = if let Some(x) = t.strip_suffix('m') {
        (x, 1e-3)
    } else if let Some(x) = t.strip_suffix(['u', 'µ', 'μ']) {
        (x, 1e-6)
    } else if let Some(x) = t.strip_suffix(['k', 'K']) {
        (x, 1e3)
    } else {
        (t, 1.0)
    };
    number(n).map(|v| v * m)
}

/// An efficiency as a share: "90%", "90" (above 1: percent), "0.9".
pub fn efficiency(s: &str) -> Option<f64> {
    let t = s.trim();
    match t.strip_suffix('%') {
        Some(p) => number(p).map(|x| x / 100.0),
        None => number(t).map(|x| if x > 1.0 { x / 100.0 } else { x }),
    }
}

/// Number with an SI prefix and an optional unit: "5m", "0.45nH", "6.3V", "2.2u", "50MHz", "10mOhm".
pub fn si(s: &str) -> Option<f64> {
    let t = s.trim().replace(',', ".").replace(['µ', 'μ'], "u");
    let lower = t.to_ascii_lowercase();
    let mut body = t.as_str();
    for unit in ["ohm", "Ω", "hz", "f", "h", "v", "a"] {
        if lower.ends_with(unit) && body.len() > unit.len() {
            let cut = body.len() - unit.len();
            if body.is_char_boundary(cut) {
                body = &body[..cut];
            }
            break;
        }
    }
    let body = body.trim();
    let (num, mult) = match body.chars().last()? {
        'p' => (&body[..body.len() - 1], 1e-12),
        'n' => (&body[..body.len() - 1], 1e-9),
        'u' => (&body[..body.len() - 1], 1e-6),
        'm' => (&body[..body.len() - 1], 1e-3),
        'k' | 'K' => (&body[..body.len() - 1], 1e3),
        'M' => (&body[..body.len() - 1], 1e6),
        'G' => (&body[..body.len() - 1], 1e9),
        _ => (body, 1.0),
    };
    number(num).map(|v| v * mult)
}

/// Resistance from a text: "0R", "4R7", "49.9R", "2k2", "2K2", "1k", "4M7", "10", "0.05", "10mR", "1m5", "0 Ohm".
/// `M` is mega and `m` milli (10M is a pull-up, 10m a shunt); `r`, `k` and the unit read the same in either case.
pub fn parse_resistance(v: &str) -> Option<f64> {
    let t: String = v.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace(',', ".");
    let low = t.to_ascii_lowercase();
    let unit = ["ohms", "ohm", "Ω", "Ω"].into_iter().find(|u| low.ends_with(u)).map_or(0, str::len);
    let t = &t[..t.len() - unit];
    // the letter is the decimal point and the multiplier ("4R7", "2k2", "4M7"); an R behind a prefix is the
    // unit ("10mR")
    let mult = |c: char| match c {
        'r' | 'R' => Some(1.0),
        'k' | 'K' => Some(1e3),
        'M' => Some(1e6),
        'm' => Some(1e-3),
        _ => None,
    };
    let x = match t.char_indices().find_map(|(i, c)| mult(c).map(|m| (i, m))) {
        Some((i, m)) => {
            let (a, b) = (&t[..i], &t[i + 1..]);
            let b = if m == 1.0 { b } else { b.strip_suffix(['r', 'R']).unwrap_or(b) };
            if !b.chars().all(|c| c.is_ascii_digit()) || (a.is_empty() && b.is_empty()) {
                return None;
            }
            let a = if a.is_empty() { "0" } else { a };
            let num = if b.is_empty() { a.to_string() } else { format!("{a}.{b}") };
            number(&num).map(|x| x * m)
        }
        None => number(t),
    };
    x.filter(|x| x.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No text is a value that is not a finite number.
    #[test]
    fn finite_or_nothing() {
        for t in ["nan", "NaN", "inf", "-inf", "infinity", "1e999", "", "-", "x", "nanA", "infA", "nanm", "1.2.3"] {
            assert_eq!(
                (number(t), si(t), amps(t), efficiency(t), parse_resistance(t)),
                (None, None, None, None, None),
                "{t}"
            );
        }
        assert_eq!(
            (amps("1,5A"), amps("500mA"), amps("2u"), amps("0.5")),
            (Some(1.5), Some(0.5), Some(2e-6), Some(0.5))
        );
        assert_eq!(
            (efficiency("90%"), efficiency("90"), efficiency("0,9"), efficiency("9O%")),
            (Some(0.9), Some(0.9), Some(0.9), None)
        );
        assert_eq!(
            in_range("eff", "900%", efficiency("900%"), Range::Share).unwrap_err(),
            "eff '900%' out of range (above 0 and at most 100 %)"
        );
        assert_eq!(in_range("iq", "x", amps("x"), Range::NotNegative).unwrap_err(), "iq 'x' not readable");
        assert!(in_range("r", "0", parse_resistance("0"), Range::NotNegative) == Ok(0.0));
    }
}
