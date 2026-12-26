//! Engineering functions on plain values: Bessel functions, number bases, bits and units.

type Answer = Result<f64, &'static str>;

fn order(n: f64) -> Result<i32, &'static str> {
    let n = n.trunc();
    if (0.0..=1e6).contains(&n) {
        Ok(n as i32)
    } else {
        Err("#NUM!")
    }
}

pub(crate) fn bessel_j(x: f64, n: f64) -> Answer {
    Ok(libm::jn(order(n)?, x))
}

pub(crate) fn bessel_y(x: f64, n: f64) -> Answer {
    let n = order(n)?;
    if x <= 0.0 {
        return Err("#NUM!");
    }
    Ok(libm::yn(n, x))
}

/// The power series, whose terms are all of one sign.
pub(crate) fn bessel_i(x: f64, n: f64) -> Answer {
    let n = order(n)?;
    if x == 0.0 {
        return Ok(if n == 0 { 1.0 } else { 0.0 });
    }
    let half = x.abs() / 2.0;
    let mut term = (f64::from(n) * half.ln() - libm::lgamma(f64::from(n) + 1.0)).exp();
    let mut sum = term;
    for k in 1..100_000 {
        term *= half / f64::from(k) * (half / f64::from(k + n));
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    Ok(if x < 0.0 && n % 2 == 1 { -sum } else { sum })
}

/// The integral of `exp(-x cosh t) cosh(n t)` for the first two, which the trapezoid rule gets to
/// full precision, then the recurrence, which is stable going up.
pub(crate) fn bessel_k(x: f64, n: f64) -> Answer {
    let n = order(n)?;
    if x <= 0.0 {
        return Err("#NUM!");
    }
    const H: f64 = 1.0 / 32.0;
    let start = |n: f64| {
        let mut sum = 0.5 * (-x).exp();
        for i in 1..100_000 {
            let t = f64::from(i) * H;
            let term = (-x * t.cosh()).exp() * (n * t).cosh();
            sum += term;
            if term < sum * 1e-18 {
                break;
            }
        }
        sum * H
    };
    let (mut a, mut b) = (start(0.0), start(1.0));
    if n == 0 {
        return Ok(a);
    }
    for k in 1..n {
        (a, b) = (b, a + 2.0 * f64::from(k) / x * b);
    }
    Ok(b)
}

/// A binary, octal or hexadecimal number of up to ten digits, the first of which is its sign.
pub(crate) fn from_base(text: &str, base: u32) -> Answer {
    if text.len() > 10 {
        return Err("#NUM!");
    }
    if text.is_empty() {
        return Ok(0.0);
    }
    let n = i64::from_str_radix(text, base).ok().filter(|_| !text.starts_with(['+', '-'])).ok_or("#NUM!")?;
    let all = i64::from(base).pow(10);
    Ok(if n >= all / 2 { n - all } else { n } as f64)
}

/// The other way. A negative number takes ten digits, whatever `places` says.
pub(crate) fn to_base(n: f64, base: u32, places: Option<f64>) -> Result<String, &'static str> {
    let n = n.trunc();
    let all = i64::from(base).pow(10);
    let half = (all / 2) as f64;
    if n < -half || n >= half {
        return Err("#NUM!");
    }
    let mut left = if n < 0.0 { n as i64 + all } else { n as i64 };
    let mut digits = Vec::new();
    while left > 0 || digits.is_empty() {
        digits.push(char::from_digit((left % i64::from(base)) as u32, base).unwrap_or('0').to_ascii_uppercase());
        left /= i64::from(base);
    }
    if let Some(places) = places.map(f64::trunc) {
        if places <= 0.0 || places > 10.0 {
            return Err("#NUM!");
        }
        if n >= 0.0 {
            if digits.len() > places as usize {
                return Err("#NUM!");
            }
            digits.resize(places as usize, '0');
        }
    }
    Ok(digits.into_iter().rev().collect())
}

/// A number for the bit functions: whole, not negative and under 2^48.
pub(crate) fn bits(n: f64) -> Result<u64, &'static str> {
    if n < 0.0 || n.fract() != 0.0 || n >= 2f64.powi(48) {
        return Err("#NUM!");
    }
    Ok(n as u64)
}

pub(crate) fn shift_left(n: f64, by: f64) -> Answer {
    let n = bits(n)?;
    let by = by.trunc();
    if by.abs() > 53.0 {
        return Err("#NUM!");
    }
    let out = if by >= 0.0 { n as f64 * 2f64.powi(by as i32) } else { (n >> (-by as u32)) as f64 };
    if out >= 2f64.powi(48) {
        return Err("#NUM!");
    }
    Ok(out)
}

/// A kind of quantity, and how many of its base unit each of its units is.
type Units = (&'static [(&'static str, f64)], bool);

const POUND: f64 = 453.59237;
const INCH: f64 = 0.0254;
const FOOT: f64 = 0.3048;
const MILE: f64 = 1609.344;
const NAUTICAL: f64 = 1852.0;
/// A US survey foot.
const SURVEY: f64 = 1200.0 / 3937.0;
const LIGHT_YEAR: f64 = 9.4607304725808e15;
const PARSEC: f64 = 3.085_677_581_491_367e16;
const POINT: f64 = INCH / 72.0;
const PICA: f64 = INCH / 6.0;
const GALLON: f64 = 3.785411784;
const IMPERIAL: f64 = 4.54609;
const GRAVITY: f64 = 9.80665;
const CALORIE: f64 = 4.1868;
const BTU: f64 = 1055.05585262;

/// Whether each kind takes prefixes is in [`PREFIXED`], as only some of its units do.
const UNITS: &[Units] = &[
    // Grams.
    (
        &[
            ("g", 1.0),
            ("sg", 14593.902937206),
            ("lbm", POUND),
            ("u", 1.6605390666e-24),
            ("ozm", POUND / 16.0),
            ("grain", POUND / 7000.0),
            ("cwt", POUND * 100.0),
            ("shweight", POUND * 100.0),
            ("uk_cwt", POUND * 112.0),
            ("lcwt", POUND * 112.0),
            ("hweight", POUND * 112.0),
            ("stone", POUND * 14.0),
            ("ton", POUND * 2000.0),
            ("uk_ton", POUND * 2240.0),
            ("LTON", POUND * 2240.0),
            ("brton", POUND * 2240.0),
        ],
        false,
    ),
    // Metres.
    (
        &[
            ("m", 1.0),
            ("mi", MILE),
            ("Nmi", NAUTICAL),
            ("in", INCH),
            ("ft", FOOT),
            ("yd", 3.0 * FOOT),
            ("ang", 1e-10),
            ("ell", 45.0 * INCH),
            ("ly", LIGHT_YEAR),
            ("parsec", PARSEC),
            ("pc", PARSEC),
            ("Picapt", POINT),
            ("Pica", POINT),
            ("pica", PICA),
            ("survey_mi", 5280.0 * SURVEY),
        ],
        false,
    ),
    // Seconds.
    (
        &[("sec", 1.0), ("s", 1.0), ("yr", 31_557_600.0), ("day", 86_400.0), ("d", 86_400.0), ("hr", 3600.0), ("mn", 60.0), ("min", 60.0)],
        false,
    ),
    // Pascals.
    (
        &[
            ("Pa", 1.0),
            ("p", 1.0),
            ("atm", 101_325.0),
            ("at", 101_325.0),
            ("mmHg", 133.322),
            ("psi", 6894.757293168361),
            ("Torr", 101_325.0 / 760.0),
        ],
        false,
    ),
    // Newtons.
    (&[("N", 1.0), ("dyn", 1e-5), ("dy", 1e-5), ("lbf", 4.4482216152605), ("pond", GRAVITY / 1000.0)], false),
    // Joules.
    (
        &[
            ("J", 1.0),
            ("e", 1e-7),
            ("c", 4.184),
            ("cal", CALORIE),
            ("eV", 1.602176634e-19),
            ("ev", 1.602176634e-19),
            ("HPh", 2684519.537696173),
            ("hh", 2684519.537696173),
            ("Wh", 3600.0),
            ("wh", 3600.0),
            ("flb", 1.3558179483314),
            ("BTU", BTU),
            ("btu", BTU),
        ],
        false,
    ),
    // Watts.
    (&[("W", 1.0), ("w", 1.0), ("HP", 745.6998715822702), ("h", 745.6998715822702), ("PS", 735.49875)], false),
    // Teslas.
    (&[("T", 1.0), ("ga", 1e-4)], false),
    // Litres.
    (
        &[
            ("l", 1.0),
            ("L", 1.0),
            ("lt", 1.0),
            ("tsp", GALLON / 768.0),
            ("tspm", 0.005),
            ("tbs", GALLON / 256.0),
            ("oz", GALLON / 128.0),
            ("cup", GALLON / 16.0),
            ("pt", GALLON / 8.0),
            ("us_pt", GALLON / 8.0),
            ("uk_pt", IMPERIAL / 8.0),
            ("qt", GALLON / 4.0),
            ("uk_qt", IMPERIAL / 4.0),
            ("gal", GALLON),
            ("uk_gal", IMPERIAL),
            ("ang3", 1e-27),
            ("ang^3", 1e-27),
            ("barrel", GALLON * 42.0),
            ("bushel", 35.23907016688),
            ("ft3", 1000.0 * FOOT * FOOT * FOOT),
            ("ft^3", 1000.0 * FOOT * FOOT * FOOT),
            ("in3", 1000.0 * INCH * INCH * INCH),
            ("in^3", 1000.0 * INCH * INCH * INCH),
            ("ly3", 1000.0 * LIGHT_YEAR * LIGHT_YEAR * LIGHT_YEAR),
            ("ly^3", 1000.0 * LIGHT_YEAR * LIGHT_YEAR * LIGHT_YEAR),
            ("m3", 1000.0),
            ("m^3", 1000.0),
            ("mi3", 1000.0 * MILE * MILE * MILE),
            ("mi^3", 1000.0 * MILE * MILE * MILE),
            ("yd3", 27000.0 * FOOT * FOOT * FOOT),
            ("yd^3", 27000.0 * FOOT * FOOT * FOOT),
            ("Nmi3", 1000.0 * NAUTICAL * NAUTICAL * NAUTICAL),
            ("Nmi^3", 1000.0 * NAUTICAL * NAUTICAL * NAUTICAL),
            ("Picapt3", 1000.0 * POINT * POINT * POINT),
            ("Picapt^3", 1000.0 * POINT * POINT * POINT),
            ("Pica3", 1000.0 * POINT * POINT * POINT),
            ("Pica^3", 1000.0 * POINT * POINT * POINT),
            ("GRT", 100_000.0 * FOOT * FOOT * FOOT),
            ("regton", 100_000.0 * FOOT * FOOT * FOOT),
            ("MTON", 40_000.0 * FOOT * FOOT * FOOT),
        ],
        false,
    ),
    // Square metres.
    (
        &[
            ("m2", 1.0),
            ("m^2", 1.0),
            ("uk_acre", 4046.8564224),
            ("us_acre", 43560.0 * SURVEY * SURVEY),
            ("ang2", 1e-20),
            ("ang^2", 1e-20),
            ("ar", 100.0),
            ("ft2", FOOT * FOOT),
            ("ft^2", FOOT * FOOT),
            ("ha", 10_000.0),
            ("in2", INCH * INCH),
            ("in^2", INCH * INCH),
            ("ly2", LIGHT_YEAR * LIGHT_YEAR),
            ("ly^2", LIGHT_YEAR * LIGHT_YEAR),
            ("Morgen", 2500.0),
            ("mi2", MILE * MILE),
            ("mi^2", MILE * MILE),
            ("Nmi2", NAUTICAL * NAUTICAL),
            ("Nmi^2", NAUTICAL * NAUTICAL),
            ("Picapt2", POINT * POINT),
            ("Picapt^2", POINT * POINT),
            ("Pica2", POINT * POINT),
            ("Pica^2", POINT * POINT),
            ("yd2", 9.0 * FOOT * FOOT),
            ("yd^2", 9.0 * FOOT * FOOT),
        ],
        false,
    ),
    // Bits.
    (&[("bit", 1.0), ("byte", 8.0)], true),
    // Metres a second.
    (
        &[
            ("m/s", 1.0),
            ("m/sec", 1.0),
            ("m/h", 1.0 / 3600.0),
            ("m/hr", 1.0 / 3600.0),
            ("mph", MILE / 3600.0),
            ("kn", NAUTICAL / 3600.0),
            ("admkn", 6080.0 * FOOT / 3600.0),
        ],
        false,
    ),
];

/// The units that take a prefix such as `k`.
const PREFIXED: &[&str] = &[
    "g", "u", "m", "ang", "ly", "parsec", "pc", "sec", "s", "Pa", "p", "atm", "at", "mmHg", "N", "dyn", "dy", "pond", "J", "e", "c", "cal",
    "eV", "ev", "Wh", "wh", "W", "w", "T", "ga", "l", "L", "lt", "ang3", "ang^3", "m3", "m^3", "ang2", "ang^2", "ar", "m2", "m^2", "bit",
    "byte", "m/s", "m/sec", "m/h", "m/hr",
];

const PREFIXES: &[(&str, i32)] = &[
    ("Y", 24),
    ("Z", 21),
    ("E", 18),
    ("P", 15),
    ("T", 12),
    ("G", 9),
    ("M", 6),
    ("k", 3),
    ("h", 2),
    ("da", 1),
    ("e", 1),
    ("d", -1),
    ("c", -2),
    ("m", -3),
    ("u", -6),
    ("n", -9),
    ("p", -12),
    ("f", -15),
    ("a", -18),
    ("z", -21),
    ("y", -24),
];

const BINARY: &[(&str, i32)] = &[("Yi", 80), ("Zi", 70), ("Ei", 60), ("Pi", 50), ("Ti", 40), ("Gi", 30), ("Mi", 20), ("ki", 10)];

/// A unit's kind and how many of the kind's base unit it is.
fn unit(name: &str) -> Option<(usize, f64)> {
    let plain = |name: &str| {
        UNITS.iter().enumerate().find_map(|(kind, (units, _))| units.iter().find(|(n, _)| *n == name).map(|(_, size)| (kind, *size)))
    };
    if let Some(found) = plain(name) {
        return Some(found);
    }
    let taken = |prefix: &str| name.strip_prefix(prefix).filter(|rest| PREFIXED.contains(rest)).and_then(plain);
    for (prefix, power) in BINARY {
        if let Some((kind, size)) = taken(prefix).filter(|(kind, _)| UNITS[*kind].1) {
            return Some((kind, size * 2f64.powi(*power)));
        }
    }
    PREFIXES.iter().find_map(|(prefix, power)| {
        let (kind, size) = taken(prefix)?;
        // A square kilometre is a kilometre squared.
        let power = if name.ends_with('2') {
            power * 2
        } else if name.ends_with('3') {
            power * 3
        } else {
            *power
        };
        // Dividing by a power of ten, which is exact, keeps more digits than multiplying by its inverse.
        Some((kind, if power < 0 { size / 10f64.powi(-power) } else { size * 10f64.powi(power) }))
    })
}

/// A temperature's unit as kelvins: what to add, then what to multiply by.
fn temperature(name: &str) -> Option<(f64, f64)> {
    // Kelvins take prefixes.
    let kelvins = PREFIXES.iter().find(|(prefix, _)| name.strip_prefix(prefix).is_some_and(|rest| matches!(rest, "K" | "kel")));
    if let Some((_, power)) = kelvins {
        return Some((0.0, 10f64.powi(*power)));
    }
    Some(match name {
        "C" | "cel" => (273.15, 1.0),
        "F" | "fah" => (459.67, 5.0 / 9.0),
        "K" | "kel" => (0.0, 1.0),
        "Rank" => (0.0, 5.0 / 9.0),
        "Reau" => (218.52, 1.25),
        _ => return None,
    })
}

pub(crate) fn convert(n: f64, from: &str, to: &str) -> Answer {
    if let (Some((add, times)), Some((take, per))) = (temperature(from), temperature(to)) {
        if from == to {
            return Ok(n);
        }
        return Ok((n + add) * times / per - take);
    }
    let ((kind, size), (other, per)) = (unit(from).ok_or("#N/A")?, unit(to).ok_or("#N/A")?);
    if kind != other {
        return Err("#N/A");
    }
    Ok(if size == per { n } else { n * (size / per) })
}

/// What a euro was in each currency it replaced, and how many decimals the currency is worked out
/// and shown to.
const EURO: &[(&str, f64, i32)] = &[
    ("EUR", 1.0, 2),
    ("BEF", 40.3399, 0),
    ("LUF", 40.3399, 0),
    ("DEM", 1.95583, 2),
    ("ESP", 166.386, 0),
    ("FRF", 6.55957, 2),
    ("IEP", 0.787564, 2),
    ("ITL", 1936.27, 0),
    ("NLG", 2.20371, 2),
    ("ATS", 13.7603, 2),
    ("PTE", 200.482, 0),
    ("FIM", 5.94573, 2),
    ("GRD", 340.75, 0),
    ("SIT", 239.64, 2),
];

pub(crate) fn euro(n: f64, from: &str, to: &str, full: bool, digits: Option<f64>) -> Answer {
    let find = |code: &str| EURO.iter().find(|c| c.0.eq_ignore_ascii_case(code)).ok_or("#VALUE!");
    let ((from, from_rate, _), (to, to_rate, decimals)) = (find(from)?, find(to)?);
    if digits.is_some_and(|d| d < 3.0) {
        return Err("#VALUE!");
    }
    if from == to {
        return Ok(n);
    }
    let mut euros = n / from_rate;
    if let Some(digits) = digits.filter(|_| *from != "EUR") {
        euros = crate::eval::round(euros, digits.trunc().min(300.0) as i32);
    }
    let out = euros * to_rate;
    Ok(if full { out } else { crate::eval::round(out, *decimals) })
}
