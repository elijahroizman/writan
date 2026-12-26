//! Formulas: MathML as Office's own (OMML).

use std::fmt::Write;

use office_legacy::xml::escape;

use super::{Element, Node};

/// What goes in `m:oMath`. `None` when there's nothing in the formula.
pub fn omml(e: &Element) -> Option<String> {
    if kind(e) != "math" {
        return None;
    }
    let mut out = String::new();
    write(e, &mut out);
    (!out.is_empty()).then_some(out)
}

fn kind(e: &Element) -> &str {
    e.name.rsplit(':').next().unwrap_or("")
}

/// Characters that only StarOffice's own font had where old formulas have them.
fn plain(c: char) -> char {
    match c {
        '\u{E083}' => '+',
        '\u{E084}' => '<',
        '\u{E085}' => '>',
        '\u{E09E}' => '(',
        '\u{E09F}' => ')',
        // The Greek letters, without the sigma that ends words.
        '\u{E0B7}'..='\u{E0CE}' => {
            let n = c as u32 - 0xE0B7;
            char::from_u32(0x3B1 + n + (n > 16) as u32).unwrap_or(c)
        }
        _ => c,
    }
}

fn run(text: &str, props: &str, out: &mut String) {
    let text: String = text.chars().map(plain).collect();
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !words.is_empty() {
        let props = if props.is_empty() { String::new() } else { format!("<m:rPr>{props}</m:rPr>") };
        _ = write!(
            out,
            "<m:r>{props}<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>",
            escape(&words)
        );
    }
}

fn part(tag: &str, e: Option<&Element>, out: &mut String) {
    _ = write!(out, "<m:{tag}>");
    if let Some(e) = e {
        write(e, out);
    }
    _ = write!(out, "</m:{tag}>");
}

fn row(e: &Element, out: &mut String) {
    let all: Vec<&Element> = e.elements().collect();
    let mut i = 0;
    while i < all.len() {
        // Brackets that grow with what's between them.
        if let Some(end) = closing(&all, i) {
            brackets(&operator(all[i]), &operator(all[end]), "", &[&all[i + 1..end]], out);
            i = end + 1;
            continue;
        }
        // A sum or the like takes what comes after it.
        write(all[i], out);
        i += 1;
    }
}

fn operator(e: &Element) -> String {
    e.text().trim().to_string()
}

/// Where the bracket that opens at `i` closes.
fn closing(all: &[&Element], i: usize) -> Option<usize> {
    let fence = |e: &Element, form: &str| {
        kind(e) == "mo" && e.attr("fence") == Some("true") && e.attr("form").is_none_or(|f| f == form) && operator(e).chars().count() <= 1
    };
    if !fence(all[i], "prefix") {
        return None;
    }
    let mut depth = 0;
    for (n, e) in all.iter().enumerate().skip(i + 1).take(1000) {
        let opens = all[n].attr("form") == Some("prefix") && fence(e, "prefix");
        if opens {
            depth += 1;
        } else if fence(e, "postfix") {
            if depth == 0 {
                return Some(n);
            }
            depth -= 1;
        }
    }
    None
}

fn brackets(open: &str, close: &str, between: &str, parts: &[&[&Element]], out: &mut String) {
    _ = write!(out, "<m:d><m:dPr><m:begChr m:val=\"{}\"/>", escape(open));
    if !between.is_empty() {
        _ = write!(out, "<m:sepChr m:val=\"{}\"/>", escape(between));
    }
    _ = write!(out, "<m:endChr m:val=\"{}\"/></m:dPr>", escape(close));
    for p in parts {
        out.push_str("<m:e>");
        p.iter().for_each(|e| write(e, out));
        out.push_str("</m:e>");
    }
    out.push_str("</m:d>");
}

/// Sums, products and integrals, whose limits OMML keeps with them.
fn is_large(e: &Element) -> bool {
    let e = if kind(e) == "mrow" && e.elements().count() == 1 { e.elements().next().unwrap_or(e) } else { e };
    kind(e) == "mo" && matches!(operator(e).as_str(), "∑" | "∏" | "∐" | "∫" | "∬" | "∭" | "∮" | "∯" | "∰" | "⋃" | "⋂" | "⋁" | "⋀")
}

fn large(base: &Element, below: Option<&Element>, above: Option<&Element>, beside: bool, out: &mut String) {
    _ = write!(
        out,
        "<m:nary><m:naryPr><m:chr m:val=\"{}\"/><m:limLoc m:val=\"{}\"/>",
        escape(&operator(base)),
        if beside { "subSup" } else { "undOvr" }
    );
    for (tag, e) in [("subHide", below), ("supHide", above)] {
        if e.is_none() {
            _ = write!(out, "<m:{tag} m:val=\"1\"/>");
        }
    }
    out.push_str("</m:naryPr>");
    part("sub", below, out);
    part("sup", above, out);
    out.push_str("<m:e/></m:nary>");
}

fn write(e: &Element, out: &mut String) {
    let all: Vec<&Element> = e.elements().collect();
    let at = |i: usize| all.get(i).copied();
    match kind(e) {
        "math" | "mrow" | "mstyle" | "mpadded" | "mphantom" | "merror" | "maction" => row(e, out),
        // What it says for other programs isn't shown.
        "semantics" => at(0).into_iter().for_each(|e| write(e, out)),
        "annotation" | "annotation-xml" => {}
        "mi" => {
            let text = e.text();
            // A name is upright, and a letter slanted, unless it says so.
            let props = match e.attr("mathvariant") {
                Some("normal") => "<m:sty m:val=\"p\"/>",
                Some("bold") => "<m:sty m:val=\"b\"/>",
                Some("bold-italic") => "<m:sty m:val=\"bi\"/>",
                None if text.trim().chars().count() > 1 => "<m:sty m:val=\"p\"/>",
                _ => "",
            };
            run(&text, props, out);
        }
        "mtext" | "ms" => {
            let text = e.text();
            if !text.trim().is_empty() {
                _ = write!(out, "<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>", escape(&text));
            }
        }
        "mn" | "mo" => run(&e.text(), "", out),
        "mfrac" => {
            out.push_str(if e.attr("linethickness").is_some_and(|t| t.starts_with('0')) {
                "<m:f><m:fPr><m:type m:val=\"noBar\"/></m:fPr>"
            } else if e.attr("bevelled") == Some("true") {
                "<m:f><m:fPr><m:type m:val=\"skw\"/></m:fPr>"
            } else {
                "<m:f>"
            });
            part("num", at(0), out);
            part("den", at(1), out);
            out.push_str("</m:f>");
        }
        "msqrt" => {
            out.push_str("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>");
            row(e, out);
            out.push_str("</m:e></m:rad>");
        }
        "mroot" => {
            out.push_str("<m:rad>");
            part("deg", at(1), out);
            part("e", at(0), out);
            out.push_str("</m:rad>");
        }
        "msub" | "msup" | "msubsup" if at(0).is_some_and(is_large) => {
            let (below, above) = match kind(e) {
                "msub" => (at(1), None),
                "msup" => (None, at(1)),
                _ => (at(1), at(2)),
            };
            large(all[0], below, above, true, out);
        }
        "msub" => scripts("sSub", at(0), at(1), None, out),
        "msup" => scripts("sSup", at(0), None, at(1), out),
        "msubsup" => scripts("sSubSup", at(0), at(1), at(2), out),
        "munder" | "mover" | "munderover" => {
            let (below, above) = match kind(e) {
                "munder" => (at(1), None),
                "mover" => (None, at(1)),
                _ => (at(1), at(2)),
            };
            if at(0).is_some_and(is_large) {
                large(all[0], below, above, false, out);
                return;
            }
            // A mark over a letter, or a bar.
            if let (None, Some(mark)) = (below, above.filter(|m| kind(m) == "mo")) {
                let accent = match operator(mark).as_str() {
                    "^" | "ˆ" => "\u{302}",
                    "~" | "˜" => "\u{303}",
                    "→" | "⃗" => "\u{20D7}",
                    "˙" | "." => "\u{307}",
                    "¨" => "\u{308}",
                    "´" => "\u{301}",
                    "`" => "\u{300}",
                    "ˇ" => "\u{30C}",
                    "¯" | "‾" | "―" | "_" => "\u{305}",
                    _ => "",
                };
                if !accent.is_empty() {
                    _ = write!(out, "<m:acc><m:accPr><m:chr m:val=\"{accent}\"/></m:accPr>");
                    part("e", at(0), out);
                    out.push_str("</m:acc>");
                    return;
                }
            }
            let tags = [("limLow", below), ("limUpp", above)];
            let used: Vec<_> = tags.iter().filter(|t| t.1.is_some()).collect();
            // One inside the other.
            used.iter().for_each(|t| _ = write!(out, "<m:{}><m:e>", t.0));
            at(0).into_iter().for_each(|e| write(e, out));
            for t in used.iter().rev() {
                out.push_str("</m:e>");
                part("lim", t.1, out);
                _ = write!(out, "</m:{}>", t.0);
            }
        }
        "mfenced" => {
            let parts: Vec<Vec<&Element>> = all.iter().map(|e| vec![*e]).collect();
            let parts: Vec<&[&Element]> = parts.iter().map(|p| p.as_slice()).collect();
            let between = e.attr("separators").unwrap_or(",").trim().chars().next().map(String::from).unwrap_or_default();
            brackets(e.attr("open").unwrap_or("("), e.attr("close").unwrap_or(")"), &between, &parts, out);
        }
        "mtable" => {
            let cells = |r: &Element| r.elements().filter(|c| kind(c) == "mtd").count();
            let rows: Vec<&Element> = all.iter().copied().filter(|r| matches!(kind(r), "mtr" | "mlabeledtr")).collect();
            let most = rows.iter().map(|r| cells(r)).max().unwrap_or(0).clamp(1, 64);
            _ = write!(
                out,
                "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val=\"{most}\"/><m:mcJc m:val=\"center\"/></m:mcPr></m:mc></m:mcs></m:mPr>"
            );
            for r in rows {
                out.push_str("<m:mr>");
                let mut done = 0;
                for c in r.elements().filter(|c| kind(c) == "mtd").take(most) {
                    out.push_str("<m:e>");
                    row(c, out);
                    out.push_str("</m:e>");
                    done += 1;
                }
                (done..most).for_each(|_| out.push_str("<m:e/>"));
                out.push_str("</m:mr>");
            }
            out.push_str("</m:m>");
        }
        "mspace" | "none" | "mprescripts" => {}
        _ if all.is_empty() => {
            let text: String = e.children.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.as_str()) } else { None }).collect();
            run(&text, "", out);
        }
        _ => row(e, out),
    }
}

fn scripts(tag: &str, base: Option<&Element>, below: Option<&Element>, above: Option<&Element>, out: &mut String) {
    _ = write!(out, "<m:{tag}>");
    part("e", base, out);
    for (name, e) in [("sub", below), ("sup", above)] {
        if e.is_some() {
            part(name, e, out);
        }
    }
    _ = write!(out, "</m:{tag}>");
}
