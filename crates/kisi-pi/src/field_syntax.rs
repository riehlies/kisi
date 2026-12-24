//! Net names in the power fields (PI_REG, PI_LOAD, PI_SOURCE, PI_TARGET).
//!
//! A field value is split at separators (`;` `,` `=` `@` `>` and whitespace). A net name that
//! contains one of them – hierarchical names such as `/06 Peripherals/IMU_VDD` – is written in
//! double quotes: `"/06 Peripherals/IMU_VDD"`, also with a voltage (`"/Power/VDD CORE"@0.9V`)
//! or a value (`"/06 Peripherals/IMU_VDD"=0.9mA`). Separators inside quotes are part of the
//! name; values without quotes are read as before.

/// Split at any of `seps` outside double quotes; pieces are trimmed, empty pieces dropped.
pub fn split_unquoted<'a>(s: &'a str, seps: &[char]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && seps.contains(&c) {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
        }
    }
    out.push(&s[start..]);
    out.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// The entries of a field separated by `,` or `;` (`split_unquoted`), a decimal comma being none:
/// `+5V=1,5A, +3V3=2A` → `+5V=1,5A`, `+3V3=2A`. A comma is decimal between two digits, in an entry that has its
/// `=` already, when what follows it has none of its own (`+5V=1,3V3=2A` stays two entries).
pub fn items(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for part in split_unquoted(s, &[';']) {
        let base = part.as_ptr() as usize;
        let mut last: Option<(usize, usize)> = None; // the current entry in `part`
        for p in split_unquoted(part, &[',']) {
            let (a, b) = (p.as_ptr() as usize - base, p.as_ptr() as usize - base + p.len());
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            match last {
                Some((l0, l1))
                    if a == l1 + 1
                        && find_unquoted(&part[l0..l1], '=', true).is_some()
                        && find_unquoted(p, '=', true).is_none()
                        && digit(part[..l1].chars().next_back())
                        && digit(p.chars().next()) =>
                {
                    last = Some((l0, b));
                }
                _ => {
                    out.extend(last.map(|(x, y)| &part[x..y]));
                    last = Some((a, b));
                }
            }
        }
        out.extend(last.map(|(x, y)| &part[x..y]));
    }
    out
}

/// The `key=value` and word tokens of a field, separated by whitespace, `,` or `;` (a decimal comma: `items`; spaces
/// around `=` and before a unit do not count: `tight`).
pub fn values(s: &str) -> Vec<String> {
    tight(s).split_whitespace().flat_map(items).map(str::to_string).collect()
}

/// A unit written on its own, with an SI prefix or alone ("Ω", "mOhm", "MHz", "K/W", "m").
fn is_unit(w: &str) -> bool {
    let w = w.trim_end_matches([',', ';']).to_lowercase();
    let units = ["", "ω", "ohm", "ohms", "v", "a", "w", "h", "f", "hz", "°c", "c", "k/w", "c/w", "°c/w", "%"];
    let rest = w.strip_prefix(['p', 'n', 'u', 'µ', 'μ', 'm', 'k', 'g']);
    !w.is_empty() && (units.contains(&w.as_str()) || rest.is_some_and(|r| units.contains(&r)))
}

/// Whitespace-separated tokens, a quoted name being part of one token.
pub fn tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (None, false);
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if let Some(st) = start.take() {
                out.push(&s[st..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}

/// Without the whitespace around `=` and between a number and its unit, outside quotes: `+1V0 = 10 mOhm fmax = 50 MHz`
/// → `+1V0=10mOhm fmax=50MHz`.
pub fn tight(s: &str) -> String {
    let c: Vec<char> = s.trim().chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut quoted = false;
    for (i, &x) in c.iter().enumerate() {
        quoted ^= x == '"';
        if x.is_whitespace() && !quoted {
            let next = c[i..].iter().position(|y| !y.is_whitespace()).map_or(c.len(), |k| i + k);
            let word: String = c[next..].iter().take_while(|y| !y.is_whitespace()).collect();
            let number = out.rsplit(['=', ' ', '@']).next().is_some_and(|w| crate::quantity::number(w).is_some());
            if word.starts_with('=') || out.ends_with(['=', ' ']) || (is_unit(&word) && number) {
                continue;
            }
        }
        out.push(x);
    }
    out
}

/// Byte position of the first (`first`) or last `sep` outside quotes.
fn find_unquoted(s: &str, sep: char, first: bool) -> Option<usize> {
    let mut quoted = false;
    let mut found = None;
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && c == sep {
            if first {
                return Some(i);
            }
            found = Some(i);
        }
    }
    found
}

/// Split once at the first `sep` outside quotes (both sides trimmed).
pub fn split_once_unquoted(s: &str, sep: char) -> Option<(&str, &str)> {
    find_unquoted(s, sep, true).map(|i| (s[..i].trim(), s[i + sep.len_utf8()..].trim()))
}

/// Split once at the last `sep` outside quotes (both sides trimmed).
pub fn rsplit_once_unquoted(s: &str, sep: char) -> Option<(&str, &str)> {
    find_unquoted(s, sep, false).map(|i| (s[..i].trim(), s[i + sep.len_utf8()..].trim()))
}

/// Split a PI_REG entry at its arrow (`>`, `->` or `→`) outside quotes: (input side, output side).
pub fn split_arrow(s: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && (c == '>' || c == '→') {
            let lhs = &s[..i];
            let lhs = lhs.strip_suffix('-').filter(|_| c == '>').unwrap_or(lhs);
            return Some((lhs.trim(), s[i + c.len_utf8()..].trim()));
        }
    }
    None
}

/// A net name as written in a field, without its quotes (`"A B"` → `A B`, `A` → `A`).
pub fn unquote(s: &str) -> String {
    let t = s.trim();
    match t.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        Some(inner) if t.len() >= 2 => inner.to_string(),
        _ => t.to_string(),
    }
}

/// A rail as written in PI_REG: `NAME`, `NAME@1.8V`, `"NAME"` or `"NAME"@1.8V` → (name, voltage).
/// An `@` that is not followed by a voltage stays part of the name.
pub fn rail_token(t: &str) -> (String, Option<f64>) {
    if let Some((n, v)) = rsplit_once_unquoted(t, '@') {
        // "0.9V", "0.9", "900mV"
        let t = v.trim_end_matches(['V', 'v']);
        let (t, k) = t.strip_suffix('m').filter(|_| t.len() < v.len()).map_or((t, 1.0), |x| (x, 1e-3));
        if let Some(x) = crate::quantity::number(t) {
            return (unquote(n), Some(x * k));
        }
    }
    (unquote(t), None)
}

/// A net name for a field value: in quotes when it contains whitespace or a separator.
pub fn quote_name(n: &str) -> String {
    if n.chars().any(|c| c.is_whitespace() || matches!(c, '"' | ';' | ',' | '=' | '@' | '>' | '→')) {
        format!("\"{n}\"")
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(
            split_unquoted("A=1mA, \"/x y/B,C\"=2mA; D=3mA", &[',', ';']),
            vec!["A=1mA", "\"/x y/B,C\"=2mA", "D=3mA"]
        );
        assert_eq!(
            tokens("\"/06 Peripherals/IMU_VDD\"@3.3V  pass r=0.5"),
            vec!["\"/06 Peripherals/IMU_VDD\"@3.3V", "pass", "r=0.5"]
        );
        for (t, want) in [
            ("+5V=1,5A", vec!["+5V=1,5A"]),
            ("+5V=1,5A, +3V3=2A;+1V8=0,2A@L1", vec!["+5V=1,5A", "+3V3=2A", "+1V8=0,2A@L1"]),
            ("+5V=1,3V3=2A", vec!["+5V=1", "3V3=2A"]),
            ("+3V3,5V", vec!["+3V3", "5V"]),
            ("+5V=1A,5V", vec!["+5V=1A", "5V"]),
            ("\"/a,1 b\"=2,5mA", vec!["\"/a,1 b\"=2,5mA"]),
        ] {
            assert_eq!(items(t), want, "{t}");
        }
        assert_eq!(values("z100 = 600 Ω, rdc=0.15 Ω irated= 1 A"), ["z100=600Ω", "rdc=0.15Ω", "irated=1A"]);
        assert_eq!(values("rated=50 NPO c@3.3V=2.1 uF"), ["rated=50", "NPO", "c@3.3V=2.1uF"]);
        assert_eq!(values("esr=1,5m,esl=2n X5R;c=1u"), vec!["esr=1,5m", "esl=2n", "X5R", "c=1u"]);
        assert_eq!(tight("+3V3A  = 10 mOhm   fmax = 50 MHz"), "+3V3A=10mOhm fmax=50MHz");
        assert_eq!(tight("\"/P/A = 1 m\" = 5m FMAX=1M"), "\"/P/A = 1 m\"=5m FMAX=1M");
        assert_eq!(rail_token("N@nan"), ("N@nan".to_string(), None));
        assert_eq!(split_once_unquoted("\"a=b c\"=2mA@L1", '='), Some(("\"a=b c\"", "2mA@L1")));
        assert_eq!(split_arrow("+5V -> \"/P/a>b\" ldo"), Some(("+5V", "\"/P/a>b\" ldo")));
        assert_eq!(split_arrow("\"/a b/x\" → +3V3 pass"), Some(("\"/a b/x\"", "+3V3 pass")));
        assert_eq!(split_arrow("+12V input"), None);
        assert_eq!(rail_token("\"/06 Peripherals/IMU_VDD\""), ("/06 Peripherals/IMU_VDD".to_string(), None));
        assert_eq!(rail_token("\"/P/VDD CORE\"@0.9V"), ("/P/VDD CORE".to_string(), Some(0.9)));
        assert_eq!(tight("VBAT@3.7 V > +3V3 buck 90 % 3 A"), "VBAT@3.7V > +3V3 buck 90% 3A");
        assert_eq!(rail_token("VCORE@900mV"), ("VCORE".to_string(), Some(0.9)));
        assert_eq!(rail_token("N@5m"), ("N@5m".to_string(), None));
        assert_eq!(rail_token("VCORE@0,9V"), ("VCORE".to_string(), Some(0.9)));
        assert_eq!(rail_token("\"N@1\"@1.8V"), ("N@1".to_string(), Some(1.8)));
        assert_eq!(rail_token("U11-NC@P10"), ("U11-NC@P10".to_string(), None));
        assert_eq!(unquote("\""), "\"");
        assert_eq!(quote_name("/06 Peripherals/IMU_VDD"), "\"/06 Peripherals/IMU_VDD\"");
        assert_eq!(quote_name("IMU&MIC_3V3"), "IMU&MIC_3V3");
    }
}
