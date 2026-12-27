//! TOML 1.0 scalar validators (numbers, booleans, dates, and times).

pub(super) fn is_valid_toml_scalar(tok: &str) -> bool {
    matches!(tok, "true" | "false" | "inf" | "+inf" | "-inf" | "nan" | "+nan" | "-nan")
        || is_valid_number(tok)
        || is_valid_datetime_or_time(tok)
}

pub(super) fn looks_like_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_valid_number(tok: &str) -> bool {
    let unsigned = tok.strip_prefix(['+', '-']).unwrap_or(tok);
    let has_sign = unsigned.len() != tok.len();
    if let Some(hex) = unsigned.strip_prefix("0x") {
        return !has_sign && is_valid_digits(hex, |b| b.is_ascii_hexdigit());
    }
    if let Some(oct) = unsigned.strip_prefix("0o") {
        return !has_sign && is_valid_digits(oct, |b| matches!(b, b'0'..=b'7'));
    }
    if let Some(bin) = unsigned.strip_prefix("0b") {
        return !has_sign && is_valid_digits(bin, |b| matches!(b, b'0' | b'1'));
    }
    let (mantissa, exp) = match unsigned.find(['e', 'E']) {
        Some(i) => (&unsigned[..i], Some(&unsigned[i + 1..])),
        None => (unsigned, None),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mantissa, None),
    };
    if !is_valid_digits(int_part, |b| b.is_ascii_digit()) || (int_part.len() > 1 && int_part.starts_with('0')) {
        return false;
    }
    if let Some(frac) = frac_part {
        if !is_valid_digits(frac, |b| b.is_ascii_digit()) {
            return false;
        }
    }
    if let Some(e) = exp {
        if !is_valid_digits(e.strip_prefix(['+', '-']).unwrap_or(e), |b| b.is_ascii_digit()) {
            return false;
        }
    }
    true
}

fn is_valid_digits(s: &str, pred: impl Fn(u8) -> bool) -> bool {
    if s.is_empty() || s.starts_with('_') || s.ends_with('_') {
        return false;
    }
    let mut prev_underscore = false;
    for b in s.bytes() {
        if b == b'_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
        } else if pred(b) {
            prev_underscore = false;
        } else {
            return false;
        }
    }
    true
}

fn looks_like_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 8
        && b[2] == b':'
        && b[5] == b':'
        && [0, 1, 3, 4, 6, 7].into_iter().all(|i| b[i].is_ascii_digit())
        && (b.len() == 8 || (b[8] == b'.' && b.len() > 9 && b[9..].iter().all(|c| c.is_ascii_digit())))
}

fn is_valid_datetime_or_time(tok: &str) -> bool {
    if looks_like_date(tok) || looks_like_time(tok) {
        return true;
    }
    if tok.len() >= 19 && looks_like_date(&tok[..10]) && matches!(tok.as_bytes()[10], b'T' | b't' | b' ') {
        let rest = &tok[11..];
        let (time_part, offset_part) = if let Some(t) = rest.strip_suffix(['Z', 'z']) {
            (t, Some("Z"))
        } else if let Some(idx) = rest.rfind(['+', '-']) {
            (&rest[..idx], Some(&rest[idx..]))
        } else {
            (rest, None)
        };
        if !looks_like_time(time_part) {
            return false;
        }
        return match offset_part {
            None | Some("Z") => true,
            Some(off) => {
                off.len() == 6
                    && off.as_bytes()[3] == b':'
                    && [1, 2, 4, 5].into_iter().all(|i| off.as_bytes()[i].is_ascii_digit())
            }
        };
    }
    false
}
