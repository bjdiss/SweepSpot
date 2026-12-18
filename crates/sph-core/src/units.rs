//! Length units for display and input: metric (metres / centimetres) or imperial (feet and
//! inches). Everything is stored and computed in metres; this only changes how lengths are
//! written and read, so switching back and forth never loses or rounds a stored value.

use std::sync::atomic::{AtomicBool, Ordering};

const M_PER_IN: f64 = 0.0254;
const IN_PER_FT: f64 = 12.0;

static IMPERIAL: AtomicBool = AtomicBool::new(false);

/// Use feet and inches (`true`) or metres (`false`) for every length the app writes.
pub fn set_imperial(on: bool) {
    IMPERIAL.store(on, Ordering::Relaxed);
}

pub fn imperial() -> bool {
    IMPERIAL.load(Ordering::Relaxed)
}

/// A length for labels and text: "2.35 m" or "7′ 9″".
pub fn len(m: f64) -> String {
    len_in(m, imperial())
}

fn len_in(m: f64, imperial: bool) -> String {
    if imperial {
        ft_in(m)
    } else {
        format!("{m:.2} m")
    }
}

/// A short length, such as a difference or a gap: "12 cm" or "4.7″".
pub fn short(m: f64) -> String {
    short_in(m, imperial())
}

fn short_in(m: f64, imperial: bool) -> String {
    if imperial {
        let inches = m / M_PER_IN;
        if inches.abs() < 10.0 {
            format!("{inches:.1}″")
        } else {
            format!("{inches:.0}″")
        }
    } else {
        format!("{:.0} cm", m * 100.0)
    }
}

/// Feet and whole inches, e.g. 2.35 → "7′ 9″" (or "9″" under a foot).
pub fn ft_in(m: f64) -> String {
    let neg = m < 0.0;
    let total_in = (m.abs() / M_PER_IN).round() as i64;
    let (ft, inch) = (total_in / 12, total_in % 12);
    let sign = if neg && total_in > 0 { "−" } else { "" };
    if ft == 0 {
        format!("{sign}{inch}″")
    } else {
        format!("{sign}{ft}′ {inch}″")
    }
}

/// A length for an edit field (no unit word in metric, it sits next to the field): "2.35" or
/// "7′ 8.5″" (half-inch steps, so typing back what is shown changes the value by < 7 mm). A
/// negative length starts with "-" in both units ("-0.30", "-1′ 0″").
pub fn field(m: f64) -> String {
    field_in(m, imperial())
}

fn field_in(m: f64, imperial: bool) -> String {
    if imperial {
        let half_in = (m.abs() / M_PER_IN * 2.0).round() as i64;
        let sign = if m < 0.0 && half_in > 0 { "-" } else { "" };
        let ft = half_in / 24;
        let rem = (half_in % 24) as f64 / 2.0;
        if rem.fract() == 0.0 {
            format!("{sign}{ft}′ {rem:.0}″")
        } else {
            format!("{sign}{ft}′ {rem:.1}″")
        }
    } else {
        format!("{m:.2}")
    }
}

/// Unit word shown next to an edit field: "m" or "ft".
pub fn field_unit() -> &'static str {
    if imperial() {
        "ft"
    } else {
        "m"
    }
}

/// Parse a plain arithmetic expression (no length units), e.g. `"45 / 2"`, `"(10 + 5) * 1.5"`,
/// `"1,2 + 0,3"`. Supports `+`, `-`, `*`, `/`, parentheses, unicode `×`/`÷`/`−`, and `,` decimals.
pub fn eval_number(text: &str) -> Option<f64> {
    let cleaned = normalize_expr_text(text);
    if cleaned.is_empty() {
        return None;
    }
    let tokens = tokenize(&cleaned)?;
    if tokens.is_empty() {
        return None;
    }
    let mut p = Parser { tokens: &tokens, pos: 0, imperial: false, allow_units: false };
    let val = p.parse_expr()?;
    if p.pos != tokens.len() || val.is_length || !val.value.is_finite() {
        return None;
    }
    Some(val.value)
}

/// Parse what was typed in a length field, in the current units, to metres.
///
/// Supports explicit units (`m`, `cm`, `mm`, `ft`/`'`, `in`/`"`), compound imperial (`7′ 8.5″`,
/// `7 ft 8 in`, `7 8`) and metric (`1m 20cm`), and arithmetic expressions (`1.2 / 2`,
/// `(4.5 - 0.9) / 2`, `90cm / 2`, `4.5 - 90cm`, `7' 8" / 2`).
/// A number with an explicit unit is read in that unit whatever the current units are.
pub fn parse(text: &str) -> Option<f64> {
    parse_in(text, imperial())
}

#[derive(Clone, Copy, Debug)]
struct EvalVal {
    value: f64,
    /// `true` when already converted to metres from an explicit unit (or compound ft+in).
    is_length: bool,
}

#[derive(Clone, Debug)]
enum Token {
    Num(f64, String),
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
}

fn normalize_expr_text(text: &str) -> String {
    text.trim()
        .replace(',', ".")
        .to_lowercase()
        .replace(['′', '’'], "'")
        .replace(['″', '”', '“'], "\"")
        .replace("''", "\"")
        .replace('×', "*")
        .replace('÷', "/")
        .replace(['−', '–', '—'], "-")
}

fn tokenize(t: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut chars = t.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c.is_ascii_digit() || c == '.' {
            let mut num = String::new();
            let mut saw_dot = false;
            while let Some(&d) = chars.peek() {
                if d.is_ascii_digit() {
                    num.push(d);
                    chars.next();
                } else if d == '.' && !saw_dot {
                    saw_dot = true;
                    num.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            let v = num.parse::<f64>().ok()?;
            while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
                chars.next();
            }
            let mut unit = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_alphabetic() || d == '\'' || d == '"' {
                    unit.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(Token::Num(v, unit));
        } else {
            chars.next();
            out.push(match c {
                '+' => Token::Plus,
                '-' => Token::Minus,
                '*' => Token::Star,
                '/' => Token::Slash,
                '(' => Token::LParen,
                ')' => Token::RParen,
                _ => return None,
            });
        }
    }
    Some(out)
}

fn unit_to_m(unit: &str) -> Option<f64> {
    match unit {
        "m" | "meter" | "meters" | "metre" | "metres" => Some(1.0),
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some(0.01),
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Some(0.001),
        "'" | "ft" | "foot" | "feet" => Some(IN_PER_FT * M_PER_IN),
        "\"" | "in" | "inch" | "inches" => Some(M_PER_IN),
        _ => None,
    }
}

fn is_feet_unit(u: &str) -> bool {
    matches!(u, "'" | "ft" | "foot" | "feet")
}

fn is_inch_unit(u: &str) -> bool {
    matches!(u, "\"" | "in" | "inch" | "inches")
}

fn is_metre_unit(u: &str) -> bool {
    matches!(u, "m" | "meter" | "meters" | "metre" | "metres")
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    imperial: bool,
    allow_units: bool,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn default_unit_factor(&self) -> f64 {
        if self.imperial {
            IN_PER_FT * M_PER_IN
        } else {
            1.0
        }
    }

    fn parse_expr(&mut self) -> Option<EvalVal> {
        let mut left = self.parse_term()?;
        while let Some(tok) = self.peek() {
            let is_add = match tok {
                Token::Plus => true,
                Token::Minus => false,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_term()?;
            let sign = if is_add { 1.0 } else { -1.0 };
            left = match (left.is_length, right.is_length) {
                (false, false) => EvalVal { value: left.value + sign * right.value, is_length: false },
                (true, true) => EvalVal { value: left.value + sign * right.value, is_length: true },
                (true, false) => {
                    EvalVal { value: left.value + sign * (right.value * self.default_unit_factor()), is_length: true }
                }
                (false, true) => {
                    EvalVal { value: (left.value * self.default_unit_factor()) + sign * right.value, is_length: true }
                }
            };
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<EvalVal> {
        let mut left = self.parse_unary()?;
        while let Some(tok) = self.peek() {
            let is_mul = match tok {
                Token::Star => true,
                Token::Slash => false,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = if is_mul {
                // Disallow length * length (area), allow length * scalar and scalar * scalar.
                if left.is_length && right.is_length {
                    return None;
                }
                EvalVal { value: left.value * right.value, is_length: left.is_length || right.is_length }
            } else {
                if right.value.abs() < 1e-15 {
                    return None;
                }
                match (left.is_length, right.is_length) {
                    (false, false) => EvalVal { value: left.value / right.value, is_length: false },
                    (true, false) => EvalVal { value: left.value / right.value, is_length: true },
                    (true, true) => EvalVal { value: left.value / right.value, is_length: false },
                    (false, true) => return None,
                }
            };
        }
        Some(left)
    }

    fn parse_unary(&mut self) -> Option<EvalVal> {
        match self.peek() {
            Some(Token::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(Token::Minus) => {
                self.pos += 1;
                let v = self.parse_unary()?;
                Some(EvalVal { value: -v.value, is_length: v.is_length })
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<EvalVal> {
        match self.peek()? {
            Token::LParen => {
                self.pos += 1;
                let v = self.parse_expr()?;
                match self.peek() {
                    Some(Token::RParen) => {
                        self.pos += 1;
                        Some(v)
                    }
                    _ => None,
                }
            }
            Token::Num(a, ua) => {
                let a = *a;
                let ua = ua.as_str();
                self.pos += 1;
                if !self.allow_units {
                    if !ua.is_empty() {
                        return None;
                    }
                    return Some(EvalVal { value: a, is_length: false });
                }

                // Compound feet + inches ("7' 8.5\"", "7 ft 8", "7 8" in imperial) or "1m 20cm" / "1m 20".
                if let Some(Token::Num(b, ub)) = self.peek() {
                    let b = *b;
                    let ub = ub.as_str();
                    if is_feet_unit(ua) && (ub.is_empty() || is_inch_unit(ub)) {
                        self.pos += 1;
                        let m = a * IN_PER_FT * M_PER_IN + b * M_PER_IN;
                        return Some(EvalVal { value: m, is_length: true });
                    }
                    if self.imperial && ua.is_empty() && (ub.is_empty() || is_inch_unit(ub)) {
                        self.pos += 1;
                        let m = a * IN_PER_FT * M_PER_IN + b * M_PER_IN;
                        return Some(EvalVal { value: m, is_length: true });
                    }
                    if is_metre_unit(ua) && (ub.is_empty() || ub == "cm" || ub == "mm") {
                        self.pos += 1;
                        let b_factor = if ub.is_empty() { 0.01 } else { unit_to_m(ub)? };
                        return Some(EvalVal { value: a + b * b_factor, is_length: true });
                    }
                }

                if ua.is_empty() {
                    Some(EvalVal { value: a, is_length: false })
                } else {
                    let factor = unit_to_m(ua)?;
                    Some(EvalVal { value: a * factor, is_length: true })
                }
            }
            _ => None,
        }
    }
}

fn parse_eval_in(text: &str, imperial: bool) -> Option<EvalVal> {
    let t = normalize_expr_text(text);
    if t.is_empty() {
        return None;
    }
    let tokens = tokenize(&t)?;
    if tokens.is_empty() {
        return None;
    }
    let mut p = Parser { tokens: &tokens, pos: 0, imperial, allow_units: true };
    let val = p.parse_expr()?;
    if p.pos != tokens.len() || !val.value.is_finite() {
        return None;
    }
    Some(val)
}

fn parse_in(text: &str, imperial: bool) -> Option<f64> {
    let val = parse_eval_in(text, imperial)?;
    let m = if val.is_length {
        val.value
    } else if imperial {
        val.value * IN_PER_FT * M_PER_IN
    } else {
        val.value
    };
    m.is_finite().then_some(m)
}

/// `text` as typed in a field that was showing `current` (metres): `current` itself when the
/// text is still exactly what the field showed (so an untouched, rounded field never moves
/// anything), else the parsed value.
pub fn parse_field(text: &str, current: f64) -> Option<f64> {
    parse_field_in(text, current, imperial())
}

fn parse_field_in(text: &str, current: f64, imperial: bool) -> Option<f64> {
    if text.trim() == field_in(current, imperial) {
        Some(current)
    } else {
        parse_in(text, imperial)
    }
}

/// Parse a typed length field within `[min_m, max_m]` (metres), supporting arithmetic expressions,
/// explicit units, and smart unit fallback when the user omits the smaller unit:
/// - In metric: a bare value `v > max_m` (with `v >= 10`) that fits when interpreted as
///   centimetres (`v * 0.01`) is converted automatically (e.g. `90` → `0.90 m`, `450` → `4.50 m`).
/// - In imperial: a bare value `v` whose feet value exceeds `max_m` (with `v >= 6`) that fits
///   when interpreted as inches (`v * 0.0254`) is converted automatically (e.g. `36` → `3′ 0″`).
pub fn parse_field_range(text: &str, current: f64, min_m: f64, max_m: f64) -> Option<f64> {
    parse_field_range_in(text, current, min_m, max_m, imperial())
}

/// [`parse_field_range`] with the unit system given instead of taken from the setting.
pub fn parse_field_range_in(text: &str, current: f64, min_m: f64, max_m: f64, imperial: bool) -> Option<f64> {
    if text.trim() == field_in(current, imperial) {
        return (current.is_finite() && (min_m..=max_m).contains(&current)).then_some(current);
    }
    let val = parse_eval_in(text, imperial)?;
    let in_range = |m: f64| m.is_finite() && (min_m..=max_m).contains(&m);
    if val.is_length {
        return in_range(val.value).then_some(val.value);
    }
    let primary_m = if imperial { val.value * IN_PER_FT * M_PER_IN } else { val.value };
    if in_range(primary_m) {
        return Some(primary_m);
    }
    // Smart fallback: user typed cm in a metric field or inches in an imperial field without writing the unit.
    if imperial {
        if primary_m > max_m && val.value >= 6.0 {
            let as_in = val.value * M_PER_IN;
            if in_range(as_in) {
                return Some(as_in);
            }
        }
    } else if primary_m > max_m && val.value >= 10.0 {
        let as_cm = val.value * 0.01;
        if in_range(as_cm) {
            return Some(as_cm);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_metric() {
        let m = false;
        assert_eq!(len_in(2.345, m), "2.35 m");
        assert_eq!(short_in(0.123, m), "12 cm");
        assert_eq!(field_in(4.5, m), "4.50");
        assert_eq!(parse_in("4.5", m), Some(4.5));
        assert_eq!(parse_in("4,5 m", m), Some(4.5));
        assert!((parse_in("235 cm", m).unwrap() - 2.35).abs() < 1e-12);
        assert!((parse_in("8 ft", m).unwrap() - 2.4384).abs() < 1e-9);
        assert_eq!(parse_in("abc", m), None);
        assert_eq!(parse_field_in("4.50", 4.4987, m), Some(4.4987));
    }

    #[test]
    fn formats_and_parses_imperial() {
        let i = true;
        assert_eq!(len_in(2.35, i), "7′ 9″");
        assert_eq!(len_in(0.2, i), "8″");
        assert_eq!(field_in(2.35, i), "7′ 8.5″");
        assert_eq!(field_in(0.3048, i), "1′ 0″");
        for s in ["7' 8.5\"", "7′ 8.5″", "7 ft 8.5 in", "7 8.5", "92.5 in", "92.5\""] {
            assert!((parse_in(s, i).unwrap() - 92.5 * 0.0254).abs() < 1e-9, "{s}");
        }
        assert!((parse_in("7.5", i).unwrap() - 7.5 * 0.3048).abs() < 1e-9);
        assert!((parse_in("2.3 m", i).unwrap() - 2.3).abs() < 1e-12);
        // An untouched field gives the exact stored value back, not the rounded one.
        assert_eq!(parse_field_in(&field_in(2.3456, i), 2.3456, i), Some(2.3456));
        assert_eq!(short_in(0.05, i), "2.0″");
        // A negative length keeps its sign and reads back as typed.
        assert_eq!(field_in(-0.3048, i), "-1′ 0″");
        assert_eq!(field_in(-0.29, i), "-0′ 11.5″");
        assert_eq!(field_in(-0.15, i), "-0′ 6″");
        assert_eq!(field_in(-0.001, i), "0′ 0″");
        for m in [-0.3048, -0.15, -2.35] {
            assert!((parse_in(&field_in(m, i), i).unwrap() - m).abs() < 0.0064, "{m}");
            assert_eq!(parse_field_range_in(&field_in(m, i), m, -3.0, 3.0, i), Some(m));
        }
        assert!((parse_in("-1′ 6″", i).unwrap() + 18.0 * M_PER_IN).abs() < 1e-9);
    }

    #[test]
    fn evaluates_expressions_and_mixed_units() {
        let m = false;
        let i = true;
        // Arithmetic in plain numbers
        assert!((eval_number("1.2/2").unwrap() - 0.6).abs() < 1e-12);
        assert!((eval_number("(4.5 - 1.2) / 2").unwrap() - 1.65).abs() < 1e-12);
        assert!((eval_number("2 + 3 * 4").unwrap() - 14.0).abs() < 1e-12);
        assert!((eval_number("1,2 + 0,8").unwrap() - 2.0).abs() < 1e-12);
        assert_eq!(eval_number("1 / 0"), None);
        assert_eq!(eval_number("90cm"), None);

        // Length expressions in metric
        assert!((parse_in("1.2/2", m).unwrap() - 0.6).abs() < 1e-12);
        assert!((parse_in("90cm", m).unwrap() - 0.9).abs() < 1e-12);
        assert!((parse_in("90cm / 2", m).unwrap() - 0.45).abs() < 1e-12);
        assert!((parse_in("4.5 - 90cm", m).unwrap() - 3.6).abs() < 1e-12);
        assert!((parse_in("2m + 35cm", m).unwrap() - 2.35).abs() < 1e-12);
        assert!((parse_in("1m 20cm", m).unwrap() - 1.2).abs() < 1e-12);
        assert!((parse_in("36in", m).unwrap() - 36.0 * M_PER_IN).abs() < 1e-9);
        assert!((parse_in("36in / 2", m).unwrap() - 18.0 * M_PER_IN).abs() < 1e-9);

        // Length expressions in imperial
        assert!((parse_in("7' 8\" / 2", i).unwrap() - 46.0 * M_PER_IN).abs() < 1e-9);
        assert!((parse_in("12 - 6in", i).unwrap() - 11.5 * 12.0 * M_PER_IN).abs() < 1e-9);
        assert!((parse_in("(10 + 2) / 2", i).unwrap() - 6.0 * 12.0 * M_PER_IN).abs() < 1e-9);
        assert!((parse_in("90cm", i).unwrap() - 0.9).abs() < 1e-12);
    }

    #[test]
    fn smart_cm_and_inch_fallback_in_range() {
        let m = false;
        let i = true;
        // Metric: typing "90" in a 0..4.5 m field -> 0.90 m (90 cm)
        assert!((parse_field_range_in("90", 1.0, 0.0, 4.5, m).unwrap() - 0.9).abs() < 1e-12);
        // Metric: typing "180 / 2" -> 90 -> 0.90 m
        assert!((parse_field_range_in("180 / 2", 1.0, 0.0, 4.5, m).unwrap() - 0.9).abs() < 1e-12);
        // Metric: typing "450" in room width (1.5..15.0 m) -> 4.50 m
        assert!((parse_field_range_in("450", 4.0, 1.5, 15.0, m).unwrap() - 4.5).abs() < 1e-12);
        // Metric: typing "5" slightly past a 4.5 m wall does NOT silently become 5 cm
        assert_eq!(parse_field_range_in("5", 1.0, 0.0, 4.5, m), None);
        // Explicit "90m" is NOT silently converted to cm
        assert_eq!(parse_field_range_in("90m", 1.0, 0.0, 4.5, m), None);

        // Imperial: typing "36" in a 0..2.6 m (8.5 ft) height field -> 36 in = 0.9144 m
        assert!((parse_field_range_in("36", 1.0, 0.0, 2.6, i).unwrap() - 36.0 * M_PER_IN).abs() < 1e-9);
        // Imperial: typing "90" in a 0..4.5 m (14.8 ft) field -> 90 in = 2.286 m
        assert!((parse_field_range_in("90", 1.0, 0.0, 4.5, i).unwrap() - 90.0 * M_PER_IN).abs() < 1e-9);
        // Imperial: typing "180" in room width (1.5..15 m) -> 180 in = 15 ft = 4.572 m
        assert!((parse_field_range_in("180", 4.0, 1.5, 15.0, i).unwrap() - 180.0 * M_PER_IN).abs() < 1e-9);
        // Imperial: explicit "36ft" out of range is NOT silently converted to inches
        assert_eq!(parse_field_range_in("36ft", 1.0, 0.0, 2.6, i), None);
    }
}
