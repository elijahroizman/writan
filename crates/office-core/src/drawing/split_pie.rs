//! Pies with a second pie or bar for some of their slices (`c:ofPieChart`): which slices those are, and where
//! everything goes. Excel's charts are drawn from this in the app, and PowerPoint's and Word's in `office-slides`.

use serde::Serialize;

use crate::xml::{ns, Element};

/// The second plot's usual size, in percent of the first pie's, and the usual gap before it.
const SIZE: f64 = 75.0;
const GAP: f64 = 100.0;

/// How the file splits one.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    /// Whether the second plot is a bar.
    pub bar: bool,
    by: By,
    size: f64,
    gap: f64,
    lines: bool,
}

/// Which slices go in the second plot.
#[derive(Clone, Debug, PartialEq)]
enum By {
    Last(usize),
    /// Those below a value.
    Value(f64),
    /// Those below so many percent of the whole.
    Percent(f64),
    Picked(Vec<usize>),
    /// Up to the app that draws it: about the last third.
    Auto,
}

/// A pie split in two. Lengths are in radii of the first pie, whose middle is at 0, 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SplitPie {
    pub bar: bool,
    /// The slices in the second plot, in order. The first pie has them as one slice, which faces it.
    pub second: Vec<usize>,
    /// The second plot's middle, and half its width and height.
    pub x: f64,
    pub half: (f64, f64),
    /// Where the upper line between the two starts and ends, below 0. The lower one mirrors it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<[(f64, f64); 2]>,
}

impl Split {
    /// Reads a plot. `None` when it's another kind.
    pub fn read(group: &Element) -> Option<Split> {
        let val = |name: &str| group.child(ns::C, name)?.attr("val");
        let number = |name: &str| val(name)?.trim_end_matches('%').parse::<f64>().ok().filter(|v| v.is_finite());
        if group.local != "ofPieChart" {
            return None;
        }
        let by = match (val("splitType").unwrap_or("auto"), number("splitPos")) {
            ("val", Some(at)) => By::Value(at),
            ("percent", Some(at)) => By::Percent(at),
            ("pos", Some(at)) => By::Last(at.max(0.0) as usize),
            ("cust", _) => {
                let picked = group.child(ns::C, "custSplit").into_iter().flat_map(|c| c.children_named(ns::C, "secondPiePt"));
                By::Picked(picked.filter_map(|p| p.attr("val")?.parse().ok()).collect())
            }
            _ => By::Auto,
        };
        Some(Split {
            bar: val("ofPieType") == Some("bar"),
            by,
            size: number("secondPieSize").unwrap_or(SIZE).clamp(5.0, 200.0) / 100.0,
            gap: number("gapWidth").unwrap_or(GAP).clamp(0.0, 500.0) / 100.0,
            lines: group.child(ns::C, "serLines").is_some(),
        })
    }

    /// The same for only the points that show: those a file picked go by their places among all.
    pub fn among(&self, shown: Option<&[bool]>) -> Split {
        let mut out = self.clone();
        if let (By::Picked(picked), Some(shown)) = (&mut out.by, shown) {
            let left = shown.iter().enumerate().filter(|(_, shows)| **shows).map(|(i, _)| i);
            *picked = left.enumerate().filter(|(_, i)| picked.contains(i)).map(|(at, _)| at).collect();
        }
        out
    }

    /// A pie of these values. `None` when there's nothing to split.
    pub fn of(&self, values: &[Option<f64>]) -> Option<SplitPie> {
        let part = |i: usize| values[i].filter(|v| v.is_finite()).map_or(0.0, f64::abs);
        let total: f64 = (0..values.len()).map(part).sum();
        if values.len() < 2 || total <= 0.0 {
            return None;
        }
        let these = |is: &dyn Fn(usize) -> bool| (0..values.len()).filter(|&i| is(i)).collect::<Vec<_>>();
        let last = |n: usize| these(&|i| i >= values.len().saturating_sub(n));
        let second = match &self.by {
            By::Value(at) => these(&|i| part(i) < *at),
            By::Percent(at) => these(&|i| part(i) / total * 100.0 < *at),
            By::Picked(picked) => these(&|i| picked.contains(&i)),
            By::Last(n) => last(*n),
            By::Auto => last(values.len().div_ceil(3)),
        };
        let half = (if self.bar { self.size / 2.0 } else { self.size }, self.size);
        let mut out = SplitPie { bar: self.bar, x: 1.0 + self.gap * self.size + half.0, half, line: None, second };
        let share = out.second.iter().map(|&i| part(i)).sum::<f64>() / total;
        if self.lines && share > 0.0 {
            out.line = Some(out.line_for(share));
        }
        Some(out)
    }
}

impl SplitPie {
    /// How far everything reaches from the first pie's middle to the right, and up.
    pub fn reach(&self) -> (f64, f64) {
        (self.x + self.half.0, self.half.1.max(1.0))
    }

    /// The upper line, from the corner of the slice that faces the second plot, or for a big one from where the line
    /// only touches the pie.
    fn line_for(&self, share: f64) -> [(f64, f64); 2] {
        // Two circles' common tangent leaves both at the same angle.
        let touch = if self.bar { 0.0 } else { ((1.0 - self.half.1) / self.x).clamp(-1.0, 1.0) };
        let angle = (share * std::f64::consts::PI).min(touch.acos());
        let from = (angle.cos(), -angle.sin());
        let to = match self.bar {
            true => (self.x - self.half.0, -self.half.1),
            false => (self.x + self.half.1 * touch, -self.half.1 * (1.0 - touch * touch).sqrt()),
        };
        [from, to]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse_element;

    fn read(inside: &str, values: &[f64]) -> SplitPie {
        let xml = format!(r#"<c:ofPieChart xmlns:c="{}">{inside}</c:ofPieChart>"#, ns::C);
        Split::read(&parse_element(&xml).unwrap()).unwrap().of(&values.iter().map(|v| Some(*v)).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn the_file_says_which_slices_are_in_the_second_plot() {
        let values = [40.0, 5.0, 30.0, 15.0, 10.0];
        let split = |kind: &str, more: &str| read(&format!(r#"<c:splitType val="{kind}"/>{more}"#), &values).second;
        assert_eq!(split("pos", r#"<c:splitPos val="3"/>"#), [2, 3, 4]);
        assert_eq!(split("pos", r#"<c:splitPos val="1e30"/>"#), [0, 1, 2, 3, 4]);
        assert_eq!(split("val", r#"<c:splitPos val="15"/>"#), [1, 4]);
        assert_eq!(split("percent", r#"<c:splitPos val="16"/>"#), [1, 3, 4]);
        assert_eq!(split("cust", r#"<c:custSplit><c:secondPiePt val="0"/><c:secondPiePt val="3"/></c:custSplit>"#), [0, 3]);
        assert_eq!(read("", &values).second, [3, 4]);
    }

    #[test]
    fn the_second_plot_is_as_big_and_as_far_as_the_file_says() {
        let pie = read(r#"<c:ofPieType val="pie"/><c:gapWidth val="100"/><c:secondPieSize val="50"/><c:serLines/>"#, &[1.0, 1.0, 1.0, 1.0]);
        assert_eq!((pie.x, pie.half, pie.reach()), (2.0, (0.5, 0.5), (2.5, 1.0)));
        // Half the pie faces the second one, so the line touches both circles: it's square to the radius at each end.
        let [from, to] = pie.line.unwrap();
        let along = (to.0 - from.0, to.1 - from.1);
        assert!((along.0 * from.0 + along.1 * from.1).abs() < 1e-9 && (along.0 * (to.0 - pie.x) + along.1 * to.1).abs() < 1e-9);
        // A small slice's line starts at its corner.
        let bar = read(r#"<c:ofPieType val="bar"/><c:serLines/>"#, &[9.0, 0.5, 0.5]);
        let [from, to] = bar.line.unwrap();
        assert!((from.1 + (0.05 * std::f64::consts::PI).sin()).abs() < 1e-9 && to == (bar.x - bar.half.0, -0.75), "{from:?} {to:?}");
    }
}
