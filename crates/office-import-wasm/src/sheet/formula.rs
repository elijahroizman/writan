//! Formulas: Excel's older files keep them as tokens in the order they're worked out ([MS-XLS] 2.2.2,
//! [MS-XLSB] 2.2.2), and here they're written out again as text.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use office_legacy::records::{u16_at, u32_at, Bytes};

use super::book::{error, Area, Column, COLS, LONGEST_FORMULA, ROWS};
use super::write::number;

/// The most all formulas of a file may come to: one shared by a million cells is a million texts.
pub const ALL: usize = 48 << 20;
/// How deep functions may nest in Excel.
const DEEPEST: u8 = 64;

/// Which files the tokens are from: those with 16,384 rows (Excel 2 to 95), 65,536, or a million.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grid {
    /// The BIFF version, 2 to 5.
    Old(u8),
    Biff8,
    Xlsb,
}

/// What relative references count from.
#[derive(Clone, Copy, PartialEq)]
pub enum From {
    /// They're places, except in a formula several cells share.
    Cell,
    /// They count from the cell that uses the name, which a new file says as if that were A1.
    Name,
    /// They count from the first cell the rule is for.
    Rule,
}

/// Which sheets a reference to another one means.
#[derive(Clone, Copy)]
pub enum Sheets {
    /// A place in the workbook's list of them.
    Listed(u16),
    /// Excel 5's: which file (this one when it's negative), and its first and last sheet.
    Old(i16, u16, u16),
}

pub enum Prefix {
    /// `'My sheet'!`.
    Is(String),
    /// The sheet was deleted.
    Gone,
}

pub trait Refs {
    /// The name with this number, as it is in the new file.
    fn name(&self, n: u32) -> Option<String>;
    /// A name or function of another file or an add-in.
    fn outside_name(&self, sheets: Sheets, n: u32) -> Option<String>;
    fn sheets(&self, sheets: Sheets) -> Option<Prefix>;
    /// A table's part, `Table1[Region]`.
    fn table(&self, _list: u32, _columns: Option<(u16, u16)>, _rows: u8) -> Option<String> {
        None
    }
    /// Text in the file's code page.
    fn text(&self, bytes: &[u8]) -> String;
}

/// Worksheet functions by number, with how many arguments they have where it's always the same
/// ([MS-XLS] 2.5.198.17, [MS-XLSB] 2.5.98.10). Those only macros can use aren't here.
const FUNCTIONS: &str = "\
     0 COUNT; 1 IF; 2 ISNA 1; 3 ISERROR 1; 4 SUM; 5 AVERAGE; 6 MIN; 7 MAX; 8 ROW; 9 COLUMN; 10 NA 0; 11 NPV; 12 STDEV; 13 DOLLAR; 14 \
     FIXED; 15 SIN 1; 16 COS 1; 17 TAN 1; 18 ATAN 1; 19 PI 0; 20 SQRT 1; 21 EXP 1; 22 LN 1; 23 LOG10 1; 24 ABS 1; 25 INT 1; 26 SIGN \
     1; 27 ROUND 2; 28 LOOKUP; 29 INDEX; 30 REPT 2; 31 MID 3; 32 LEN 1; 33 VALUE 1; 34 TRUE 0; 35 FALSE 0; 36 AND; 37 OR; 38 NOT 1; \
     39 MOD 2; 40 DCOUNT 3; 41 DSUM 3; 42 DAVERAGE 3; 43 DMIN 3; 44 DMAX 3; 45 DSTDEV 3; 46 VAR; 47 DVAR 3; 48 TEXT 2; 49 LINEST; 50 \
     TREND; 51 LOGEST; 52 GROWTH; 56 PV; 57 FV; 58 NPER; 59 PMT; 60 RATE; 61 MIRR 3; 62 IRR; 63 RAND 0; 64 MATCH; 65 DATE 3; 66 TIME \
     3; 67 DAY 1; 68 MONTH 1; 69 YEAR 1; 70 WEEKDAY; 71 HOUR 1; 72 MINUTE 1; 73 SECOND 1; 74 NOW 0; 75 AREAS 1; 76 ROWS 1; 77 COLUMNS \
     1; 78 OFFSET; 82 SEARCH; 83 TRANSPOSE 1; 86 TYPE 1; 97 ATAN2 2; 98 ASIN 1; 99 ACOS 1; 100 CHOOSE; 101 HLOOKUP; 102 VLOOKUP; 105 \
     ISREF 1; 109 LOG; 111 CHAR 1; 112 LOWER 1; 113 UPPER 1; 114 PROPER 1; 115 LEFT; 116 RIGHT; 117 EXACT 2; 118 TRIM 1; 119 REPLACE \
     4; 120 SUBSTITUTE; 121 CODE 1; 124 FIND; 125 CELL; 126 ISERR 1; 127 ISTEXT 1; 128 ISNUMBER 1; 129 ISBLANK 1; 130 T 1; 131 N 1; \
     140 DATEVALUE 1; 141 TIMEVALUE 1; 142 SLN 3; 143 SYD 4; 144 DDB; 148 INDIRECT; 150 CALL; 162 CLEAN 1; 163 MDETERM 1; 164 \
     MINVERSE 1; 165 MMULT 2; 167 IPMT; 168 PPMT; 169 COUNTA; 183 PRODUCT; 184 FACT 1; 189 DPRODUCT 3; 190 ISNONTEXT 1; 193 STDEVP; \
     194 VARP; 195 DSTDEVP 3; 196 DVARP 3; 197 TRUNC; 198 ISLOGICAL 1; 199 DCOUNTA 3; 204 USDOLLAR; 205 FINDB; 206 SEARCHB; 207 \
     REPLACEB 4; 208 LEFTB; 209 RIGHTB; 210 MIDB 3; 211 LENB 1; 212 ROUNDUP 2; 213 ROUNDDOWN 2; 214 ASC 1; 215 DBCS 1; 216 RANK; 219 \
     ADDRESS; 220 DAYS360; 221 TODAY 0; 222 VDB; 227 MEDIAN; 228 SUMPRODUCT; 229 SINH 1; 230 COSH 1; 231 TANH 1; 232 ASINH 1; 233 \
     ACOSH 1; 234 ATANH 1; 235 DGET 3; 244 INFO 1; 247 DB; 252 FREQUENCY 2; 261 ERROR.TYPE 1; 269 AVEDEV; 270 BETADIST; 271 GAMMALN \
     1; 272 BETAINV; 273 BINOMDIST 4; 274 CHIDIST 2; 275 CHIINV 2; 276 COMBIN 2; 277 CONFIDENCE 3; 278 CRITBINOM 3; 279 EVEN 1; 280 \
     EXPONDIST 3; 281 FDIST 3; 282 FINV 3; 283 FISHER 1; 284 FISHERINV 1; 285 FLOOR 2; 286 GAMMADIST 4; 287 GAMMAINV 3; 288 CEILING \
     2; 289 HYPGEOMDIST 4; 290 LOGNORMDIST 3; 291 LOGINV 3; 292 NEGBINOMDIST 3; 293 NORMDIST 4; 294 NORMSDIST 1; 295 NORMINV 3; 296 \
     NORMSINV 1; 297 STANDARDIZE 3; 298 ODD 1; 299 PERMUT 2; 300 POISSON 3; 301 TDIST 3; 302 WEIBULL 4; 303 SUMXMY2 2; 304 SUMX2MY2 \
     2; 305 SUMX2PY2 2; 306 CHITEST 2; 307 CORREL 2; 308 COVAR 2; 309 FORECAST 3; 310 FTEST 2; 311 INTERCEPT 2; 312 PEARSON 2; 313 \
     RSQ 2; 314 STEYX 2; 315 SLOPE 2; 316 TTEST 4; 317 PROB; 318 DEVSQ; 319 GEOMEAN; 320 HARMEAN; 321 SUMSQ; 322 KURT; 323 SKEW; 324 \
     ZTEST; 325 LARGE 2; 326 SMALL 2; 327 QUARTILE 2; 328 PERCENTILE 2; 329 PERCENTRANK; 330 MODE; 331 TRIMMEAN 2; 332 TINV 2; 336 \
     CONCATENATE; 337 POWER 2; 342 RADIANS 1; 343 DEGREES 1; 344 SUBTOTAL; 345 SUMIF; 346 COUNTIF 2; 347 COUNTBLANK 1; 350 ISPMT 4; \
     351 DATEDIF 3; 352 DATESTRING 1; 353 NUMBERSTRING 2; 354 ROMAN; 358 GETPIVOTDATA; 359 HYPERLINK; 360 PHONETIC 1; 361 AVERAGEA; \
     362 MAXA; 363 MINA; 364 STDEVPA; 365 VARPA; 366 STDEVA; 367 VARA; 368 BAHTTEXT 1; 369 THAIDAYOFWEEK 1; 370 THAIDIGIT 1; 371 \
     THAIMONTHOFYEAR 1; 372 THAINUMSOUND 1; 373 THAINUMSTRING 1; 374 THAISTRINGLENGTH 1; 375 ISTHAIDIGIT 1; 376 ROUNDBAHTDOWN 1; 377 \
     ROUNDBAHTUP 1; 378 THAIYEAR 1; 379 RTD; 380 CUBEVALUE; 381 CUBEMEMBER; 382 CUBEMEMBERPROPERTY 3; 383 CUBERANKEDMEMBER; 384 \
     HEX2BIN; 385 HEX2DEC 1; 386 HEX2OCT; 387 DEC2BIN; 388 DEC2HEX; 389 DEC2OCT; 390 OCT2BIN; 391 OCT2HEX; 392 OCT2DEC 1; 393 BIN2DEC \
     1; 394 BIN2OCT; 395 BIN2HEX; 396 IMSUB 2; 397 IMDIV 2; 398 IMPOWER 2; 399 IMABS 1; 400 IMSQRT 1; 401 IMLN 1; 402 IMLOG2 1; 403 \
     IMLOG10 1; 404 IMSIN 1; 405 IMCOS 1; 406 IMEXP 1; 407 IMARGUMENT 1; 408 IMCONJUGATE 1; 409 IMAGINARY 1; 410 IMREAL 1; 411 \
     COMPLEX; 412 IMSUM; 413 IMPRODUCT; 414 SERIESSUM 4; 415 FACTDOUBLE 1; 416 SQRTPI 1; 417 QUOTIENT 2; 418 DELTA; 419 GESTEP; 420 \
     ISEVEN 1; 421 ISODD 1; 422 MROUND 2; 423 ERF; 424 ERFC 1; 425 BESSELJ 2; 426 BESSELK 2; 427 BESSELY 2; 428 BESSELI 2; 429 XIRR; \
     430 XNPV 3; 431 PRICEMAT; 432 YIELDMAT; 433 INTRATE; 434 RECEIVED; 435 DISC; 436 PRICEDISC; 437 YIELDDISC; 438 TBILLEQ 3; 439 \
     TBILLPRICE 3; 440 TBILLYIELD 3; 441 PRICE; 442 YIELD; 443 DOLLARDE 2; 444 DOLLARFR 2; 445 NOMINAL 2; 446 EFFECT 2; 447 CUMPRINC \
     6; 448 CUMIPMT 6; 449 EDATE 2; 450 EOMONTH 2; 451 YEARFRAC; 452 COUPDAYBS; 453 COUPDAYS; 454 COUPDAYSNC; 455 COUPNCD; 456 \
     COUPNUM; 457 COUPPCD; 458 DURATION; 459 MDURATION; 460 ODDLPRICE; 461 ODDLYIELD; 462 ODDFPRICE; 463 ODDFYIELD; 464 RANDBETWEEN \
     2; 465 WEEKNUM; 466 AMORDEGRC; 467 AMORLINC; 468 CONVERT 3; 469 ACCRINT; 470 ACCRINTM; 471 WORKDAY; 472 NETWORKDAYS; 473 GCD; 474 MULTINOMIAL; \
     475 LCM; 476 FVSCHEDULE 2; 477 CUBEKPIMEMBER; 478 CUBESET; 479 CUBESETCOUNT 1; 480 IFERROR 2; 481 COUNTIFS; 482 SUMIFS; 483 \
     AVERAGEIF; 484 AVERAGEIFS";
/// Functions newer than Excel 2007, which files have to mark with `_xlfn.`.
const NEWER: &str = "ACOT ACOTH AGGREGATE ARABIC BASE BETA.DIST BETA.INV BINOM.DIST BINOM.DIST.RANGE BINOM.INV BITAND BITLSHIFT BITOR \
     BITRSHIFT BITXOR CEILING.MATH CEILING.PRECISE CHISQ.DIST CHISQ.DIST.RT CHISQ.INV CHISQ.INV.RT CHISQ.TEST COMBINA CONCAT \
     CONFIDENCE.NORM CONFIDENCE.T COT COTH COVARIANCE.P COVARIANCE.S CSC CSCH DAYS DECIMAL ECMA.CEILING ERF.PRECISE ERFC.PRECISE \
     EXPON.DIST F.DIST F.DIST.RT F.INV F.INV.RT F.TEST FILTERXML FLOOR.MATH FLOOR.PRECISE FORECAST.ETS FORECAST.ETS.CONFINT \
     FORECAST.ETS.SEASONALITY FORECAST.ETS.STAT FORECAST.LINEAR FORMULATEXT GAMMA GAMMA.DIST GAMMA.INV GAMMALN.PRECISE GAUSS \
     HYPGEOM.DIST IFNA IFS IMCOSH IMCOT IMCSC IMCSCH IMSEC IMSECH IMSINH IMTAN ISFORMULA ISO.CEILING ISOWEEKNUM LOGNORM.DIST LOGNORM.INV \
     MAXIFS MINIFS MODE.MULT MODE.SNGL MUNIT NEGBINOM.DIST NETWORKDAYS.INTL NORM.DIST NORM.INV NORM.S.DIST NORM.S.INV NUMBERVALUE \
     PDURATION PERCENTILE.EXC PERCENTILE.INC PERCENTRANK.EXC PERCENTRANK.INC PERMUTATIONA PHI POISSON.DIST QUARTILE.EXC QUARTILE.INC \
     RANDARRAY RANK.AVG RANK.EQ RRI SEC SECH SEQUENCE SHEET SHEETS SKEW.P SORTBY STDEV.P STDEV.S SWITCH T.DIST T.DIST.2T T.DIST.RT T.INV \
     T.INV.2T T.TEST TEXTJOIN UNICHAR UNICODE UNIQUE VAR.P VAR.S WEBSERVICE WEIBULL.DIST WORKDAY.INTL XLOOKUP XMATCH XOR Z.TEST LET \
     TOCOL TOROW WRAPCOLS WRAPROWS CHOOSECOLS CHOOSEROWS TAKE DROP EXPAND VSTACK HSTACK TEXTSPLIT TEXTBEFORE TEXTAFTER ARRAYTOTEXT VALUETOTEXT";

struct Functions {
    by_number: HashMap<u16, (&'static str, Option<u8>)>,
    old: HashSet<&'static str>,
    newer: HashSet<&'static str>,
}

fn functions() -> &'static Functions {
    static ALL: OnceLock<Functions> = OnceLock::new();
    ALL.get_or_init(|| {
        let entry = |e: &'static str| {
            let mut words = e.split_whitespace();
            Some((words.next()?.parse().ok()?, (words.next()?, words.next().and_then(|n| n.parse().ok()))))
        };
        let by_number: HashMap<u16, (&str, Option<u8>)> = FUNCTIONS.split(';').filter_map(entry).collect();
        let old = by_number.values().map(|f| f.0).collect();
        Functions { by_number, old, newer: NEWER.split_whitespace().collect() }
    })
}

/// A function as a new file writes it, or `None` when Excel has none of that name.
pub fn function(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let bare = upper.strip_prefix("_XLFN.").unwrap_or(&upper);
    let bare = bare.strip_prefix("_XLWS.").unwrap_or(bare);
    let all = functions();
    if all.old.contains(bare) {
        return Some(bare.to_string());
    }
    match bare {
        "SORT" | "FILTER" => Some(format!("_xlfn._xlws.{bare}")),
        _ => all.newer.contains(bare).then(|| format!("_xlfn.{bare}")),
    }
}

/// Whether Excel takes this many arguments for a function. Only a wrong number of them for one that's
/// always the same is known, and the few that people get wrong.
pub fn arguments(name: &str, count: usize) -> bool {
    let fixed = functions().by_number.values().find(|f| f.0 == name).and_then(|f| f.1);
    match (fixed, name) {
        (Some(n), _) => n as usize == count,
        (None, "IF") => (2..=3).contains(&count),
        (None, "ROW" | "COLUMN" | "RAND" | "SHEET" | "SHEETS" | "_xlfn.SHEET" | "_xlfn.SHEETS") => count <= 1,
        (None, "VLOOKUP" | "HLOOKUP") => (3..=4).contains(&count),
        (None, "MATCH" | "LOOKUP" | "SUMIF" | "FIND" | "SEARCH") => (2..=3).contains(&count),
        (None, "LOGNORMDIST") => count == 3,
        (None, "_xlfn.ISOWEEKNUM") => count == 1,
        (None, "INDEX") => (1..=4).contains(&count),
        (None, "OFFSET") => (3..=5).contains(&count),
        _ => (1..=255).contains(&count),
    }
}

/// Whether a name can stand for something in a workbook as large as today's: `TAX2009` is a cell now.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first = chars.next().is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '\\'));
    first
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?'))
        && !is_place(name)
        && name.encode_utf16().count() <= 255
}

/// Whether text reads as a cell, in either of Excel's ways: `AB12`, `R1C1`, `R`.
fn is_place(name: &str) -> bool {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (column, row) = name.split_at(letters);
    if !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()) && letters <= 3 && letters > 0 {
        let n = column.bytes().fold(0, |n, b| n * 26 + (b.to_ascii_uppercase() - b'A') as u32 + 1);
        if n <= COLS && row.parse::<u32>().is_ok_and(|r| (1..=ROWS).contains(&r)) {
            return true;
        }
    }
    let upper = name.to_ascii_uppercase();
    let digits = |s: &str| s.trim_start_matches(|c: char| c.is_ascii_digit()).to_string();
    match upper.strip_prefix('R').map(digits) {
        Some(rest) => rest.is_empty() || rest.strip_prefix('C').is_some_and(|r| digits(r).is_empty()),
        None => upper.strip_prefix('C').is_some_and(|r| digits(r).is_empty()),
    }
}

/// A name that was fine in the old file, made one that is in the new.
pub fn new_name(name: &str) -> Option<String> {
    if is_name(name) {
        return Some(name.to_string());
    }
    // As Excel does it.
    let other = format!("_{name}");
    is_name(&other).then_some(other)
}

/// `Sheet1!`, `'My sheet'!`, `'[1]First:Last'!`. `book` is the number of another workbook.
pub fn prefix(book: Option<usize>, first: &str, last: Option<&str>) -> String {
    let plain = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
            && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
            && !is_place(s)
    };
    let quote = !plain(first) || last.is_some_and(|l| !plain(l));
    let mut out = String::new();
    if let Some(n) = book {
        out.push_str(&format!("[{n}]"));
    }
    out.push_str(&first.replace('\'', "''"));
    if let Some(last) = last.filter(|l| *l != first) {
        out.push(':');
        out.push_str(&last.replace('\'', "''"));
    }
    if quote {
        format!("'{out}'!")
    } else {
        out + "!"
    }
}

/// The sheet and the area `'My sheet'!$A$1:$C$9` is.
pub fn place_of(formula: &str) -> Option<(String, Area)> {
    let (sheet, place) = formula.rsplit_once('!')?;
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(quoted) => quoted.replace("''", "'"),
        None => sheet.to_string(),
    };
    let place = place.replace('$', "");
    // A whole column has no rows, and a whole row no columns.
    let end = |cell: &str, last: bool| {
        let letters = cell.bytes().take_while(u8::is_ascii_uppercase).count();
        let col = cell[..letters].bytes().fold(0u32, |n, b| n.saturating_mul(26).saturating_add((b - b'A') as u32 + 1));
        let edge = |size: u32| Some(if last { size - 1 } else { 0 });
        let row = if letters == cell.len() { edge(ROWS)? } else { cell[letters..].parse::<u32>().ok()?.checked_sub(1)? };
        Some((row, if letters == 0 { edge(COLS)? } else { col - 1 }))
    };
    let (first, last) = place.split_once(':').unwrap_or((&place, &place));
    let (a, b) = (end(first, false)?, end(last, true)?);
    Some((sheet, Area::new(a.0, a.1, b.0, b.1)?))
}

/// How tightly an operator holds what's beside it, in Excel's order.
mod hold {
    pub const COMPARE: u8 = 1;
    pub const JOIN: u8 = 2;
    pub const ADD: u8 = 3;
    pub const MULTIPLY: u8 = 4;
    pub const POWER: u8 = 5;
    pub const PERCENT: u8 = 6;
    pub const SIGN: u8 = 7;
    pub const UNION: u8 = 8;
    pub const ISECT: u8 = 9;
    pub const RANGE: u8 = 10;
    pub const WHOLE: u8 = 11;
}

/// A part of the formula that's written out.
struct Part {
    text: String,
    hold: u8,
    deep: u8,
}

impl Part {
    fn whole(text: impl Into<String>) -> Part {
        Part { text: text.into(), hold: hold::WHOLE, deep: 0 }
    }

    /// Its text, in brackets if it needs them beside something that holds this tightly.
    fn held(self, least: u8) -> String {
        if self.hold < least {
            format!("({})", self.text)
        } else {
            self.text
        }
    }
}

pub struct Decoder<'a> {
    pub grid: Grid,
    pub refs: &'a dyn Refs,
    /// How much more may be written.
    pub room: &'a Cell<usize>,
}

impl Decoder<'_> {
    /// A formula as text, without its `=`. `None` for one a new file can't have, or that's damaged.
    ///
    /// `extra` is what follows the tokens, for those that don't fit among them, and `at` the cell it's in.
    pub fn formula(&self, tokens: &[u8], extra: &[u8], at: (u32, u32), from: From) -> Option<String> {
        let room = self.room.get().checked_sub(tokens.len() + 16)?;
        self.room.set(room);
        let mut data = Bytes(tokens);
        let mut extra = Bytes(extra);
        let mut stack: Vec<Part> = Vec::new();
        while !data.0.is_empty() {
            self.token(&mut data, &mut extra, &mut stack, at, from)?;
            if stack.last().is_some_and(|p| p.text.len() > LONGEST_FORMULA * 3 || p.deep > DEEPEST) {
                return None;
            }
        }
        let only = stack.pop().filter(|_| stack.is_empty())?;
        let text = if from == From::Cell && only.hold == hold::UNION { format!("({})", only.text) } else { only.text };
        if text.is_empty() || !super::write::fits(&text, LONGEST_FORMULA) {
            return None;
        }
        self.room.set(room.checked_sub(text.len())?);
        Some(text)
    }

    fn token(&self, data: &mut Bytes, extra: &mut Bytes, stack: &mut Vec<Part>, at: (u32, u32), from: From) -> Option<()> {
        let first = data.take(1)?[0];
        // Three kinds of value a token can stand for, which make no difference here.
        let kind = if first & 0x40 != 0 { (first | 0x20) & 0x3F } else { first & 0x3F };
        let old = matches!(self.grid, Grid::Old(_));
        let version = if let Grid::Old(v) = self.grid { v } else { 8 };
        match kind {
            0x03..=0x11 => {
                const SIGNS: [(&str, u8); 15] = [
                    ("+", hold::ADD),
                    ("-", hold::ADD),
                    ("*", hold::MULTIPLY),
                    ("/", hold::MULTIPLY),
                    ("^", hold::POWER),
                    ("&", hold::JOIN),
                    ("<", hold::COMPARE),
                    ("<=", hold::COMPARE),
                    ("=", hold::COMPARE),
                    (">=", hold::COMPARE),
                    (">", hold::COMPARE),
                    ("<>", hold::COMPARE),
                    (" ", hold::ISECT),
                    (",", hold::UNION),
                    (":", hold::RANGE),
                ];
                let (sign, hold) = SIGNS[kind as usize - 3];
                let (right, left) = (stack.pop()?, stack.pop()?);
                let deep = left.deep.max(right.deep);
                let mut text = left.held(hold);
                text.push_str(sign);
                text.push_str(&right.held(hold + 1));
                stack.push(Part { text, hold, deep });
            }
            0x12 | 0x13 => {
                let part = stack.pop()?;
                let deep = part.deep;
                let text = format!("{}{}", if kind == 0x12 { '+' } else { '-' }, part.held(hold::SIGN));
                stack.push(Part { text, hold: hold::SIGN, deep });
            }
            0x14 => {
                let part = stack.pop()?;
                let deep = part.deep;
                stack.push(Part { text: part.held(hold::PERCENT) + "%", hold: hold::PERCENT, deep });
            }
            0x15 => {
                let part = stack.pop()?;
                stack.push(Part { text: format!("({})", part.text), hold: hold::WHOLE, deep: part.deep });
            }
            0x16 => stack.push(Part::whole("")),
            0x17 => {
                let text = self.string(data)?;
                stack.push(Part::whole(quoted(&text)));
            }
            0x18 if self.grid == Grid::Xlsb => {
                let list = data.take(13)?;
                let flags = u16_at(list, 3)?;
                // Damaged, or in another workbook.
                if list[0] != 0x19 || flags & 0x1800 != 0 {
                    return None;
                }
                let columns = (flags & 3 != 0)
                    .then_some(())
                    .and_then(|_| Some((u16_at(list, 9)?, if flags & 3 == 1 { u16_at(list, 9)? } else { u16_at(list, 11)? })));
                stack.push(Part::whole(self.refs.table(u32_at(list, 5)?, columns, (flags >> 2 & 0x1F) as u8)?));
            }
            0x19 => {
                let what = data.take(1)?[0];
                let n = if version == 2 { data.take(1)?[0] as usize } else { data.u16()? as usize };
                if what & 0x04 != 0 {
                    data.take((n + 1) * if version == 2 { 1 } else { 2 })?;
                } else if what & 0x10 != 0 {
                    call(stack, "SUM", 1)?;
                }
            }
            0x1C => stack.push(Part::whole(error(data.take(1)?[0]))),
            0x1D => stack.push(Part::whole(if data.take(1)?[0] != 0 { "TRUE" } else { "FALSE" })),
            0x1E => stack.push(Part::whole(data.u16()?.to_string())),
            0x1F => {
                let v = f64::from_le_bytes(data.take(8)?.try_into().ok()?);
                if !v.is_finite() {
                    return None;
                }
                let mut text = String::new();
                number(&mut text, v);
                stack.push(Part { text, hold: if v < 0.0 { hold::SIGN } else { hold::WHOLE }, deep: 0 });
            }
            0x20 => {
                data.take(match self.grid {
                    Grid::Xlsb => 14,
                    Grid::Old(2) => 6,
                    _ => 7,
                })?;
                stack.push(Part::whole(self.array(extra)?));
            }
            0x21 => {
                let n = if version < 4 { data.take(1)?[0] as u16 } else { data.u16()? };
                let (name, count) = functions().by_number.get(&n)?;
                call(stack, name, (*count)? as usize)?;
            }
            0x22 => {
                let count = data.take(1)?[0] as usize & 0x7F;
                let n = if version < 4 { data.take(1)?[0] as u16 } else { data.u16()? };
                if n == 255 {
                    // A function by its name, which comes before what's in its brackets.
                    let at = stack.len().checked_sub(count)?;
                    if count == 0 {
                        return None;
                    }
                    let name = stack.remove(at).text;
                    let bare = name.rsplit('!').next().unwrap_or(&name);
                    // One of today's own functions, whatever file it was from.
                    let name = function(bare).unwrap_or(name);
                    if name.starts_with(['#', '"']) || name.is_empty() {
                        return None;
                    }
                    call(stack, &name, count - 1)?;
                } else {
                    call(stack, functions().by_number.get(&n)?.0, count)?;
                }
            }
            0x23 => {
                let n = match version {
                    8 => data.u32()?,
                    _ => {
                        let n = data.u16()? as u32;
                        data.take([5, 8, 8, 12][version.clamp(2, 5) as usize - 2])?;
                        n
                    }
                };
                stack.push(Part::whole(self.refs.name(n)?));
            }
            // Where references may be worked out ahead: what they're worked out from follows.
            0x26..=0x28 => {
                data.take(if version == 2 { 5 } else { 6 })?;
                if kind == 0x26 {
                    let (count, each) = match self.grid {
                        Grid::Xlsb => (extra.u32()? as usize, 16),
                        Grid::Biff8 => (extra.u16()? as usize, 8),
                        Grid::Old(_) => (extra.u16()? as usize, 6),
                    };
                    extra.take(count.checked_mul(each)?)?;
                }
            }
            0x29 | 0x2E | 0x2F => _ = data.take(if version == 2 { 1 } else { 2 })?,
            0x24 | 0x2C => {
                let place = self.place(data, false, kind == 0x2C, at, from)?;
                stack.push(Part::whole(place));
            }
            0x25 | 0x2D => {
                let place = self.place(data, true, kind == 0x2D, at, from)?;
                stack.push(Part::whole(place));
            }
            0x2A | 0x2B => {
                self.skip_place(data, kind == 0x2B)?;
                stack.push(Part::whole("#REF!"));
            }
            0x39 => {
                let sheets = if old {
                    let file = data.u16()? as i16;
                    data.take(8)?;
                    Sheets::Old(file, 0, 0)
                } else {
                    Sheets::Listed(data.u16()?)
                };
                let n = if old { data.u16()? as u32 } else { data.u32()? };
                if old {
                    data.take(12)?;
                }
                stack.push(Part::whole(self.refs.outside_name(sheets, n)?));
            }
            0x3A..=0x3D => {
                let sheets = if old {
                    let file = data.u16()? as i16;
                    data.take(8)?;
                    Sheets::Old(file, data.u16()?, data.u16()?)
                } else {
                    Sheets::Listed(data.u16()?)
                };
                let area = kind & 1 == 1;
                if kind >= 0x3C {
                    self.skip_place(data, area)?;
                    stack.push(Part::whole("#REF!"));
                    return Some(());
                }
                // In a name these count from the cell too.
                let place = self.place(data, area, from == From::Name, at, from)?;
                stack.push(Part::whole(match self.refs.sheets(sheets)? {
                    Prefix::Is(sheets) => sheets + &place,
                    Prefix::Gone => "#REF!".into(),
                }));
            }
            _ => return None,
        }
        Some(())
    }

    fn string(&self, data: &mut Bytes) -> Option<String> {
        let wide = |b: &[u8]| String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>());
        match self.grid {
            Grid::Xlsb => {
                let n = data.u16()? as usize;
                Some(wide(data.take(n * 2)?))
            }
            Grid::Biff8 => {
                let head = data.take(2)?;
                let n = head[0] as usize;
                if head[1] & 1 != 0 {
                    Some(wide(data.take(n * 2)?))
                } else {
                    Some(data.take(n)?.iter().map(|b| *b as char).collect())
                }
            }
            Grid::Old(_) => {
                let n = data.take(1)?[0] as usize;
                Some(self.refs.text(data.take(n)?))
            }
        }
    }

    /// The values of `{1,2;3,4}`, which follow the tokens.
    fn array(&self, extra: &mut Bytes) -> Option<String> {
        let (cols, rows) = match self.grid {
            Grid::Xlsb => {
                let rows = extra.u32()? as usize;
                (extra.u32()? as usize, rows)
            }
            Grid::Biff8 => (extra.take(1)?[0] as usize + 1, extra.u16()? as usize + 1),
            Grid::Old(_) => (
                match extra.take(1)?[0] {
                    0 => 256,
                    n => n as usize,
                },
                extra.u16()? as usize,
            ),
        };
        let mut out = String::from("{");
        for row in 0..rows {
            if row > 0 {
                out.push(';');
            }
            for col in 0..cols {
                if col > 0 {
                    out.push(',');
                }
                if out.len() > LONGEST_FORMULA * 3 {
                    return None;
                }
                let kind = extra.take(1)?[0];
                // Each kind has its own number in the two formats, and older ones fill eight bytes.
                let xlsb = self.grid == Grid::Xlsb;
                match (kind, xlsb) {
                    (1, false) | (0, true) => {
                        let v = f64::from_le_bytes(extra.take(8)?.try_into().ok()?);
                        if !v.is_finite() {
                            return None;
                        }
                        number(&mut out, v);
                    }
                    (2, false) | (1, true) => {
                        let text = if self.grid == Grid::Biff8 {
                            let n = extra.u16()? as usize;
                            let wide = extra.take(1)?[0] & 1 != 0;
                            let b = extra.take(if wide { n * 2 } else { n })?;
                            if wide {
                                String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>())
                            } else {
                                b.iter().map(|b| *b as char).collect()
                            }
                        } else {
                            self.string(extra)?
                        };
                        out.push_str(&quoted(&text));
                    }
                    (4, false) => out.push_str(if extra.take(8)?[0] != 0 { "TRUE" } else { "FALSE" }),
                    (2, true) => out.push_str(if extra.take(1)?[0] != 0 { "TRUE" } else { "FALSE" }),
                    (16, false) => out.push_str(error(extra.take(8)?[0])),
                    (4, true) => out.push_str(error(extra.take(4)?[0])),
                    // Nothing, which a new file has no way to say here.
                    (0, false) => {
                        extra.take(8)?;
                        out.push_str("\"\"");
                    }
                    _ => return None,
                }
            }
        }
        out.push('}');
        (cols > 0 && rows > 0).then_some(out)
    }

    fn skip_place(&self, data: &mut Bytes, area: bool) -> Option<()> {
        let size = match self.grid {
            Grid::Xlsb => 6,
            Grid::Biff8 => 4,
            Grid::Old(_) => 3,
        };
        data.take(if area { size * 2 } else { size }).map(|_| ())
    }

    /// A cell or an area: `$A1`, `B:B`. `counted` when what's relative counts from `at`.
    fn place(&self, data: &mut Bytes, area: bool, counted: bool, at: (u32, u32), from: From) -> Option<String> {
        let ends = if area { 2 } else { 1 };
        let (mut rows, mut cols) = ([0u32; 2], [0u32; 2]);
        for r in &mut rows[..ends] {
            *r = if self.grid == Grid::Xlsb { data.u32()? } else { data.u16()? as u32 };
        }
        for c in &mut cols[..ends] {
            *c = if matches!(self.grid, Grid::Old(_)) { data.take(1)?[0] as u32 } else { data.u16()? as u32 };
        }
        let (height, width) = match self.grid {
            Grid::Xlsb => (ROWS, COLS),
            Grid::Biff8 => (0x1_0000, 0x100),
            Grid::Old(_) => (0x4000, 0x100),
        };
        // Each end: its row, its column, and which of them stay when the formula is copied.
        let mut found = [(0u32, 0u32, false, false); 2];
        for i in 0..ends {
            let flags = if matches!(self.grid, Grid::Old(_)) { rows[i] } else { cols[i] };
            let (row_moves, col_moves) = (flags & 0x8000 != 0, flags & 0x4000 != 0);
            let (mut row, mut col) = match self.grid {
                Grid::Old(_) => (rows[i] & 0x3FFF, cols[i]),
                Grid::Biff8 => (rows[i], cols[i] & 0xFF),
                Grid::Xlsb => (rows[i] & 0xF_FFFF, cols[i] & 0x3FFF),
            };
            if counted {
                // Past an edge they go on from the other. For a cell that's the old sheet's, and what's
                // relative in a name or a rule goes on from the new one's.
                let around = |v: u32, at: u32, size: u32, new: u32| {
                    let there = at as i64 + if v >= size / 2 { v as i64 - size as i64 } else { v as i64 };
                    there.rem_euclid(if from == From::Cell { size } else { new } as i64) as u32
                };
                if row_moves {
                    row = around(row, at.0, height, ROWS);
                }
                if col_moves {
                    col = around(col, at.1, width, COLS);
                }
            }
            if row >= ROWS || col >= COLS {
                return None;
            }
            found[i] = (row, col, !row_moves, !col_moves);
        }
        let [mut a, mut b] = found;
        let mark = |stays: bool| if stays { "$" } else { "" };
        if !area {
            return Some(format!("{}{}{}{}", mark(a.3), Column(a.1), mark(a.2), a.0 + 1));
        }
        if a.0 > b.0 {
            (a.0, a.2, b.0, b.2) = (b.0, b.2, a.0, a.2);
        }
        if a.1 > b.1 {
            (a.1, a.3, b.1, b.3) = (b.1, b.3, a.1, a.3);
        }
        // Whole columns and rows of the old sheet are whole ones of the new.
        if a.0 == 0 && b.0 == height - 1 {
            return Some(format!("{}{}:{}{}", mark(a.3), Column(a.1), mark(b.3), Column(b.1)));
        }
        if a.1 == 0 && b.1 == width - 1 {
            return Some(format!("{}{}:{}{}", mark(a.2), a.0 + 1, mark(b.2), b.0 + 1));
        }
        let one = |e: (u32, u32, bool, bool)| format!("{}{}{}{}", mark(e.3), Column(e.1), mark(e.2), e.0 + 1);
        Some(format!("{}:{}", one(a), one(b)))
    }
}

/// Text as a formula has it.
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Takes a function's arguments off the stack, and puts it there.
fn call(stack: &mut Vec<Part>, name: &str, count: usize) -> Option<()> {
    let at = stack.len().checked_sub(count)?;
    let mut text = format!("{name}(");
    let mut deep = 0;
    for (n, part) in stack.drain(at..).enumerate() {
        if n > 0 {
            text.push(',');
        }
        deep = deep.max(part.deep);
        // A list of areas is one argument.
        text.push_str(&if part.hold == hold::UNION { part.held(hold::WHOLE) } else { part.text });
    }
    text.push(')');
    stack.push(Part { text, hold: hold::WHOLE, deep: deep + 1 });
    Some(())
}
