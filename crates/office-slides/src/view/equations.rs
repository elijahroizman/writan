//! Changing an equation in a shape's or table's text, as PowerPoint has them, through its LaTeX. A frame that Writan
//! made for one equation has its LaTeX in its description instead (`update_math`).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use office_core::formats::dml::read_run_props;
use office_core::model::{Block, Inline, RunProps, Slide};
use office_core::units::FontSize;
use office_core::xml::{ns, Element, Node};
use office_engine::display;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde_json::{json, Value};

use super::commands::{frame_blocks, frame_math_tag, with_frame_blocks, LATEX_MATH_PREFIX};
use super::math::{equation, plain_colors};
use super::text::Paint;
use super::{find_frame_mut, SlidesView};

/// Where an equation is: its paragraph, its place in that one's content, and where it starts and ends in the text.
type Place = (Path, usize, u32, u32);

fn places(blocks: &[Block]) -> Vec<Place> {
    let mut out = Vec::new();
    let mut at = pos::story_start(blocks).map(|p| p.path);
    while let Some(path) = at {
        if let Some(p) = pos::para(blocks, &path) {
            let mut start = 0;
            for (i, inline) in p.content.iter().enumerate() {
                let end = start + text::inline_len(inline);
                if matches!(inline, Inline::Raw { xml } if equation(xml).is_some()) {
                    out.push((path.clone(), i, start, end));
                }
                start = end;
            }
        }
        at = pos::next_para(blocks, &path);
    }
    out
}

/// Every run's formatting in an equation.
fn each_run(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    if el.is(ns::A, "rPr") {
        return f(el);
    }
    el.elements_mut().for_each(|e| each_run(e, f));
}

/// Whether an equation that Writan made as `spec` says was changed in PowerPoint, in a way its text alone doesn't tell:
/// `x^2` and `x_2` have the same, and so has one in another color or size.
pub(super) fn changed_since(live: &Element, spec: &Value) -> bool {
    /// What an equation says as LaTeX, and the sizes and colors its text is in.
    fn said(el: &Element) -> Option<(String, BTreeSet<[Option<String>; 2]>)> {
        fn looks(el: &Element, out: &mut BTreeSet<[Option<String>; 2]>) {
            if el.is(ns::M, "r") {
                let run = el.child(ns::A, "rPr");
                let color = run.and_then(|r| r.child(ns::A, "solidFill")?.elements().next()?.attr("val")).map(str::to_ascii_uppercase);
                out.insert([run.and_then(|r| r.attr("sz")).map(str::to_string), color]);
            }
            el.elements().for_each(|e| looks(e, out));
        }
        let mut all = BTreeSet::new();
        looks(el, &mut all);
        let mut el = el.clone();
        each_run(&mut el, &mut |r| r.clear(ns::A, &["solidFill"]));
        Some((office_math::omml::to_tex(&office_math::omml::read(&el)?), all))
    }
    let Some(tex) = spec["latex"].as_str() else { return false };
    thread_local!(static KNOWN: RefCell<HashMap<u64, bool>> = RefCell::default());
    // PowerPoint always writes one of these, and Writan never does.
    let by_powerpoint =
        live.descendant(ns::M, "ctrlPr").is_some() || live.descendant(ns::A, "latin").is_some_and(|l| l.attr("panose").is_some());
    if !by_powerpoint {
        return false;
    }
    let key = office_math::hash_element(live, office_math::hash_str(&spec.to_string(), 0));
    if let Some(known) = KNOWN.with_borrow(|k| k.get(&key).copied()) {
        return known;
    }
    let color = spec["color"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).unwrap_or(0);
    let size = spec["fontSizePt"].as_f64().unwrap_or(12.0);
    let made = office_math::tex_to_omml(tex, true, size, color, office_math::OmmlTarget::Slides).ok();
    let made = made.and_then(|m| said(&office_core::xml::parse_element(&m.xml).ok()?));
    let changed = made != said(live);
    KNOWN.with_borrow_mut(|k| {
        if k.len() >= 256 {
            k.clear();
        }
        k.insert(key, changed);
    });
    changed
}

/// The color all of an equation's text is in, if it's one and said there. Its colors have to be plain.
fn one_color(eq: &Element) -> Option<String> {
    fn runs(el: &Element, out: &mut Vec<Option<String>>) {
        if el.is(ns::M, "r") {
            out.push(el.child(ns::A, "rPr").and_then(plain_fill));
        } else {
            el.elements().for_each(|e| runs(e, out));
        }
    }
    let mut all = Vec::new();
    runs(eq, &mut all);
    all.dedup();
    all.pop().flatten().filter(|_| all.is_empty())
}

fn plain_fill(run: &Element) -> Option<String> {
    run.path(ns::A, &["solidFill", "srgbClr"]).and_then(|c| c.attr("val")).map(str::to_ascii_uppercase)
}

impl SlidesView {
    /// The equation that's selected in the text being edited, or the only one in the shape or table picked.
    fn picked_equation(&self) -> Option<(u32, Place)> {
        let [id] = self.sel.frames[..] else { return None };
        let f = self.shown()?.frames.iter().find(|f| f.id == id)?;
        let object = office_engine::text::OBJECT.len_utf8() as u32;
        let one = |s: &Selection| s.anchor.path == s.focus.path && s.anchor.offset.abs_diff(s.focus.offset) == object;
        // Looked at again on every key, so without copying the text unless it can be one.
        if self.sel.editing.as_ref().is_some_and(|e| !one(&e.sel)) || frame_math_tag(f).is_some() {
            return None;
        }
        let mut all = places(&frame_blocks(f));
        let place = match &self.sel.editing {
            Some(e) => {
                let (from, to) = e.sel.ordered();
                all.into_iter().find(|(path, _, a, b)| from.path == *path && to.path == *path && (from.offset, to.offset) == (*a, *b))?
            }
            None => all.pop().filter(|_| all.is_empty())?,
        };
        Some((id, place))
    }

    /// An equation's markup, and how text without a look of its own shows there.
    fn equation_there(&self, slide: &Slide, id: u32, (path, i, ..): &Place) -> Option<(Element, RunProps)> {
        let f = slide.frames.iter().find(|f| f.id == id)?;
        let blocks = frame_blocks(f);
        let p = pos::para(&blocks, path)?;
        let Inline::Raw { xml } = p.content.get(*i)? else { return None };
        let (under, _) = self.under(slide, f, p, path.cell().map(|(_, r, c)| (r, c)));
        Some((equation(xml)?.clone(), read_run_props(&under)))
    }

    /// The LaTeX of the equation that's picked, as the tag Writan gives its own.
    pub fn selected_equation(&self) -> Option<String> {
        let (id, place) = self.picked_equation()?;
        self.equation_tag(id, &place)
    }

    fn equation_tag(&self, id: u32, place: &Place) -> Option<String> {
        let slide = self.shown()?;
        let (mut eq, there) = self.equation_there(slide, id, place)?;
        let paint = Paint::new(&self.doc, slide);
        let size = super::math::run_props(&eq).size.or(there.size).unwrap_or(FontSize::from_points(18.0));
        plain_colors(&mut eq, &paint);
        let whole = one_color(&eq).map(|c| format!("#{c}"));
        if whole.is_some() {
            each_run(&mut eq, &mut |r| r.clear(ns::A, &["solidFill"]));
        }
        let color = whole.or_else(|| there.color.map(|c| format!("#{}", paint.color(&c).rgb.hex()))).unwrap_or_else(|| "#000000".into());
        let math = office_math::omml::read(&eq)?;
        let spec = json!({
            "v": 1, "latex": office_math::omml::to_tex(&math), "display": math.display, "fontSizePt": size.points(), "color": color,
        });
        Some(format!("{LATEX_MATH_PREFIX}{spec}"))
    }

    /// Selects the equation drawn at a point on the slide in a frame's text, for editing it. False when there's none.
    pub fn pick_equation(&mut self, host: &mut dyn Measurer, id: u32, x: f64, y: f64) -> bool {
        let Some(f) = self.frame(id).filter(|f| frame_math_tag(f).is_none()) else { return false };
        let all = places(&frame_blocks(f));
        if all.is_empty() || self.is_bent(self.sel.active, id) {
            return false;
        }
        let Some((flow, ox, oy, b)) = self.edit_flow(host, id) else { return false };
        let (lx, ly) = b.to_local(x, y);
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let hit = all.into_iter().find(|(path, _, from, to)| {
            let Some((pb, dx, dy)) = flow.flow.find(path) else { return false };
            display::selection_rects(&mut ctx, pb, dx, dy, *from, *to, false).into_iter().any(|(rx, ry, w, h)| {
                let (sx, sy) = flow.shift(ry);
                let (px, py) = (lx - ox - rx - sx, ly - oy - ry - sy);
                (0.0..=w).contains(&px) && (0.0..=h).contains(&py)
            })
        });
        let Some((path, _, from, to)) = hit else { return false };
        self.select_text(id, Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path, to) })
    }

    /// The equation that [`Self::selected_equation`] gave `tag` for. Someone else can have changed the text meanwhile,
    /// so that another one is where it was.
    fn equation_opened(&self, tag: &str) -> Option<(u32, Place)> {
        let is_it = |id: u32, place: &Place| self.equation_tag(id, place).as_deref() == Some(tag);
        if let Some((id, place)) = self.picked_equation().filter(|(id, place)| is_it(*id, place)) {
            return Some((id, place));
        }
        let [id] = self.sel.frames[..] else { return None };
        let f = self.shown()?.frames.iter().find(|f| f.id == id)?;
        let mut all: Vec<Place> = places(&frame_blocks(f)).into_iter().filter(|place| is_it(id, place)).collect();
        Some((id, all.pop().filter(|_| all.is_empty())?))
    }

    /// Puts other Office Math, all of it in explicit colors and sizes, in place of the equation that `was` the tag of.
    /// What looks as it did goes on following the theme and the text around it. False when that one's gone or changed.
    pub fn update_equation(&mut self, was: &str, omml: &str, display: bool) -> bool {
        let Some((id, place)) = self.equation_opened(was) else { return false };
        let Some(slide) = self.shown() else { return false };
        let Some((old, there)) = self.equation_there(slide, id, &place) else { return false };
        let Ok(new) = office_core::xml::parse_element(omml) else { return false };
        let Some(mut math) = new.child(ns::M, "oMath").cloned() else { return false };
        let paint = Paint::new(&self.doc, slide);
        let hex = |c: &office_core::drawing::Color| paint.color(c).rgb.hex();
        let mut fills: Vec<(String, Element)> = Vec::new();
        each_run(&mut old.clone(), &mut |r| {
            let mut plain = r.clone();
            plain_colors(&mut plain, &paint);
            fills.extend(plain_fill(&plain).zip(r.child(ns::A, "solidFill").cloned()));
        });
        let around = there.color.as_ref().map(hex);
        each_run(&mut math, &mut |r| {
            let Some(shown) = plain_fill(r) else { return };
            if let Some((_, fill)) = fills.iter().find(|f| f.0 == shown) {
                r.place(fill.clone(), office_core::formats::dml::RPR);
            } else if around.as_ref() == Some(&shown) {
                r.clear(ns::A, &["solidFill"]);
            }
            if read_run_props(r).size == there.size {
                r.remove_attr("", "sz");
            }
        });
        let mut new = Element::new(ns::A14, "m");
        let (path, i, ..) = place;
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id) else { return };
            // LaTeX of what it was before, from a time Writan had made all of it.
            if f.description.as_deref().is_some_and(|d| d.starts_with(LATEX_MATH_PREFIX)) {
                f.description = None;
            }
            with_frame_blocks(f, |blocks| {
                let Some(p) = pos::para_mut(blocks, &path) else { return };
                // On a line of its own only where there's nothing beside it, as PowerPoint has it.
                let alone = p.content.iter().enumerate().all(|(j, c)| j == i || matches!(c, Inline::Text(r) if r.text.trim().is_empty()));
                if display && alone {
                    let mut para = Element::new(ns::M, "oMathPara");
                    para.children.extend(old.path(ns::M, &["oMathPara", "oMathParaPr"]).cloned().map(Node::Element));
                    new.push(para.with_child(math));
                } else {
                    new.push(math);
                }
                p.content[i] = Inline::Raw { xml: new };
            });
            // What older versions show is a picture of the equation as it was.
            if let Some(mut el) = f.origin.get().cloned() {
                if let Some(wrapper) = el.child_mut(ns::MC, "AlternateContent") {
                    wrapper.remove_children(ns::MC, "Fallback");
                    f.origin = office_core::model::Origin::new(el);
                }
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use office_engine::measure::FixedMeasurer;

    use super::super::tests::{deck_with_equation, wrapped, x_squared};
    use super::*;

    const SLIDE: &str = "ppt/slides/slide1.xml";

    fn spec(v: &SlidesView) -> serde_json::Value {
        serde_json::from_str(v.selected_equation().unwrap().strip_prefix(LATEX_MATH_PREFIX).unwrap()).unwrap()
    }

    fn omml(tex: &str, spec: &serde_json::Value) -> String {
        let color = u32::from_str_radix(&spec["color"].as_str().unwrap()[1..], 16).unwrap();
        office_math::tex_to_omml(tex, true, spec["fontSizePt"].as_f64().unwrap(), color, office_math::OmmlTarget::Slides).unwrap().xml
    }

    #[test]
    fn powerpoints_equation_is_changed_in_its_text() {
        office_math::set_font(include_bytes!("../../../../src/engine/fonts/math/latinmodern-math.otf").to_vec());
        let mut m = FixedMeasurer::default();
        let mut v = SlidesView::open(&deck_with_equation(&x_squared())).unwrap();
        v.select_frames(vec![7]);
        let was = spec(&v);
        assert!(was["latex"].as_str().unwrap().contains("^") && was["fontSizePt"] == 40.0 && was["display"] == false, "{was}");
        let (_, place) = v.picked_equation().unwrap();

        // A double-click on it finds it, and one on the words beside doesn't.
        let f = v.frame(7).unwrap().shape.xfrm.clone().unwrap();
        let (x, y) = (f.x.0 as f64 / 9525.0, f.y.0 as f64 / 9525.0);
        assert!(!v.pick_equation(&mut m, 7, x + 12.0, y + 30.0));
        let hit = (20..200).step_by(4).find(|dx| v.pick_equation(&mut m, 7, x + f64::from(*dx), y + 40.0));
        assert!(hit.is_some());
        assert_eq!(v.picked_equation().unwrap().1, place);

        // The accent color stays the theme's, and what's in the text's own color says none.
        let mut tex = was["latex"].as_str().unwrap().to_string();
        tex.replace_range(tex.rfind('2').unwrap()..=tex.rfind('2').unwrap(), "3");
        let tag = v.selected_equation().unwrap();
        assert!(!v.update_equation("another", &omml(&tex, &was), true));
        assert!(v.update_equation(&tag, &omml(&tex, &was), true));
        let [wrapper, shape, _] = wrapped(&v.save().unwrap(), SLIDE);
        let math = shape.descendant(ns::A14, "m").unwrap().to_xml_string();
        assert!(math.contains("accent1") && !math.contains("srgbClr") && math.contains(">3<"), "{math}");
        assert!(math.contains("sz=\"4000\"") && !math.contains("oMathPara"), "beside text it's in the line: {math}");
        assert!(shape.to_xml_string().contains("So "));
        assert!(wrapper.child(ns::MC, "Fallback").is_none(), "the picture is of the old one");
        assert_eq!(spec(&v)["latex"], tex);
        assert!(v.undo());
        assert_eq!(spec(&v), was);
    }

    #[test]
    fn writans_equation_changed_in_powerpoint_opens_as_it_is_now() {
        let mut m = FixedMeasurer::default();
        let mut v = SlidesView::blank();
        let made = office_math::tex_to_omml("a+b", true, 28.0, 0, office_math::OmmlTarget::Slides).unwrap();
        let tag = json!({ "v": 1, "latex": "a+b", "display": true, "fontSizePt": 28, "color": "#000000", "f": made.fingerprint });
        let id = v.insert_math(&format!("{LATEX_MATH_PREFIX}{tag}"), &made.xml, "a+b", 120.0, 40.0);
        assert!(v.selected_equation().is_none(), "its own LaTeX says it");
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(pkg.part(SLIDE).unwrap().to_vec()).unwrap();
        assert!(xml.contains("<m:t>b</m:t>"), "{xml}");
        pkg.replace(SLIDE, xml.replace("<m:t>b</m:t>", "<m:t>c</m:t>").into_bytes()).unwrap();
        let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        v.select_frames(vec![id]);
        let now = spec(&v);
        assert_eq!((now["latex"].as_str().unwrap().replace(' ', "").as_str(), &now["display"]), ("a+c", &json!(true)));
        let tag = v.selected_equation().unwrap();
        assert!(v.update_equation(&tag, &omml("a+d", &now), true));
        assert_eq!(v.frame(id).unwrap().description, None);
        assert!(v.begin_edit(&mut m, id, None));
        let [_, shape, _] = wrapped(&v.save().unwrap(), SLIDE);
        assert!(shape.descendant(ns::M, "oMathPara").is_some() && shape.to_xml_string().contains(">d<"));
    }

    #[test]
    fn a_script_or_look_changed_in_powerpoint_counts_though_the_text_is_the_same() {
        let made = office_math::tex_to_omml("x^2", true, 28.0, 0, office_math::OmmlTarget::Slides).unwrap();
        let live = |xml: &str| office_core::xml::parse_element(xml).unwrap();
        let spec = json!({ "latex": "x^2", "display": true, "fontSizePt": 28, "color": "#000000" });
        let changed = |xml: &str| changed_since(&live(xml), &spec);
        assert!(!changed(&made.xml));
        let saved = made.xml.replace("<m:sSup>", "<m:sSup><m:sSupPr><m:ctrlPr/></m:sSupPr>");
        assert!(!changed(&saved), "only saved by PowerPoint: {saved}");
        assert!(changed(&saved.replace("sSup", "sSub").replace("m:sup>", "m:sub>")));
        assert!(changed(&saved.replace("2800", "4000")) && changed(&saved.replace("000000", "FF0000")));
        assert!(changed(&saved.replace(r#"<a:srgbClr val="000000"/>"#, r#"<a:schemeClr val="accent1"/>"#)));
    }

    #[test]
    fn an_equation_is_found_again_and_keeps_each_color() {
        let mut v = SlidesView::blank();
        let id = v.insert_text_box();
        let run =
            |t: &str, c: &str| format!(r#"<m:r><a:rPr><a:solidFill><a:schemeClr val="{c}"/></a:solidFill></a:rPr><m:t>{t}</m:t></m:r>"#);
        let raw = |a: &str, b: &str| {
            let f = format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", run(a, "accent1"), run(b, "accent2"));
            let xml = format!(r#"<a14:m xmlns:a14="{}" xmlns:a="{}" xmlns:m="{}"><m:oMath>{f}</m:oMath></a14:m>"#, ns::A14, ns::A, ns::M);
            Inline::Raw { xml: office_core::xml::parse_element(&xml).unwrap() }
        };
        let para = |content| office_core::model::Paragraph { content, ..Default::default() };
        let change = |v: &mut SlidesView, paras: Vec<_>| {
            v.change_slide(0, None, |s| {
                with_frame_blocks(find_frame_mut(&mut s.frames, id).unwrap(), |b| *b = paras.into_iter().map(Block::Paragraph).collect())
            });
        };
        change(&mut v, vec![para(vec![raw("a", "b")]), para(vec![raw("c", "d")])]);
        let sel = |p| Selection { anchor: Pos::new(Path::top(p), 0), focus: Pos::new(Path::top(p), 3) };
        assert!(v.select_text(id, sel(1)));
        let (tag, was) = (v.selected_equation().unwrap(), spec(&v));
        // Someone puts a paragraph above: the first one is now where the second was.
        change(&mut v, vec![para(Vec::new()), para(vec![raw("a", "b")]), para(vec![raw("c", "d")])]);
        let tex = was["latex"].as_str().unwrap();
        assert!(v.update_equation(&tag, &omml(tex, &was), false));
        let all: Vec<String> = v.frame(id).unwrap().paragraphs().iter().map(|p| format!("{:?}", p.content)).collect();
        let said = |i: usize, what: &str| all[i].contains(what);
        assert!(said(1, "\"a\"") && said(2, "\"c\"") && said(2, "accent1") && said(2, "accent2"), "{all:?}");
    }
}
