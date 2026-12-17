// Reading a formula while it is typed: the function name before the caret, the
// call the caret is in, and the cell references. Ported from main's
// src/engine/sheets/formula.ts and functions.ts. Offsets are UTF-8 bytes.

pub struct Function {
    pub name: &'static str,
    /// Arguments as Excel writes them, optional ones in brackets.
    pub args: &'static [&'static str],
    pub about: &'static str,
    pub group: &'static str,
}

/// The worksheet functions the engine evaluates (crates/office-sheets/src/eval.rs).
pub const FUNCTIONS: &[Function] = &[
    Function {
        name: "SUM",
        args: &["number1", "[number2]", "…"],
        about: "Adds numbers and ranges.",
        group: "Maths",
    },
    Function {
        name: "PRODUCT",
        args: &["number1", "[number2]", "…"],
        about: "Multiplies numbers together.",
        group: "Maths",
    },
    Function {
        name: "SUMPRODUCT",
        args: &["array1", "[array2]", "…"],
        about: "Multiplies matching items in ranges and adds the results.",
        group: "Maths",
    },
    Function {
        name: "SUMIF",
        args: &["range", "criteria", "[sum_range]"],
        about: "Adds the cells that meet a condition.",
        group: "Maths",
    },
    Function {
        name: "ABS",
        args: &["number"],
        about: "The number without its sign.",
        group: "Maths",
    },
    Function {
        name: "INT",
        args: &["number"],
        about: "Rounds down to a whole number.",
        group: "Maths",
    },
    Function {
        name: "SIGN",
        args: &["number"],
        about: "1 for positive, -1 for negative, 0 for zero.",
        group: "Maths",
    },
    Function {
        name: "SQRT",
        args: &["number"],
        about: "The square root.",
        group: "Maths",
    },
    Function {
        name: "POWER",
        args: &["number", "power"],
        about: "A number raised to a power.",
        group: "Maths",
    },
    Function {
        name: "MOD",
        args: &["number", "divisor"],
        about: "The remainder after dividing.",
        group: "Maths",
    },
    Function {
        name: "ROUND",
        args: &["number", "num_digits"],
        about: "Rounds to a number of digits.",
        group: "Maths",
    },
    Function {
        name: "ROUNDUP",
        args: &["number", "num_digits"],
        about: "Rounds away from zero.",
        group: "Maths",
    },
    Function {
        name: "ROUNDDOWN",
        args: &["number", "num_digits"],
        about: "Rounds toward zero.",
        group: "Maths",
    },
    Function {
        name: "PI",
        args: &[],
        about: "The number π.",
        group: "Maths",
    },
    Function {
        name: "LN",
        args: &["number"],
        about: "The natural logarithm.",
        group: "Maths",
    },
    Function {
        name: "LOG10",
        args: &["number"],
        about: "The base-10 logarithm.",
        group: "Maths",
    },
    Function {
        name: "EXP",
        args: &["number"],
        about: "e raised to a power.",
        group: "Maths",
    },
    Function {
        name: "SUMIFS",
        args: &[
            "sum_range",
            "criteria_range1",
            "criteria1",
            "[criteria_range2]",
            "[criteria2]",
            "…",
        ],
        about: "Adds cells that meet every condition.",
        group: "Maths",
    },
    Function {
        name: "CEILING",
        args: &["number", "significance"],
        about: "Rounds up to a multiple.",
        group: "Maths",
    },
    Function {
        name: "CEILING.MATH",
        args: &["number", "[significance]", "[mode]"],
        about: "Rounds up to a multiple with a choice for negative numbers.",
        group: "Maths",
    },
    Function {
        name: "FLOOR",
        args: &["number", "significance"],
        about: "Rounds down to a multiple.",
        group: "Maths",
    },
    Function {
        name: "FLOOR.MATH",
        args: &["number", "[significance]", "[mode]"],
        about: "Rounds down to a multiple with a choice for negative numbers.",
        group: "Maths",
    },
    Function {
        name: "MROUND",
        args: &["number", "multiple"],
        about: "Rounds to the nearest multiple.",
        group: "Maths",
    },
    Function {
        name: "TRUNC",
        args: &["number", "[num_digits]"],
        about: "Truncates a number to a number of digits.",
        group: "Maths",
    },
    Function {
        name: "LOG",
        args: &["number", "[base]"],
        about: "The logarithm in a chosen base.",
        group: "Maths",
    },
    Function {
        name: "EVEN",
        args: &["number"],
        about: "Rounds away from zero to an even integer.",
        group: "Maths",
    },
    Function {
        name: "ODD",
        args: &["number"],
        about: "Rounds away from zero to an odd integer.",
        group: "Maths",
    },
    Function {
        name: "RAND",
        args: &[],
        about: "A random number from zero up to one.",
        group: "Maths",
    },
    Function {
        name: "RANDBETWEEN",
        args: &["bottom", "top"],
        about: "A random integer between two bounds.",
        group: "Maths",
    },
    Function {
        name: "SUMSQ",
        args: &["number1", "[number2]", "…"],
        about: "Adds the squares of numbers.",
        group: "Maths",
    },
    Function {
        name: "QUOTIENT",
        args: &["numerator", "denominator"],
        about: "The integer part of a division.",
        group: "Maths",
    },
    Function {
        name: "GCD",
        args: &["number1", "[number2]", "…"],
        about: "The greatest common divisor.",
        group: "Maths",
    },
    Function {
        name: "LCM",
        args: &["number1", "[number2]", "…"],
        about: "The least common multiple.",
        group: "Maths",
    },
    Function {
        name: "FACT",
        args: &["number"],
        about: "The factorial of a nonnegative integer.",
        group: "Maths",
    },
    Function {
        name: "DEGREES",
        args: &["angle"],
        about: "Converts radians to degrees.",
        group: "Maths",
    },
    Function {
        name: "RADIANS",
        args: &["angle"],
        about: "Converts degrees to radians.",
        group: "Maths",
    },
    Function {
        name: "SIN",
        args: &["number"],
        about: "The sine of an angle in radians.",
        group: "Maths",
    },
    Function {
        name: "COS",
        args: &["number"],
        about: "The cosine of an angle in radians.",
        group: "Maths",
    },
    Function {
        name: "TAN",
        args: &["number"],
        about: "The tangent of an angle in radians.",
        group: "Maths",
    },
    Function {
        name: "ASIN",
        args: &["number"],
        about: "The inverse sine in radians.",
        group: "Maths",
    },
    Function {
        name: "ACOS",
        args: &["number"],
        about: "The inverse cosine in radians.",
        group: "Maths",
    },
    Function {
        name: "ATAN",
        args: &["number"],
        about: "The inverse tangent in radians.",
        group: "Maths",
    },
    Function {
        name: "ATAN2",
        args: &["x_num", "y_num"],
        about: "The angle of a point from the positive x axis.",
        group: "Maths",
    },
    Function {
        name: "AVERAGE",
        args: &["number1", "[number2]", "…"],
        about: "The mean of the numbers.",
        group: "Statistics",
    },
    Function {
        name: "AVERAGEIF",
        args: &["range", "criteria", "[average_range]"],
        about: "The mean of the cells that meet a condition.",
        group: "Statistics",
    },
    Function {
        name: "MIN",
        args: &["number1", "[number2]", "…"],
        about: "The smallest number.",
        group: "Statistics",
    },
    Function {
        name: "MAX",
        args: &["number1", "[number2]", "…"],
        about: "The largest number.",
        group: "Statistics",
    },
    Function {
        name: "COUNT",
        args: &["value1", "[value2]", "…"],
        about: "How many cells hold numbers.",
        group: "Statistics",
    },
    Function {
        name: "COUNTA",
        args: &["value1", "[value2]", "…"],
        about: "How many cells aren’t empty.",
        group: "Statistics",
    },
    Function {
        name: "COUNTBLANK",
        args: &["range"],
        about: "How many cells are empty.",
        group: "Statistics",
    },
    Function {
        name: "COUNTIF",
        args: &["range", "criteria"],
        about: "How many cells meet a condition.",
        group: "Statistics",
    },
    Function {
        name: "COUNTIFS",
        args: &[
            "criteria_range1",
            "criteria1",
            "[criteria_range2]",
            "[criteria2]",
            "…",
        ],
        about: "Counts cells that meet every condition.",
        group: "Statistics",
    },
    Function {
        name: "AVERAGEIFS",
        args: &[
            "average_range",
            "criteria_range1",
            "criteria1",
            "[criteria_range2]",
            "[criteria2]",
            "…",
        ],
        about: "The mean of cells that meet every condition.",
        group: "Statistics",
    },
    Function {
        name: "MAXIFS",
        args: &[
            "max_range",
            "criteria_range1",
            "criteria1",
            "[criteria_range2]",
            "[criteria2]",
            "…",
        ],
        about: "The largest number that meets every condition.",
        group: "Statistics",
    },
    Function {
        name: "MINIFS",
        args: &[
            "min_range",
            "criteria_range1",
            "criteria1",
            "[criteria_range2]",
            "[criteria2]",
            "…",
        ],
        about: "The smallest number that meets every condition.",
        group: "Statistics",
    },
    Function {
        name: "MEDIAN",
        args: &["number1", "[number2]", "…"],
        about: "The middle number in a set.",
        group: "Statistics",
    },
    Function {
        name: "MODE",
        args: &["number1", "[number2]", "…"],
        about: "The most frequent number.",
        group: "Statistics",
    },
    Function {
        name: "MODE.SNGL",
        args: &["number1", "[number2]", "…"],
        about: "The most frequent number.",
        group: "Statistics",
    },
    Function {
        name: "STDEV",
        args: &["number1", "[number2]", "…"],
        about: "The sample standard deviation.",
        group: "Statistics",
    },
    Function {
        name: "STDEV.S",
        args: &["number1", "[number2]", "…"],
        about: "The sample standard deviation.",
        group: "Statistics",
    },
    Function {
        name: "STDEV.P",
        args: &["number1", "[number2]", "…"],
        about: "The population standard deviation.",
        group: "Statistics",
    },
    Function {
        name: "VAR",
        args: &["number1", "[number2]", "…"],
        about: "The sample variance.",
        group: "Statistics",
    },
    Function {
        name: "VAR.S",
        args: &["number1", "[number2]", "…"],
        about: "The sample variance.",
        group: "Statistics",
    },
    Function {
        name: "VAR.P",
        args: &["number1", "[number2]", "…"],
        about: "The population variance.",
        group: "Statistics",
    },
    Function {
        name: "LARGE",
        args: &["array", "k"],
        about: "The kth largest number.",
        group: "Statistics",
    },
    Function {
        name: "SMALL",
        args: &["array", "k"],
        about: "The kth smallest number.",
        group: "Statistics",
    },
    Function {
        name: "RANK",
        args: &["number", "ref", "[order]"],
        about: "The rank of a number, with ties sharing a rank.",
        group: "Statistics",
    },
    Function {
        name: "RANK.EQ",
        args: &["number", "ref", "[order]"],
        about: "The rank of a number, with ties sharing a rank.",
        group: "Statistics",
    },
    Function {
        name: "AVERAGEA",
        args: &["value1", "[value2]", "…"],
        about: "The mean including logical values and text in references.",
        group: "Statistics",
    },
    Function {
        name: "IF",
        args: &["logical_test", "[value_if_true]", "[value_if_false]"],
        about: "One value if a condition is true, another if it’s false.",
        group: "Logic",
    },
    Function {
        name: "IFERROR",
        args: &["value", "value_if_error"],
        about: "A value, or another if it’s an error.",
        group: "Logic",
    },
    Function {
        name: "IFNA",
        args: &["value", "value_if_na"],
        about: "A value, or another if it’s #N/A.",
        group: "Logic",
    },
    Function {
        name: "AND",
        args: &["logical1", "[logical2]", "…"],
        about: "TRUE if every argument is true.",
        group: "Logic",
    },
    Function {
        name: "OR",
        args: &["logical1", "[logical2]", "…"],
        about: "TRUE if any argument is true.",
        group: "Logic",
    },
    Function {
        name: "XOR",
        args: &["logical1", "[logical2]", "…"],
        about: "TRUE if an odd number of arguments are true.",
        group: "Logic",
    },
    Function {
        name: "NOT",
        args: &["logical"],
        about: "Reverses TRUE and FALSE.",
        group: "Logic",
    },
    Function {
        name: "TRUE",
        args: &[],
        about: "The value TRUE.",
        group: "Logic",
    },
    Function {
        name: "FALSE",
        args: &[],
        about: "The value FALSE.",
        group: "Logic",
    },
    Function {
        name: "IFS",
        args: &[
            "logical_test1",
            "value_if_true1",
            "[logical_test2]",
            "[value_if_true2]",
            "…",
        ],
        about: "The value for the first true condition.",
        group: "Logic",
    },
    Function {
        name: "SWITCH",
        args: &[
            "expression",
            "value1",
            "result1",
            "[value2]",
            "[result2]",
            "[default]",
        ],
        about: "The result for a matching value.",
        group: "Logic",
    },
    Function {
        name: "ISBLANK",
        args: &["value"],
        about: "TRUE if the cell is empty.",
        group: "Information",
    },
    Function {
        name: "ISNUMBER",
        args: &["value"],
        about: "TRUE if the value is a number.",
        group: "Information",
    },
    Function {
        name: "ISTEXT",
        args: &["value"],
        about: "TRUE if the value is text.",
        group: "Information",
    },
    Function {
        name: "ISNONTEXT",
        args: &["value"],
        about: "TRUE if the value isn’t text.",
        group: "Information",
    },
    Function {
        name: "ISLOGICAL",
        args: &["value"],
        about: "TRUE if the value is TRUE or FALSE.",
        group: "Information",
    },
    Function {
        name: "ISERR",
        args: &["value"],
        about: "TRUE for any error except #N/A.",
        group: "Information",
    },
    Function {
        name: "ISERROR",
        args: &["value"],
        about: "TRUE for any error.",
        group: "Information",
    },
    Function {
        name: "ISNA",
        args: &["value"],
        about: "TRUE if the value is #N/A.",
        group: "Information",
    },
    Function {
        name: "NA",
        args: &[],
        about: "The #N/A error.",
        group: "Information",
    },
    Function {
        name: "CONCAT",
        args: &["text1", "[text2]", "…"],
        about: "Joins text together.",
        group: "Text",
    },
    Function {
        name: "CONCATENATE",
        args: &["text1", "[text2]", "…"],
        about: "Joins text together.",
        group: "Text",
    },
    Function {
        name: "TEXTJOIN",
        args: &["delimiter", "ignore_empty", "text1", "…"],
        about: "Joins text with a separator.",
        group: "Text",
    },
    Function {
        name: "LEN",
        args: &["text"],
        about: "How many characters.",
        group: "Text",
    },
    Function {
        name: "UPPER",
        args: &["text"],
        about: "Text in capitals.",
        group: "Text",
    },
    Function {
        name: "LOWER",
        args: &["text"],
        about: "Text in lower case.",
        group: "Text",
    },
    Function {
        name: "PROPER",
        args: &["text"],
        about: "Text With Each Word Capitalised.",
        group: "Text",
    },
    Function {
        name: "TRIM",
        args: &["text"],
        about: "Text without extra spaces.",
        group: "Text",
    },
    Function {
        name: "LEFT",
        args: &["text", "[num_chars]"],
        about: "Characters from the start.",
        group: "Text",
    },
    Function {
        name: "RIGHT",
        args: &["text", "[num_chars]"],
        about: "Characters from the end.",
        group: "Text",
    },
    Function {
        name: "MID",
        args: &["text", "start_num", "num_chars"],
        about: "Characters from the middle.",
        group: "Text",
    },
    Function {
        name: "FIND",
        args: &["find_text", "within_text", "[start_num]"],
        about: "Where text starts (case-sensitive).",
        group: "Text",
    },
    Function {
        name: "SEARCH",
        args: &["find_text", "within_text", "[start_num]"],
        about: "Where text starts (ignoring case, with wildcards).",
        group: "Text",
    },
    Function {
        name: "SUBSTITUTE",
        args: &["text", "old_text", "new_text", "[instance_num]"],
        about: "Replaces text with other text.",
        group: "Text",
    },
    Function {
        name: "REPT",
        args: &["text", "number_times"],
        about: "Text repeated.",
        group: "Text",
    },
    Function {
        name: "VALUE",
        args: &["text"],
        about: "Text as a number.",
        group: "Text",
    },
    Function {
        name: "TEXT",
        args: &["value", "format_text"],
        about: "A number as text in a format.",
        group: "Text",
    },
    Function {
        name: "CHAR",
        args: &["number"],
        about: "The character with a code.",
        group: "Text",
    },
    Function {
        name: "CODE",
        args: &["text"],
        about: "The code of the first character.",
        group: "Text",
    },
    Function {
        name: "EXACT",
        args: &["text1", "text2"],
        about: "TRUE if two texts are exactly the same.",
        group: "Text",
    },
    Function {
        name: "TEXTBEFORE",
        args: &[
            "text",
            "delimiter",
            "[instance_num]",
            "[match_mode]",
            "[match_end]",
            "[if_not_found]",
        ],
        about: "The text before a delimiter.",
        group: "Text",
    },
    Function {
        name: "TEXTAFTER",
        args: &[
            "text",
            "delimiter",
            "[instance_num]",
            "[match_mode]",
            "[match_end]",
            "[if_not_found]",
        ],
        about: "The text after a delimiter.",
        group: "Text",
    },
    Function {
        name: "NUMBERVALUE",
        args: &["text", "[decimal_separator]", "[group_separator]"],
        about: "Converts text to a number using chosen separators.",
        group: "Text",
    },
    Function {
        name: "CLEAN",
        args: &["text"],
        about: "Removes ASCII control characters.",
        group: "Text",
    },
    Function {
        name: "FIXED",
        args: &["number", "[decimals]", "[no_commas]"],
        about: "Formats a number as text with fixed decimal places.",
        group: "Text",
    },
    Function {
        name: "DOLLAR",
        args: &["number", "[decimals]"],
        about: "Formats a number as dollar currency text.",
        group: "Text",
    },
    Function {
        name: "VLOOKUP",
        args: &[
            "lookup_value",
            "table_array",
            "col_index_num",
            "[range_lookup]",
        ],
        about: "Finds a value in a table’s first column and gives one from its row.",
        group: "Lookup",
    },
    Function {
        name: "HLOOKUP",
        args: &[
            "lookup_value",
            "table_array",
            "row_index_num",
            "[range_lookup]",
        ],
        about: "Finds a value in a table’s first row and gives one from its column.",
        group: "Lookup",
    },
    Function {
        name: "MATCH",
        args: &["lookup_value", "lookup_array", "[match_type]"],
        about: "Where a value is in a range.",
        group: "Lookup",
    },
    Function {
        name: "INDEX",
        args: &["array", "row_num", "[column_num]"],
        about: "The value at a row and column of a range.",
        group: "Lookup",
    },
    Function {
        name: "CHOOSE",
        args: &["index_num", "value1", "[value2]", "…"],
        about: "One value from a list, by number.",
        group: "Lookup",
    },
    Function {
        name: "ROWS",
        args: &["array"],
        about: "How many rows a range has.",
        group: "Lookup",
    },
    Function {
        name: "COLUMNS",
        args: &["array"],
        about: "How many columns a range has.",
        group: "Lookup",
    },
    Function {
        name: "XLOOKUP",
        args: &[
            "lookup_value",
            "lookup_array",
            "return_array",
            "[if_not_found]",
            "[match_mode]",
            "[search_mode]",
        ],
        about: "Finds a value and returns a corresponding cell.",
        group: "Lookup",
    },
    Function {
        name: "XMATCH",
        args: &[
            "lookup_value",
            "lookup_array",
            "[match_mode]",
            "[search_mode]",
        ],
        about: "The position of a value in a row or column.",
        group: "Lookup",
    },
    Function {
        name: "DATE",
        args: &["year", "month", "day"],
        about: "A date from its year, month and day.",
        group: "Date and time",
    },
    Function {
        name: "TIME",
        args: &["hour", "minute", "second"],
        about: "A time from its parts.",
        group: "Date and time",
    },
    Function {
        name: "YEAR",
        args: &["serial_number"],
        about: "The year of a date.",
        group: "Date and time",
    },
    Function {
        name: "MONTH",
        args: &["serial_number"],
        about: "The month of a date, 1 to 12.",
        group: "Date and time",
    },
    Function {
        name: "DAY",
        args: &["serial_number"],
        about: "The day of the month.",
        group: "Date and time",
    },
    Function {
        name: "WEEKDAY",
        args: &["serial_number"],
        about: "The day of the week, 1 (Sunday) to 7.",
        group: "Date and time",
    },
    Function {
        name: "HOUR",
        args: &["serial_number"],
        about: "The hour of a time.",
        group: "Date and time",
    },
    Function {
        name: "MINUTE",
        args: &["serial_number"],
        about: "The minute of a time.",
        group: "Date and time",
    },
    Function {
        name: "SECOND",
        args: &["serial_number"],
        about: "The second of a time.",
        group: "Date and time",
    },
    Function {
        name: "NOW",
        args: &[],
        about: "The date and time now.",
        group: "Date and time",
    },
    Function {
        name: "TODAY",
        args: &[],
        about: "Today’s date.",
        group: "Date and time",
    },
    Function {
        name: "EDATE",
        args: &["start_date", "months"],
        about: "A date a number of months before or after another.",
        group: "Date and time",
    },
    Function {
        name: "EOMONTH",
        args: &["start_date", "months"],
        about: "The last day of a month before or after a date.",
        group: "Date and time",
    },
    Function {
        name: "DATEDIF",
        args: &["start_date", "end_date", "unit"],
        about: "The difference between dates in the chosen unit.",
        group: "Date and time",
    },
    Function {
        name: "DAYS",
        args: &["end_date", "start_date"],
        about: "The number of days between dates.",
        group: "Date and time",
    },
    Function {
        name: "NETWORKDAYS",
        args: &["start_date", "end_date", "[holidays]"],
        about: "Counts weekdays excluding holidays.",
        group: "Date and time",
    },
    Function {
        name: "WORKDAY",
        args: &["start_date", "days", "[holidays]"],
        about: "A date a number of working days before or after another.",
        group: "Date and time",
    },
    Function {
        name: "WEEKNUM",
        args: &["serial_number", "[return_type]"],
        about: "The week number of a date.",
        group: "Date and time",
    },
    Function {
        name: "DATEVALUE",
        args: &["date_text"],
        about: "Converts date text to a date serial number.",
        group: "Date and time",
    },
    Function {
        name: "TIMEVALUE",
        args: &["time_text"],
        about: "Converts time text to a fraction of a day.",
        group: "Date and time",
    },
];

/// Functions shown first when nothing is typed after `=`.
pub const COMMON: &[&str] = &[
    "SUM", "AVERAGE", "COUNT", "MAX", "MIN", "IF", "ROUND", "VLOOKUP", "SUMIF", "COUNTIF",
    "CONCAT", "TODAY",
];

/// Colors for a formula's references, in order, as Excel colors them.
pub const REF_COLORS: [u32; 7] = [
    0x3b73e8, 0xd9480f, 0x8e44c9, 0x0b8f6a, 0xc2255c, 0xb07d00, 0x1098ad,
];

pub fn function(name: &str) -> Option<&'static Function> {
    FUNCTIONS.iter().find(|f| f.name == name)
}

/// Suggestions for the text being typed, as main orders them.
pub fn suggestions(text: &str, caret: usize, dismissed: Option<usize>) -> Vec<&'static Function> {
    if !text.starts_with('=') {
        return vec![];
    }
    if text == "=" && caret == 1 {
        if dismissed == Some(1) {
            return vec![];
        }
        let mut out: Vec<_> = COMMON.iter().filter_map(|n| function(n)).collect();
        let mut rest: Vec<_> = FUNCTIONS
            .iter()
            .filter(|f| !COMMON.contains(&f.name))
            .collect();
        rest.sort_by_key(|f| f.name);
        out.extend(rest);
        return out;
    }
    let Some((start, name)) = name_at(text, caret) else {
        return vec![];
    };
    if dismissed == Some(start) {
        return vec![];
    }
    let q = name.to_uppercase();
    let mut out: Vec<_> = FUNCTIONS
        .iter()
        .filter(|f| f.name.starts_with(&q))
        .collect();
    out.sort_by(|a, b| a.name.len().cmp(&b.name.len()).then(a.name.cmp(b.name)));
    out
}

/// Byte spans of string literals, from the opening quote to the closing one.
fn string_spans(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut spans = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            let start = i;
            i += 1;
            while i < b.len() {
                if b[i] == b'"' && b.get(i + 1) == Some(&b'"') {
                    i += 2
                } else if b[i] == b'"' {
                    break;
                } else {
                    i += 1
                }
            }
            spans.push((start, i));
        }
        i += 1;
    }
    spans
}

fn in_span(spans: &[(usize, usize)], i: usize) -> bool {
    spans.iter().any(|&(a, b)| i > a && i <= b)
}

fn name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.'
}

/// The function name being typed before the caret, if a name can go there.
pub fn name_at(text: &str, caret: usize) -> Option<(usize, &str)> {
    if !text.starts_with('=') || caret > text.len() || in_span(&string_spans(text), caret) {
        return None;
    }
    let b = text.as_bytes();
    let mut start = caret;
    while start > 0 && name_char(b[start - 1]) {
        start -= 1
    }
    // A name starts with a letter or underscore.
    while start < caret && !(b[start].is_ascii_alphabetic() || b[start] == b'_') {
        start += 1
    }
    if start == caret {
        return None;
    }
    if start > 0 && !b"=(,+-*/^&<>; ".contains(&b[start - 1]) {
        return None;
    }
    if let Some(&after) = b.get(caret)
        && (name_char(after) || after == b'(' || after == b'!')
    {
        return None;
    }
    Some((start, &text[start..caret]))
}

/// The function call the caret is inside, and which argument (from 0) it is in.
pub fn call_at(text: &str, caret: usize) -> Option<(String, usize)> {
    if !text.starts_with('=') {
        return None;
    }
    let b = text.as_bytes();
    let caret = caret.min(b.len());
    let mut stack: Vec<(String, usize)> = vec![];
    let mut i = 1;
    while i < caret {
        match b[i] {
            b'"' => {
                i += 1;
                while i < caret && !(b[i] == b'"' && b.get(i + 1) != Some(&b'"')) {
                    i += if b[i] == b'"' { 2 } else { 1 }
                }
            }
            b'\'' => {
                i += 1;
                while i < caret && b[i] != b'\'' {
                    i += 1
                }
            }
            b'(' => {
                let mut s = i;
                while s > 0 && name_char(b[s - 1]) {
                    s -= 1
                }
                while s < i && !(b[s].is_ascii_alphabetic() || b[s] == b'_') {
                    s += 1
                }
                let name = text[s..i].to_uppercase();
                let name = name.strip_prefix("_XLFN.").unwrap_or(&name).to_owned();
                stack.push((name, 0))
            }
            b')' => {
                stack.pop();
            }
            b',' => {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1
                }
            }
            _ => {}
        }
        i += 1
    }
    stack.into_iter().rev().find(|(n, _)| !n.is_empty())
}

/// Whether a reference can go at the caret: after `=`, a bracket, a comma or an operator.
pub fn can_point_at(text: &str, caret: usize) -> bool {
    if !text.starts_with('=') || caret > text.len() || in_span(&string_spans(text), caret) {
        return false;
    }
    let Some(last) = text[..caret].trim_end().bytes().last() else {
        return false;
    };
    let after = text[caret..].trim_start().bytes().next();
    b"=(,+-*/^&<>:;".contains(&last) && after.is_none_or(|a| b")+-*/^&<>,;:= ".contains(&a))
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormulaRef {
    pub start: usize,
    pub end: usize,
    pub sheet: Option<String>,
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}

fn col_index(letters: &str) -> u32 {
    letters.bytes().fold(0u32, |n, ch| {
        n * 26 + (ch.to_ascii_uppercase() - b'A' + 1) as u32
    }) - 1
}

/// One `$A$1` or `A1`, returning (row, col, end).
fn cell_at(b: &[u8], mut i: usize) -> Option<(u32, u32, usize)> {
    if b.get(i) == Some(&b'$') {
        i += 1
    }
    let ls = i;
    while i < b.len() && i - ls < 3 && b[i].is_ascii_alphabetic() {
        i += 1
    }
    if i == ls {
        return None;
    }
    let letters = std::str::from_utf8(&b[ls..i]).ok()?;
    if b.get(i) == Some(&b'$') {
        i += 1
    }
    let ds = i;
    while i < b.len() && i - ds < 7 && b[i].is_ascii_digit() {
        i += 1
    }
    if i == ds {
        return None;
    }
    let row: u32 = std::str::from_utf8(&b[ds..i]).ok()?.parse().ok()?;
    Some((row.checked_sub(1)?, col_index(letters), i))
}

/// A sheet prefix, `Name!` or `'Quoted name'!`, returning (name, end).
fn sheet_at(text: &str, i: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    if b.get(i) == Some(&b'\'') {
        let mut j = i + 1;
        let mut name = String::new();
        loop {
            match b.get(j)? {
                b'\'' if b.get(j + 1) == Some(&b'\'') => {
                    name.push('\'');
                    j += 2
                }
                b'\'' => break,
                _ => {
                    let c = text[j..].chars().next()?;
                    name.push(c);
                    j += c.len_utf8()
                }
            }
        }
        return (b.get(j + 1) == Some(&b'!') && !name.is_empty()).then_some((name, j + 2));
    }
    let first = text[i..].chars().next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    let end = text[i..]
        .char_indices()
        .find(|&(_, c)| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .map_or(text.len(), |(k, _)| i + k);
    (b.get(end) == Some(&b'!')).then(|| (text[i..end].to_owned(), end + 1))
}

/// The cell references in a formula, in order.
pub fn refs_in(text: &str) -> Vec<FormulaRef> {
    if !text.starts_with('=') {
        return vec![];
    }
    let b = text.as_bytes();
    let spans = string_spans(text);
    let mut out = vec![];
    let mut i = 1;
    while i < b.len() {
        if b[i] == b'"'
            && let Some(&(_, end)) = spans.iter().find(|&&(a, _)| a == i)
        {
            i = end + 1;
            continue;
        }
        if !text.is_char_boundary(i)
            || (b[i - 1].is_ascii_alphanumeric() || b"_.$".contains(&b[i - 1]))
            || b[i - 1] >= 0x80
        {
            i += 1;
            continue;
        }
        let (sheet, at) = match sheet_at(text, i) {
            Some((name, end)) => (Some(name), end),
            None => (None, i),
        };
        let Some((r0, c0, mut end)) = cell_at(b, at) else {
            i += 1;
            continue;
        };
        let (mut r1, mut c1) = (r0, c0);
        if b.get(end) == Some(&b':')
            && let Some((r, c, e)) = cell_at(b, end + 1)
        {
            (r1, c1, end) = (r, c, e)
        }
        if end < b.len() && (name_char(b[end]) || b"(!".contains(&b[end])) {
            i += 1;
            continue;
        }
        if c0 > 16383 || c1 > 16383 {
            i += 1;
            continue;
        }
        out.push(FormulaRef {
            start: i,
            end,
            sheet,
            r0: r0.min(r1),
            c0: c0.min(c1),
            r1: r0.max(r1),
            c1: c0.max(c1),
        });
        i = end;
    }
    out
}

/// A sheet's name as a formula writes it.
pub fn quote_sheet(name: &str) -> String {
    let plain = name
        .bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.');
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic).count();
    let looks_like_cell = (1..=3).contains(&letters)
        && name.len() > letters
        && name.bytes().skip(letters).all(|c| c.is_ascii_digit());
    if plain && !looks_like_cell {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// `B3`, or `B3:D7` for a block.
pub fn a1(from: (u32, u32), to: (u32, u32)) -> String {
    let (r0, r1) = (from.0.min(to.0), from.0.max(to.0));
    let (c0, c1) = (from.1.min(to.1), from.1.max(to.1));
    let cell = |r: u32, c: u32| format!("{}{}", office_core::model::CellRef::column_name(c), r + 1);
    if r0 == r1 && c0 == c1 {
        cell(r0, c0)
    } else {
        format!("{}:{}", cell(r0, c0), cell(r1, c1))
    }
}

/// `VLOOKUP(lookup_value, table_array, …)` split around argument `arg`, so the
/// caller can show the current argument in bold.
pub fn signature(f: &Function, arg: Option<usize>) -> (String, String, String) {
    let named = f.args.iter().filter(|a| **a != "…").count();
    let current = arg.map(|a| {
        if f.args.contains(&"…") && a >= named {
            named.saturating_sub(1)
        } else {
            a
        }
    });
    let (mut before, mut bold, mut after) = (format!("{}(", f.name), String::new(), String::new());
    for (i, a) in f.args.iter().enumerate() {
        let sep = if i > 0 { ", " } else { "" };
        if Some(i) == current {
            before.push_str(sep);
            bold.push_str(a);
        } else if current.is_some_and(|c| i > c) {
            after.push_str(sep);
            after.push_str(a);
        } else {
            before.push_str(sep);
            before.push_str(a);
        }
    }
    after.push(')');
    (before, bold, after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_calls_and_pointing_follow_main() {
        assert_eq!(name_at("=SU", 3), Some((1, "SU")));
        assert_eq!(name_at("=A1+vl", 6), Some((4, "vl")));
        assert_eq!(name_at("=\"SU", 4), None);
        assert_eq!(name_at("=SUM(", 4), None);
        assert_eq!(name_at("=SUMX", 3), None);
        assert_eq!(call_at("=SUM(A1,", 8), Some(("SUM".into(), 1)));
        assert_eq!(call_at("=IF(SUM(A1),", 12), Some(("IF".into(), 1)));
        assert_eq!(call_at("=_xlfn.XLOOKUP(", 15), Some(("XLOOKUP".into(), 0)));
        assert_eq!(call_at("=SUM(\",\",", 9), Some(("SUM".into(), 1)));
        assert!(can_point_at("=", 1));
        assert!(can_point_at("=SUM(", 5));
        assert!(can_point_at("=A1+", 4));
        assert!(!can_point_at("=A1", 3));
        assert!(!can_point_at("=\"(", 3));
        assert!(can_point_at("=SUM()", 5));
        let s = suggestions("=", 1, None);
        assert_eq!(s[0].name, "SUM");
        assert_eq!(s.len(), FUNCTIONS.len());
        assert!(suggestions("=", 1, Some(1)).is_empty());
        let s = suggestions("=CO", 3, None);
        assert_eq!(s[0].name, "COS");
        assert!(s.iter().all(|f| f.name.starts_with("CO")));
    }

    #[test]
    fn references_parse_like_main() {
        let r = refs_in("=SUM(A1:B$3,'My sheet'!C4,Data!$D$5)+\"E6\"+F7");
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.sheet.clone(), r.r0, r.c0, r.r1, r.c1))
            .collect();
        assert_eq!(
            got,
            vec![
                (None, 0, 0, 2, 1),
                (Some("My sheet".into()), 3, 2, 3, 2),
                (Some("Data".into()), 4, 3, 4, 3),
                (None, 6, 5, 6, 5),
            ]
        );
        assert!(refs_in("=LOG10(2)").is_empty());
        assert!(refs_in("=SUM(A1(").is_empty());
        assert_eq!(refs_in("=B2:A1")[0].r1, 1);
        assert_eq!(quote_sheet("Sheet1"), "Sheet1");
        assert_eq!(quote_sheet("AB12"), "'AB12'");
        assert_eq!(quote_sheet("Bob's sheet"), "'Bob''s sheet'");
        assert_eq!(a1((3, 2), (1, 0)), "A2:C4");
        assert_eq!(a1((0, 27), (0, 27)), "AB1");
        let (b, m, a) = signature(function("SUM").unwrap(), Some(4));
        assert_eq!(
            (b.as_str(), m.as_str(), a.as_str()),
            ("SUM(number1, ", "[number2]", ", …)")
        );
    }
}
