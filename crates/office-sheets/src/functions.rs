//! Every worksheet function, with how it takes its arguments. The evaluator checks how many
//! there are and works out which to go through element by element from here, the writer finds
//! the marker a newer function has in a file, and the calculation graph finds what's volatile.
//! `src/engine/sheets/functions.ts` has the same functions with what the formula bar says of them.

mod args;
mod arrays;
mod bonds;
mod complex;
mod dist;
mod engineering;
mod ets;
mod group;
mod info;
mod numbers;
pub(crate) mod regex;
mod regress;
mod special;
mod statistics;
mod text;
mod xpath;

use crate::eval::{Context, R};
use crate::formula::Expr;
use args::Args;

/// Works out a function that `eval.rs` doesn't have itself. It's in [`FUNCTIONS`], and was given
/// as many arguments as it takes.
pub(crate) fn call(name: &str, list: &[Expr], cx: &mut Context<'_>) -> R {
    let mut a = Args { list, cx };
    let families = [numbers::common, statistics::common, text::common, arrays::common, info::call];
    if let Some(res) = families.into_iter().find_map(|family| family(name, &mut a)) {
        return res;
    }
    crate::view::on_demand::eval_obscure(name, list, cx)
}

/// Rarely-used worksheet functions (regex, xpath, ETS forecasting, bonds, complex, special math,
/// engineering, distributions, regression, GROUPBY/PIVOTBY), loaded on demand in split WASM.
#[inline(never)]
pub(crate) fn call_obscure(name: &str, list: &[Expr], cx: &mut Context<'_>) -> R {
    let mut a = Args { list, cx };
    numbers::obscure(name, &mut a)
        .or_else(|| statistics::obscure(name, &mut a))
        .or_else(|| text::obscure(name, &mut a))
        .or_else(|| arrays::obscure(name, &mut a))
        .unwrap_or(Err("#NAME?"))
}

/// A function and its arguments: how many it takes, and what each one is.
///
/// - `s`: a single value. Given an array, the function gives an array of results.
/// - `a`: a range or an array, whose operators work on single cells in a formula from before
///   dynamic arrays (`SUM(A1:A3*2)`).
/// - `A`: a range or an array, whose operators always work on every cell (`SUMPRODUCT`).
/// - `r`: a reference, not its values.
/// - `n`: anything, taken as it is (a branch of `IF`, a name in `LET`).
/// - `l`: a function, such as a `LAMBDA`.
pub(crate) struct Function {
    pub name: &'static str,
    pub min: u8,
    pub max: u8,
    first: &'static str,
    /// What the arguments after `first` are, over and over.
    rest: &'static str,
    flags: u8,
}

impl Function {
    /// What the argument at `i` is.
    pub fn param(&self, i: usize) -> u8 {
        let (first, rest) = (self.first.as_bytes(), self.rest.as_bytes());
        match first.get(i) {
            Some(&kind) => kind,
            None if rest.is_empty() => b'n',
            None => rest[(i - first.len()) % rest.len()],
        }
    }

    /// Whether it can give an array whatever it's given.
    pub fn gives_array(&self) -> bool {
        self.flags & ARRAY != 0
    }

    /// Whether it has to be worked out again after every change.
    pub fn volatile(&self) -> bool {
        self.flags & VOLATILE != 0
    }

    /// Whether only Excel can work it out: it asks a service, a data cube or another program.
    pub fn needs_service(&self) -> bool {
        self.flags & SERVICE != 0
    }

    /// The marker it has in a file (MS-XLSX 2.2.3), if it's newer than Excel 2007.
    pub fn prefix(&self) -> Option<&'static str> {
        match self.flags & 3 {
            FUTURE => Some("_xlfn."),
            WS => Some("_xlfn._xlws."),
            _ => None,
        }
    }
}

const OLD: u8 = 0;
const FUTURE: u8 = 1;
const WS: u8 = 2;
const ARRAY: u8 = 4;
const VOLATILE: u8 = 8;
const SERVICE: u8 = 16;

const fn f(name: &'static str, min: u8, max: u8, first: &'static str, rest: &'static str, flags: u8) -> Function {
    Function { name, min, max, first, rest, flags }
}

/// The function with this name in capitals, without its file marker.
pub(crate) fn find(name: &str) -> Option<&'static Function> {
    FUNCTIONS.binary_search_by(|f| f.name.cmp(name)).ok().map(|i| &FUNCTIONS[i])
}

/// [`find`] whatever the case.
pub(crate) fn find_ignoring_case(name: &str) -> Option<&'static Function> {
    // The longest is FORECAST.ETS.SEASONALITY.
    let mut upper = [0u8; 32];
    let upper = upper.get_mut(..name.len())?;
    upper.copy_from_slice(name.as_bytes());
    upper.make_ascii_uppercase();
    find(std::str::from_utf8(upper).ok()?)
}

/// By name, in byte order.
#[rustfmt::skip]
static FUNCTIONS: &[Function] = &[
    f("ABS", 1, 1, "s", "", OLD),
    f("ACCRINT", 6, 8, "ssssssss", "", OLD),
    f("ACCRINTM", 4, 5, "sssss", "", OLD),
    f("ACOS", 1, 1, "s", "", OLD),
    f("ACOSH", 1, 1, "s", "", OLD),
    f("ACOT", 1, 1, "s", "", FUTURE),
    f("ACOTH", 1, 1, "s", "", FUTURE),
    f("ADDRESS", 2, 5, "sssss", "", OLD),
    f("AGGREGATE", 3, 255, "ssa", "a", FUTURE),
    f("AMORDEGRC", 6, 7, "sssssss", "", OLD),
    f("AMORLINC", 6, 7, "sssssss", "", OLD),
    f("ANCHORARRAY", 1, 1, "r", "", FUTURE | ARRAY),
    f("AND", 1, 255, "a", "a", OLD),
    f("ARABIC", 1, 1, "s", "", FUTURE),
    f("AREAS", 1, 1, "r", "", OLD),
    f("ARRAYTOTEXT", 1, 2, "As", "", FUTURE),
    f("ASC", 1, 1, "s", "", OLD),
    f("ASIN", 1, 1, "s", "", OLD),
    f("ASINH", 1, 1, "s", "", OLD),
    f("ATAN", 1, 1, "s", "", OLD),
    f("ATAN2", 2, 2, "ss", "", OLD),
    f("ATANH", 1, 1, "s", "", OLD),
    f("AVEDEV", 1, 255, "a", "a", OLD),
    f("AVERAGE", 1, 255, "a", "a", OLD),
    f("AVERAGEA", 1, 255, "a", "a", OLD),
    f("AVERAGEIF", 2, 3, "asa", "", OLD),
    f("AVERAGEIFS", 3, 255, "a", "as", OLD),
    f("BAHTTEXT", 1, 1, "s", "", OLD),
    f("BASE", 2, 3, "sss", "", FUTURE),
    f("BESSELI", 2, 2, "ss", "", OLD),
    f("BESSELJ", 2, 2, "ss", "", OLD),
    f("BESSELK", 2, 2, "ss", "", OLD),
    f("BESSELY", 2, 2, "ss", "", OLD),
    f("BETA.DIST", 4, 6, "ssssss", "", FUTURE),
    f("BETA.INV", 3, 5, "sssss", "", FUTURE),
    f("BETADIST", 3, 5, "sssss", "", OLD),
    f("BETAINV", 3, 5, "sssss", "", OLD),
    f("BIN2DEC", 1, 1, "s", "", OLD),
    f("BIN2HEX", 1, 2, "ss", "", OLD),
    f("BIN2OCT", 1, 2, "ss", "", OLD),
    f("BINOM.DIST", 4, 4, "ssss", "", FUTURE),
    f("BINOM.DIST.RANGE", 3, 4, "ssss", "", FUTURE),
    f("BINOM.INV", 3, 3, "sss", "", FUTURE),
    f("BINOMDIST", 4, 4, "ssss", "", OLD),
    f("BITAND", 2, 2, "ss", "", FUTURE),
    f("BITLSHIFT", 2, 2, "ss", "", FUTURE),
    f("BITOR", 2, 2, "ss", "", FUTURE),
    f("BITRSHIFT", 2, 2, "ss", "", FUTURE),
    f("BITXOR", 2, 2, "ss", "", FUTURE),
    f("BYCOL", 2, 2, "Al", "", FUTURE | ARRAY),
    f("BYROW", 2, 2, "Al", "", FUTURE | ARRAY),
    f("CALL", 1, 255, "s", "s", OLD | SERVICE),
    f("CEILING", 2, 2, "ss", "", OLD),
    f("CEILING.MATH", 1, 3, "sss", "", FUTURE),
    f("CEILING.PRECISE", 1, 2, "ss", "", FUTURE),
    f("CELL", 1, 2, "sr", "", OLD | VOLATILE),
    f("CHAR", 1, 1, "s", "", OLD),
    f("CHIDIST", 2, 2, "ss", "", OLD),
    f("CHIINV", 2, 2, "ss", "", OLD),
    f("CHISQ.DIST", 3, 3, "sss", "", FUTURE),
    f("CHISQ.DIST.RT", 2, 2, "ss", "", FUTURE),
    f("CHISQ.INV", 2, 2, "ss", "", FUTURE),
    f("CHISQ.INV.RT", 2, 2, "ss", "", FUTURE),
    f("CHISQ.TEST", 2, 2, "AA", "", FUTURE),
    f("CHITEST", 2, 2, "AA", "", OLD),
    f("CHOOSE", 2, 255, "sn", "n", OLD),
    f("CHOOSECOLS", 2, 254, "Aa", "a", FUTURE | ARRAY),
    f("CHOOSEROWS", 2, 254, "Aa", "a", FUTURE | ARRAY),
    f("CLEAN", 1, 1, "s", "", OLD),
    f("CODE", 1, 1, "s", "", OLD),
    f("COLUMN", 0, 1, "r", "", OLD),
    f("COLUMNS", 1, 1, "a", "", OLD),
    f("COMBIN", 2, 2, "ss", "", OLD),
    f("COMBINA", 2, 2, "ss", "", FUTURE),
    f("COMPLEX", 2, 3, "sss", "", OLD),
    f("CONCAT", 1, 254, "a", "a", FUTURE),
    f("CONCATENATE", 1, 255, "s", "s", OLD),
    f("CONFIDENCE", 3, 3, "sss", "", OLD),
    f("CONFIDENCE.NORM", 3, 3, "sss", "", FUTURE),
    f("CONFIDENCE.T", 3, 3, "sss", "", FUTURE),
    f("CONVERT", 3, 3, "sss", "", OLD),
    f("CORREL", 2, 2, "AA", "", OLD),
    f("COS", 1, 1, "s", "", OLD),
    f("COSH", 1, 1, "s", "", OLD),
    f("COT", 1, 1, "s", "", FUTURE),
    f("COTH", 1, 1, "s", "", FUTURE),
    f("COUNT", 1, 255, "a", "a", OLD),
    f("COUNTA", 1, 255, "a", "a", OLD),
    f("COUNTBLANK", 1, 1, "a", "", OLD),
    f("COUNTIF", 2, 2, "as", "", OLD),
    f("COUNTIFS", 2, 254, "", "as", OLD),
    f("COUPDAYBS", 3, 4, "ssss", "", OLD),
    f("COUPDAYS", 3, 4, "ssss", "", OLD),
    f("COUPDAYSNC", 3, 4, "ssss", "", OLD),
    f("COUPNCD", 3, 4, "ssss", "", OLD),
    f("COUPNUM", 3, 4, "ssss", "", OLD),
    f("COUPPCD", 3, 4, "ssss", "", OLD),
    f("COVAR", 2, 2, "AA", "", OLD),
    f("COVARIANCE.P", 2, 2, "AA", "", FUTURE),
    f("COVARIANCE.S", 2, 2, "AA", "", FUTURE),
    f("CRITBINOM", 3, 3, "sss", "", OLD),
    f("CSC", 1, 1, "s", "", FUTURE),
    f("CSCH", 1, 1, "s", "", FUTURE),
    f("CUBEKPIMEMBER", 3, 4, "ssss", "", OLD | SERVICE),
    f("CUBEMEMBER", 2, 3, "sas", "", OLD | SERVICE),
    f("CUBEMEMBERPROPERTY", 3, 3, "sss", "", OLD | SERVICE),
    f("CUBERANKEDMEMBER", 3, 4, "ssss", "", OLD | SERVICE),
    f("CUBESET", 2, 5, "sasss", "", OLD | SERVICE),
    f("CUBESETCOUNT", 1, 1, "s", "", OLD | SERVICE),
    f("CUBEVALUE", 1, 255, "s", "s", OLD | SERVICE),
    f("CUMIPMT", 6, 6, "ssssss", "", OLD),
    f("CUMPRINC", 6, 6, "ssssss", "", OLD),
    f("DATE", 3, 3, "sss", "", OLD),
    f("DATEDIF", 3, 3, "sss", "", OLD),
    f("DATEVALUE", 1, 1, "s", "", OLD),
    f("DAVERAGE", 3, 3, "asa", "", OLD),
    f("DAY", 1, 1, "s", "", OLD),
    f("DAYS", 2, 2, "ss", "", FUTURE),
    f("DAYS360", 2, 3, "sss", "", OLD),
    f("DB", 4, 5, "sssss", "", OLD),
    f("DBCS", 1, 1, "s", "", OLD),
    f("DCOUNT", 3, 3, "asa", "", OLD),
    f("DCOUNTA", 3, 3, "asa", "", OLD),
    f("DDB", 4, 5, "sssss", "", OLD),
    f("DEC2BIN", 1, 2, "ss", "", OLD),
    f("DEC2HEX", 1, 2, "ss", "", OLD),
    f("DEC2OCT", 1, 2, "ss", "", OLD),
    f("DECIMAL", 2, 2, "ss", "", FUTURE),
    f("DEGREES", 1, 1, "s", "", OLD),
    f("DELTA", 1, 2, "ss", "", OLD),
    f("DETECTLANGUAGE", 1, 1, "s", "", FUTURE | SERVICE),
    f("DEVSQ", 1, 255, "a", "a", OLD),
    f("DGET", 3, 3, "asa", "", OLD),
    f("DISC", 4, 5, "sssss", "", OLD),
    f("DMAX", 3, 3, "asa", "", OLD),
    f("DMIN", 3, 3, "asa", "", OLD),
    f("DOLLAR", 1, 2, "ss", "", OLD),
    f("DOLLARDE", 2, 2, "ss", "", OLD),
    f("DOLLARFR", 2, 2, "ss", "", OLD),
    f("DPRODUCT", 3, 3, "asa", "", OLD),
    f("DROP", 2, 3, "Ass", "", FUTURE | ARRAY),
    f("DSTDEV", 3, 3, "asa", "", OLD),
    f("DSTDEVP", 3, 3, "asa", "", OLD),
    f("DSUM", 3, 3, "asa", "", OLD),
    f("DURATION", 5, 6, "ssssss", "", OLD),
    f("DVAR", 3, 3, "asa", "", OLD),
    f("DVARP", 3, 3, "asa", "", OLD),
    f("EDATE", 2, 2, "ss", "", OLD),
    f("EFFECT", 2, 2, "ss", "", OLD),
    f("ENCODEURL", 1, 1, "s", "", FUTURE),
    f("EOMONTH", 2, 2, "ss", "", OLD),
    f("ERF", 1, 2, "ss", "", OLD),
    f("ERF.PRECISE", 1, 1, "s", "", FUTURE),
    f("ERFC", 1, 1, "s", "", OLD),
    f("ERFC.PRECISE", 1, 1, "s", "", FUTURE),
    f("ERROR.TYPE", 1, 1, "s", "", OLD),
    f("EUROCONVERT", 3, 5, "sssss", "", OLD),
    f("EVEN", 1, 1, "s", "", OLD),
    f("EXACT", 2, 2, "ss", "", OLD),
    f("EXP", 1, 1, "s", "", OLD),
    f("EXPAND", 2, 4, "Asss", "", FUTURE | ARRAY),
    f("EXPON.DIST", 3, 3, "sss", "", FUTURE),
    f("EXPONDIST", 3, 3, "sss", "", OLD),
    f("F.DIST", 4, 4, "ssss", "", FUTURE),
    f("F.DIST.RT", 3, 3, "sss", "", FUTURE),
    f("F.INV", 3, 3, "sss", "", FUTURE),
    f("F.INV.RT", 3, 3, "sss", "", FUTURE),
    f("F.TEST", 2, 2, "AA", "", FUTURE),
    f("FACT", 1, 1, "s", "", OLD),
    f("FACTDOUBLE", 1, 1, "s", "", OLD),
    f("FALSE", 0, 0, "", "", OLD),
    f("FDIST", 3, 3, "sss", "", OLD),
    f("FIELDVALUE", 2, 2, "ss", "", FUTURE | SERVICE),
    f("FILTER", 2, 3, "AAA", "", WS | ARRAY),
    f("FILTERXML", 2, 2, "ss", "", FUTURE | ARRAY),
    f("FIND", 2, 3, "sss", "", OLD),
    f("FINDB", 2, 3, "sss", "", OLD),
    f("FINV", 3, 3, "sss", "", OLD),
    f("FISHER", 1, 1, "s", "", OLD),
    f("FISHERINV", 1, 1, "s", "", OLD),
    f("FIXED", 1, 3, "sss", "", OLD),
    f("FLOOR", 2, 2, "ss", "", OLD),
    f("FLOOR.MATH", 1, 3, "sss", "", FUTURE),
    f("FLOOR.PRECISE", 1, 2, "ss", "", FUTURE),
    f("FORECAST", 3, 3, "sAA", "", OLD),
    f("FORECAST.ETS", 3, 6, "sAAsss", "", FUTURE),
    f("FORECAST.ETS.CONFINT", 3, 7, "sAAssss", "", FUTURE),
    f("FORECAST.ETS.SEASONALITY", 2, 4, "AAss", "", FUTURE),
    f("FORECAST.ETS.STAT", 3, 6, "AAssss", "", FUTURE),
    f("FORECAST.LINEAR", 3, 3, "sAA", "", FUTURE),
    f("FORMULATEXT", 1, 1, "r", "", FUTURE),
    f("FREQUENCY", 2, 2, "AA", "", OLD | ARRAY),
    f("FTEST", 2, 2, "AA", "", OLD),
    f("FV", 3, 5, "sssss", "", OLD),
    f("FVSCHEDULE", 2, 2, "sa", "", OLD),
    f("GAMMA", 1, 1, "s", "", FUTURE),
    f("GAMMA.DIST", 4, 4, "ssss", "", FUTURE),
    f("GAMMA.INV", 3, 3, "sss", "", FUTURE),
    f("GAMMADIST", 4, 4, "ssss", "", OLD),
    f("GAMMAINV", 3, 3, "sss", "", OLD),
    f("GAMMALN", 1, 1, "s", "", OLD),
    f("GAMMALN.PRECISE", 1, 1, "s", "", FUTURE),
    f("GAUSS", 1, 1, "s", "", FUTURE),
    f("GCD", 1, 255, "a", "a", OLD),
    f("GEOMEAN", 1, 255, "a", "a", OLD),
    f("GESTEP", 1, 2, "ss", "", OLD),
    f("GETPIVOTDATA", 2, 254, "sr", "s", OLD),
    f("GROUPBY", 3, 8, "AAlssaAs", "", FUTURE | ARRAY),
    f("GROWTH", 1, 4, "AAAs", "", OLD | ARRAY),
    f("HARMEAN", 1, 255, "a", "a", OLD),
    f("HEX2BIN", 1, 2, "ss", "", OLD),
    f("HEX2DEC", 1, 1, "s", "", OLD),
    f("HEX2OCT", 1, 2, "ss", "", OLD),
    f("HLOOKUP", 3, 4, "sass", "", OLD),
    f("HOUR", 1, 1, "s", "", OLD),
    f("HSTACK", 1, 254, "A", "A", FUTURE | ARRAY),
    f("HYPERLINK", 1, 2, "ss", "", OLD),
    f("HYPGEOM.DIST", 5, 5, "sssss", "", FUTURE),
    f("HYPGEOMDIST", 4, 4, "ssss", "", OLD),
    f("IF", 1, 3, "snn", "", OLD),
    f("IFERROR", 2, 2, "sn", "", OLD),
    f("IFNA", 2, 2, "sn", "", FUTURE),
    f("IFS", 2, 254, "", "sn", FUTURE),
    f("IMABS", 1, 1, "s", "", OLD),
    f("IMAGE", 1, 5, "sssss", "", FUTURE | SERVICE),
    f("IMAGINARY", 1, 1, "s", "", OLD),
    f("IMARGUMENT", 1, 1, "s", "", OLD),
    f("IMCONJUGATE", 1, 1, "s", "", OLD),
    f("IMCOS", 1, 1, "s", "", OLD),
    f("IMCOSH", 1, 1, "s", "", FUTURE),
    f("IMCOT", 1, 1, "s", "", FUTURE),
    f("IMCSC", 1, 1, "s", "", FUTURE),
    f("IMCSCH", 1, 1, "s", "", FUTURE),
    f("IMDIV", 2, 2, "ss", "", OLD),
    f("IMEXP", 1, 1, "s", "", OLD),
    f("IMLN", 1, 1, "s", "", OLD),
    f("IMLOG10", 1, 1, "s", "", OLD),
    f("IMLOG2", 1, 1, "s", "", OLD),
    f("IMPOWER", 2, 2, "ss", "", OLD),
    f("IMPRODUCT", 1, 255, "a", "a", OLD),
    f("IMREAL", 1, 1, "s", "", OLD),
    f("IMSEC", 1, 1, "s", "", FUTURE),
    f("IMSECH", 1, 1, "s", "", FUTURE),
    f("IMSIN", 1, 1, "s", "", OLD),
    f("IMSINH", 1, 1, "s", "", FUTURE),
    f("IMSQRT", 1, 1, "s", "", OLD),
    f("IMSUB", 2, 2, "ss", "", OLD),
    f("IMSUM", 1, 255, "a", "a", OLD),
    f("IMTAN", 1, 1, "s", "", FUTURE),
    f("INDEX", 2, 4, "Asss", "", OLD),
    f("INDIRECT", 1, 2, "nn", "", OLD),
    f("INFO", 1, 1, "s", "", OLD | VOLATILE),
    f("INT", 1, 1, "s", "", OLD),
    f("INTERCEPT", 2, 2, "AA", "", OLD),
    f("INTRATE", 4, 5, "sssss", "", OLD),
    f("IPMT", 4, 6, "ssssss", "", OLD),
    f("IRR", 1, 2, "as", "", OLD),
    f("ISBLANK", 1, 1, "s", "", OLD),
    f("ISERR", 1, 1, "s", "", OLD),
    f("ISERROR", 1, 1, "s", "", OLD),
    f("ISEVEN", 1, 1, "s", "", OLD),
    f("ISFORMULA", 1, 1, "r", "", FUTURE),
    f("ISLOGICAL", 1, 1, "s", "", OLD),
    f("ISNA", 1, 1, "s", "", OLD),
    f("ISNONTEXT", 1, 1, "s", "", OLD),
    f("ISNUMBER", 1, 1, "s", "", OLD),
    f("ISO.CEILING", 1, 2, "ss", "", OLD),
    f("ISODD", 1, 1, "s", "", OLD),
    f("ISOMITTED", 1, 1, "n", "", FUTURE),
    f("ISOWEEKNUM", 1, 1, "s", "", FUTURE),
    f("ISPMT", 4, 4, "ssss", "", OLD),
    f("ISREF", 1, 1, "r", "", OLD),
    f("ISTEXT", 1, 1, "s", "", OLD),
    f("JIS", 1, 1, "s", "", OLD),
    f("KURT", 1, 255, "a", "a", OLD),
    f("LAMBDA", 1, 254, "n", "n", FUTURE),
    f("LARGE", 2, 2, "as", "", OLD),
    f("LCM", 1, 255, "a", "a", OLD),
    f("LEFT", 1, 2, "ss", "", OLD),
    f("LEFTB", 1, 2, "ss", "", OLD),
    f("LEN", 1, 1, "s", "", OLD),
    f("LENB", 1, 1, "s", "", OLD),
    f("LET", 3, 253, "n", "n", FUTURE),
    f("LINEST", 1, 4, "AAss", "", OLD | ARRAY),
    f("LN", 1, 1, "s", "", OLD),
    f("LOG", 1, 2, "ss", "", OLD),
    f("LOG10", 1, 1, "s", "", OLD),
    f("LOGEST", 1, 4, "AAss", "", OLD | ARRAY),
    f("LOGINV", 3, 3, "sss", "", OLD),
    f("LOGNORM.DIST", 4, 4, "ssss", "", FUTURE),
    f("LOGNORM.INV", 3, 3, "sss", "", FUTURE),
    f("LOGNORMDIST", 3, 3, "sss", "", OLD),
    f("LOOKUP", 2, 3, "sAA", "", OLD),
    f("LOWER", 1, 1, "s", "", OLD),
    f("MAKEARRAY", 3, 3, "ssl", "", FUTURE | ARRAY),
    f("MAP", 2, 254, "A", "A", FUTURE | ARRAY),
    f("MATCH", 2, 3, "sas", "", OLD),
    f("MAX", 1, 255, "a", "a", OLD),
    f("MAXA", 1, 255, "a", "a", OLD),
    f("MAXIFS", 3, 255, "a", "as", FUTURE),
    f("MDETERM", 1, 1, "A", "", OLD),
    f("MDURATION", 5, 6, "ssssss", "", OLD),
    f("MEDIAN", 1, 255, "a", "a", OLD),
    f("MID", 3, 3, "sss", "", OLD),
    f("MIDB", 3, 3, "sss", "", OLD),
    f("MIN", 1, 255, "a", "a", OLD),
    f("MINA", 1, 255, "a", "a", OLD),
    f("MINIFS", 3, 255, "a", "as", FUTURE),
    f("MINUTE", 1, 1, "s", "", OLD),
    f("MINVERSE", 1, 1, "A", "", OLD | ARRAY),
    f("MIRR", 3, 3, "ass", "", OLD),
    f("MMULT", 2, 2, "AA", "", OLD | ARRAY),
    f("MOD", 2, 2, "ss", "", OLD),
    f("MODE", 1, 255, "a", "a", OLD),
    f("MODE.MULT", 1, 255, "a", "a", FUTURE | ARRAY),
    f("MODE.SNGL", 1, 255, "a", "a", FUTURE),
    f("MONTH", 1, 1, "s", "", OLD),
    f("MROUND", 2, 2, "ss", "", OLD),
    f("MULTINOMIAL", 1, 255, "a", "a", OLD),
    f("MUNIT", 1, 1, "s", "", FUTURE | ARRAY),
    f("N", 1, 1, "a", "", OLD),
    f("NA", 0, 0, "", "", OLD),
    f("NEGBINOM.DIST", 4, 4, "ssss", "", FUTURE),
    f("NEGBINOMDIST", 3, 3, "sss", "", OLD),
    f("NETWORKDAYS", 2, 3, "ssa", "", OLD),
    f("NETWORKDAYS.INTL", 2, 4, "sssa", "", OLD),
    f("NOMINAL", 2, 2, "ss", "", OLD),
    f("NORM.DIST", 4, 4, "ssss", "", FUTURE),
    f("NORM.INV", 3, 3, "sss", "", FUTURE),
    f("NORM.S.DIST", 2, 2, "ss", "", FUTURE),
    f("NORM.S.INV", 1, 1, "s", "", FUTURE),
    f("NORMDIST", 4, 4, "ssss", "", OLD),
    f("NORMINV", 3, 3, "sss", "", OLD),
    f("NORMSDIST", 1, 1, "s", "", OLD),
    f("NORMSINV", 1, 1, "s", "", OLD),
    f("NOT", 1, 1, "s", "", OLD),
    f("NOW", 0, 0, "", "", OLD | VOLATILE),
    f("NPER", 3, 5, "sssss", "", OLD),
    f("NPV", 2, 255, "sa", "a", OLD),
    f("NUMBERVALUE", 1, 3, "sss", "", FUTURE),
    f("OCT2BIN", 1, 2, "ss", "", OLD),
    f("OCT2DEC", 1, 1, "s", "", OLD),
    f("OCT2HEX", 1, 2, "ss", "", OLD),
    f("ODD", 1, 1, "s", "", OLD),
    f("ODDFPRICE", 8, 9, "sssssssss", "", OLD),
    f("ODDFYIELD", 8, 9, "sssssssss", "", OLD),
    f("ODDLPRICE", 7, 8, "ssssssss", "", OLD),
    f("ODDLYIELD", 7, 8, "ssssssss", "", OLD),
    f("OFFSET", 3, 5, "rnnnn", "", OLD),
    f("OR", 1, 255, "a", "a", OLD),
    f("PDURATION", 3, 3, "sss", "", FUTURE),
    f("PEARSON", 2, 2, "AA", "", OLD),
    f("PERCENTILE", 2, 2, "as", "", OLD),
    f("PERCENTILE.EXC", 2, 2, "as", "", FUTURE),
    f("PERCENTILE.INC", 2, 2, "as", "", FUTURE),
    f("PERCENTOF", 2, 2, "aa", "", FUTURE),
    f("PERCENTRANK", 2, 3, "ass", "", OLD),
    f("PERCENTRANK.EXC", 2, 3, "ass", "", FUTURE),
    f("PERCENTRANK.INC", 2, 3, "ass", "", FUTURE),
    f("PERMUT", 2, 2, "ss", "", OLD),
    f("PERMUTATIONA", 2, 2, "ss", "", FUTURE),
    f("PHI", 1, 1, "s", "", FUTURE),
    f("PHONETIC", 1, 1, "a", "", OLD),
    f("PI", 0, 0, "", "", OLD),
    f("PIVOTBY", 4, 11, "AAAlssasaAs", "", FUTURE | ARRAY),
    f("PMT", 3, 5, "sssss", "", OLD),
    f("POISSON", 3, 3, "sss", "", OLD),
    f("POISSON.DIST", 3, 3, "sss", "", FUTURE),
    f("POWER", 2, 2, "ss", "", OLD),
    f("PPMT", 4, 6, "ssssss", "", OLD),
    f("PRICE", 6, 7, "sssssss", "", OLD),
    f("PRICEDISC", 4, 5, "sssss", "", OLD),
    f("PRICEMAT", 5, 6, "ssssss", "", OLD),
    f("PROB", 3, 4, "AAss", "", OLD),
    f("PRODUCT", 1, 255, "a", "a", OLD),
    f("PROPER", 1, 1, "s", "", OLD),
    f("PV", 3, 5, "sssss", "", OLD),
    f("PY", 2, 255, "nn", "n", WS | SERVICE),
    f("QUARTILE", 2, 2, "as", "", OLD),
    f("QUARTILE.EXC", 2, 2, "as", "", FUTURE),
    f("QUARTILE.INC", 2, 2, "as", "", FUTURE),
    f("QUOTIENT", 2, 2, "ss", "", OLD),
    f("RADIANS", 1, 1, "s", "", OLD),
    f("RAND", 0, 0, "", "", OLD | VOLATILE),
    f("RANDARRAY", 0, 5, "sssss", "", FUTURE | ARRAY | VOLATILE),
    f("RANDBETWEEN", 2, 2, "ss", "", OLD | VOLATILE),
    f("RANK", 2, 3, "sas", "", OLD),
    f("RANK.AVG", 2, 3, "sas", "", FUTURE),
    f("RANK.EQ", 2, 3, "sas", "", FUTURE),
    f("RATE", 3, 6, "ssssss", "", OLD),
    f("RECEIVED", 4, 5, "sssss", "", OLD),
    f("REDUCE", 3, 3, "nAl", "", FUTURE | ARRAY),
    f("REGEXEXTRACT", 2, 4, "ssss", "", FUTURE | ARRAY),
    f("REGEXREPLACE", 3, 5, "sssss", "", FUTURE),
    f("REGEXTEST", 2, 3, "sss", "", FUTURE),
    f("REGISTER.ID", 2, 3, "sss", "", OLD | SERVICE),
    f("REPLACE", 4, 4, "ssss", "", OLD),
    f("REPLACEB", 4, 4, "ssss", "", OLD),
    f("REPT", 2, 2, "ss", "", OLD),
    f("RIGHT", 1, 2, "ss", "", OLD),
    f("RIGHTB", 1, 2, "ss", "", OLD),
    f("ROMAN", 1, 2, "ss", "", OLD),
    f("ROUND", 2, 2, "ss", "", OLD),
    f("ROUNDDOWN", 2, 2, "ss", "", OLD),
    f("ROUNDUP", 2, 2, "ss", "", OLD),
    f("ROW", 0, 1, "r", "", OLD),
    f("ROWS", 1, 1, "a", "", OLD),
    f("RRI", 3, 3, "sss", "", FUTURE),
    f("RSQ", 2, 2, "AA", "", OLD),
    f("RTD", 3, 255, "sss", "s", OLD | SERVICE),
    f("SCAN", 3, 3, "nAl", "", FUTURE | ARRAY),
    f("SEARCH", 2, 3, "sss", "", OLD),
    f("SEARCHB", 2, 3, "sss", "", OLD),
    f("SEC", 1, 1, "s", "", FUTURE),
    f("SECH", 1, 1, "s", "", FUTURE),
    f("SECOND", 1, 1, "s", "", OLD),
    f("SEQUENCE", 1, 4, "ssss", "", FUTURE | ARRAY),
    f("SERIESSUM", 4, 4, "sssa", "", OLD),
    f("SHEET", 0, 1, "r", "", FUTURE | VOLATILE),
    f("SHEETS", 0, 1, "r", "", FUTURE | VOLATILE),
    f("SIGN", 1, 1, "s", "", OLD),
    f("SIN", 1, 1, "s", "", OLD),
    f("SINGLE", 1, 1, "r", "", FUTURE),
    f("SINH", 1, 1, "s", "", OLD),
    f("SKEW", 1, 255, "a", "a", OLD),
    f("SKEW.P", 1, 255, "a", "a", FUTURE),
    f("SLN", 3, 3, "sss", "", OLD),
    f("SLOPE", 2, 2, "AA", "", OLD),
    f("SMALL", 2, 2, "as", "", OLD),
    f("SORT", 1, 4, "AAAs", "", WS | ARRAY),
    f("SORTBY", 2, 255, "AA", "sA", FUTURE | ARRAY),
    f("SQRT", 1, 1, "s", "", OLD),
    f("SQRTPI", 1, 1, "s", "", OLD),
    f("STANDARDIZE", 3, 3, "sss", "", OLD),
    f("STDEV", 1, 255, "a", "a", OLD),
    f("STDEV.P", 1, 255, "a", "a", FUTURE),
    f("STDEV.S", 1, 255, "a", "a", FUTURE),
    f("STDEVA", 1, 255, "a", "a", OLD),
    f("STDEVP", 1, 255, "a", "a", OLD),
    f("STDEVPA", 1, 255, "a", "a", OLD),
    f("STEYX", 2, 2, "AA", "", OLD),
    f("STOCKHISTORY", 2, 11, "sssssssssss", "", FUTURE | SERVICE),
    f("SUBSTITUTE", 3, 4, "ssss", "", OLD),
    f("SUBTOTAL", 2, 255, "sa", "a", OLD),
    f("SUM", 1, 255, "a", "a", OLD),
    f("SUMIF", 2, 3, "asa", "", OLD),
    f("SUMIFS", 3, 255, "a", "as", OLD),
    f("SUMPRODUCT", 1, 255, "A", "A", OLD),
    f("SUMSQ", 1, 255, "a", "a", OLD),
    f("SUMX2MY2", 2, 2, "AA", "", OLD),
    f("SUMX2PY2", 2, 2, "AA", "", OLD),
    f("SUMXMY2", 2, 2, "AA", "", OLD),
    f("SWITCH", 3, 254, "n", "n", FUTURE),
    f("SYD", 4, 4, "ssss", "", OLD),
    f("T", 1, 1, "a", "", OLD),
    f("T.DIST", 3, 3, "sss", "", FUTURE),
    f("T.DIST.2T", 2, 2, "ss", "", FUTURE),
    f("T.DIST.RT", 2, 2, "ss", "", FUTURE),
    f("T.INV", 2, 2, "ss", "", FUTURE),
    f("T.INV.2T", 2, 2, "ss", "", FUTURE),
    f("T.TEST", 4, 4, "AAss", "", FUTURE),
    f("TAKE", 2, 3, "Ass", "", FUTURE | ARRAY),
    f("TAN", 1, 1, "s", "", OLD),
    f("TANH", 1, 1, "s", "", OLD),
    f("TBILLEQ", 3, 3, "sss", "", OLD),
    f("TBILLPRICE", 3, 3, "sss", "", OLD),
    f("TBILLYIELD", 3, 3, "sss", "", OLD),
    f("TDIST", 3, 3, "sss", "", OLD),
    f("TEXT", 2, 2, "ss", "", OLD),
    f("TEXTAFTER", 2, 6, "sassss", "", FUTURE),
    f("TEXTBEFORE", 2, 6, "sassss", "", FUTURE),
    f("TEXTJOIN", 3, 254, "asa", "a", FUTURE),
    f("TEXTSPLIT", 2, 6, "saasss", "", FUTURE | ARRAY),
    f("TIME", 3, 3, "sss", "", OLD),
    f("TIMEVALUE", 1, 1, "s", "", OLD),
    f("TINV", 2, 2, "ss", "", OLD),
    f("TOCOL", 1, 3, "Ass", "", FUTURE | ARRAY),
    f("TODAY", 0, 0, "", "", OLD | VOLATILE),
    f("TOROW", 1, 3, "Ass", "", FUTURE | ARRAY),
    f("TRANSLATE", 1, 3, "sss", "", FUTURE | SERVICE),
    f("TRANSPOSE", 1, 1, "A", "", OLD | ARRAY),
    f("TREND", 1, 4, "AAAs", "", OLD | ARRAY),
    f("TRIM", 1, 1, "s", "", OLD),
    f("TRIMMEAN", 2, 2, "as", "", OLD),
    f("TRIMRANGE", 1, 3, "ass", "", FUTURE | ARRAY),
    f("TRUE", 0, 0, "", "", OLD),
    f("TRUNC", 1, 2, "ss", "", OLD),
    f("TTEST", 4, 4, "AAss", "", OLD),
    f("TYPE", 1, 1, "a", "", OLD),
    f("UNICHAR", 1, 1, "s", "", FUTURE),
    f("UNICODE", 1, 1, "s", "", FUTURE),
    f("UNIQUE", 1, 3, "Ass", "", FUTURE | ARRAY),
    f("UPPER", 1, 1, "s", "", OLD),
    f("VALUE", 1, 1, "s", "", OLD),
    f("VALUETOTEXT", 1, 2, "ss", "", FUTURE),
    f("VAR", 1, 255, "a", "a", OLD),
    f("VAR.P", 1, 255, "a", "a", FUTURE),
    f("VAR.S", 1, 255, "a", "a", FUTURE),
    f("VARA", 1, 255, "a", "a", OLD),
    f("VARP", 1, 255, "a", "a", OLD),
    f("VARPA", 1, 255, "a", "a", OLD),
    f("VDB", 5, 7, "sssssss", "", OLD),
    f("VLOOKUP", 3, 4, "sass", "", OLD),
    f("VSTACK", 1, 254, "A", "A", FUTURE | ARRAY),
    f("WEBSERVICE", 1, 1, "s", "", FUTURE | SERVICE),
    f("WEEKDAY", 1, 2, "ss", "", OLD),
    f("WEEKNUM", 1, 2, "ss", "", OLD),
    f("WEIBULL", 4, 4, "ssss", "", OLD),
    f("WEIBULL.DIST", 4, 4, "ssss", "", FUTURE),
    f("WORKDAY", 2, 3, "ssa", "", OLD),
    f("WORKDAY.INTL", 2, 4, "sssa", "", OLD),
    f("WRAPCOLS", 2, 3, "Ass", "", FUTURE | ARRAY),
    f("WRAPROWS", 2, 3, "Ass", "", FUTURE | ARRAY),
    f("XIRR", 2, 3, "aas", "", OLD),
    f("XLOOKUP", 3, 6, "saanss", "", FUTURE),
    f("XMATCH", 2, 4, "sass", "", FUTURE),
    f("XNPV", 3, 3, "saa", "", OLD),
    f("XOR", 1, 254, "a", "a", FUTURE),
    f("YEAR", 1, 1, "s", "", OLD),
    f("YEARFRAC", 2, 3, "sss", "", OLD),
    f("YIELD", 6, 7, "sssssss", "", OLD),
    f("YIELDDISC", 4, 5, "sssss", "", OLD),
    f("YIELDMAT", 5, 6, "ssssss", "", OLD),
    f("Z.TEST", 2, 3, "ass", "", FUTURE),
    f("ZTEST", 2, 3, "ass", "", OLD),
    f("_TRO_ALL", 1, 1, "r", "", FUTURE | ARRAY),
    f("_TRO_LEADING", 1, 1, "r", "", FUTURE | ARRAY),
    f("_TRO_TRAILING", 1, 1, "r", "", FUTURE | ARRAY),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{eval, Book, V};

    /// Each has code that works it out, here or in `eval.rs`.
    #[test]
    fn every_function_is_worked_out() {
        use crate::eval::Values;
        struct Asked(Values, bool);
        impl Book for Asked {
            fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V {
                self.0.cell(sheet, row, col)
            }
            fn extent(&self, sheet: Option<&str>, whole: (bool, u32, u32)) -> Option<(u32, u32)> {
                self.0.extent(sheet, whole)
            }
            fn name(&self, _: Option<&str>, _: &str) -> Option<Expr> {
                None
            }
            fn date_system(&self) -> crate::DateSystem {
                Default::default()
            }
            fn now(&self) -> Option<f64> {
                Some(46000.0)
            }
            fn unsupported(&mut self) {
                self.1 = true;
            }
        }
        for f in FUNCTIONS {
            let mut book = Asked(Values::default(), false);
            let args = vec![Expr::Number(1.0); f.min.into()];
            let v = eval(&Expr::Call(f.name.into(), args), &mut book);
            assert!(v != V::Err("#NAME?") || f.name == "LET", "{}", f.name);
            assert_eq!(book.1, f.needs_service(), "{}", f.name);
        }
    }

    /// Numbers in every cell, in a plain formula.
    struct Numbers;
    impl Book for Numbers {
        fn cell(&mut self, _: Option<&str>, row: u32, col: u32) -> V {
            V::Num(f64::from(row * row + 2 * row + 3 * col + 1))
        }
        fn extent(&self, _: Option<&str>, _: (bool, u32, u32)) -> Option<(u32, u32)> {
            Some((9, 9))
        }
        fn name(&self, _: Option<&str>, _: &str) -> Option<Expr> {
            None
        }
        fn date_system(&self) -> crate::DateSystem {
            Default::default()
        }
        fn now(&self) -> Option<f64> {
            Some(46000.0)
        }
    }

    /// An argument the table says is a whole array is one even if it has to be worked out, in a
    /// formula that isn't an array itself.
    #[test]
    fn whole_arrays_are_worked_out_whole() {
        let work_out = |text: &str| format!("{:?}", eval(&crate::parse_formula(text), &mut Numbers));
        // Those whose other arguments can't all be 1.
        let whole = |name: &str| {
            match name {
                "FORECAST.ETS" => "FORECAST.ETS(6,#,{1;2;3;4})",
                "FORECAST.ETS.CONFINT" => "FORECAST.ETS.CONFINT(6,#,{1;2;3;4})",
                "FORECAST.ETS.SEASONALITY" => "FORECAST.ETS.SEASONALITY(#,{1;2;3;4})",
                "FORECAST.ETS.STAT" => "FORECAST.ETS.STAT(#,{1;2;3;4},1)",
                "PROB" => "PROB(#,#/30,1,9)",
                "MMULT" => "MMULT(#,TRANSPOSE(#))",
                "MDETERM" | "MINVERSE" => return format!("{name}(B1:C2)"),
                "FILTER" => "FILTER(#,#>3)",
                "GROUPBY" => "GROUPBY(#,#,SUM)",
                "PIVOTBY" => "PIVOTBY(#,#,#,SUM)",
                "MAP" => "MAP(#,LAMBDA(x,x+1))",
                "BYROW" => "BYROW(#,LAMBDA(x,SUM(x)))",
                "BYCOL" => "BYCOL(#,LAMBDA(x,SUM(x)))",
                "REDUCE" => "REDUCE(0,#,LAMBDA(a,b,a+b))",
                "SCAN" => "SCAN(0,#,LAMBDA(a,b,a+b))",
                "T.TEST" | "TTEST" => return format!("{name}(A1:A4,{{1;2;4;9}},1,2)"),
                "SORT" => "SORT(#,1)",
                "SORTBY" => "SORTBY(#,#,-1)",
                "EXPAND" => "EXPAND(#,4,1)",
                "INDEX" => "INDEX(#,2)",
                "LOOKUP" => "LOOKUP(8,#)",
                "WRAPROWS" | "WRAPCOLS" => return format!("{name}(A1:A4,2)"),
                _ => return String::new(),
            }
            .replace('#', "A1:A4")
        };
        let mut wrong = Vec::new();
        for f in FUNCTIONS.iter().filter(|f| !f.needs_service()) {
            let some = (0..usize::from(f.min).max(2).min(f.max.into())).map(|i| if f.param(i) == b'A' { "A1:A4" } else { "1" });
            let plain = match whole(f.name) {
                known if !known.is_empty() => known,
                _ => format!("{}({})", f.name, some.collect::<Vec<_>>().join(",")),
            };
            if !plain.contains(':') {
                continue;
            }
            let calculated = plain.replace("A1:A4", "(A1:A4*1)").replace("B1:C2", "(B1:C2*1)");
            let wanted = work_out(&plain);
            let got = work_out(&calculated);
            if wanted.contains("Err") || got != wanted {
                wrong.push(format!("{plain} is {wanted}, and worked out {got}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn the_formula_bar_lists_the_same_functions() {
        assert!(FUNCTIONS.is_sorted_by(|a, b| a.name < b.name));
        // Listed as `f('Maths', 'SUM', …)`, without the ones only files have.
        let listed = include_str!("../../../src/engine/sheets/functions.ts");
        let mut listed: Vec<&str> = listed.lines().filter_map(|l| l.trim_start().strip_prefix("f('")?.split('\'').nth(2)).collect();
        listed.sort_unstable();
        let own = |name: &str| !matches!(name, "ANCHORARRAY" | "SINGLE") && !name.starts_with('_');
        let known: Vec<&str> = FUNCTIONS.iter().map(|f| f.name).filter(|n| own(n)).collect();
        assert_eq!(known, listed);
    }
}
