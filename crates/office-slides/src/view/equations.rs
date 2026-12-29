//! Changing an equation in a shape's or table's text, as PowerPoint has them, through its LaTeX. A frame that Writan
//! made for one equation has its LaTeX in its description instead (`update_math`).

use office_core::formats::dml::read_run_props;
use office_core::model::{Block, Inline, RunProps, Slide};
use office_core::units::FontSize;
use office_core::xml::{ns, Element, Node};
use office_engine::display;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde_json::json;

use super::commands::{frame_blocks, frame_math_tag, with_frame_blocks, LATEX_MATH_PREFIX};
use super::math::{equation, plain_colors, whole_color};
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

fn plain_fill(run: &Element) -> Option<String> {
    run.path(ns::A, &["solidFill", "srgbClr"]).and_then(|c| c.attr("val")).map(str::to_ascii_uppercase)
}

impl SlidesView {
    /// The equation that's selected in the text being edited, or the only one in the shape or table picked.
    fn picked_equation(&self) -> Option<(u32, Place)> {
        let [id] = self.sel.frames[..] else { return None };
        let f = self.shown()?.frames.iter().find(|f| f.id == id).filter(|f| frame_math_tag(f).is_none())?;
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
        let slide = self.shown()?;
        let (mut eq, there) = self.equation_there(slide, id, &place)?;
        let paint = Paint::new(&self.doc, slide);
        let size = super::math::run_props(&eq).size.or(there.size).unwrap_or(FontSize::from_points(18.0));
        plain_colors(&mut eq, &paint);
        let whole = whole_color(&eq);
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

    /// Puts other Office Math, all of it in explicit colors and sizes, in place of the equation that's picked. What
    /// looks as it did goes on following the theme and the text around it.
    pub fn update_equation(&mut self, omml: &str, display: bool) -> bool {
        let Some((id, place)) = self.picked_equation() else { return false };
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
        assert!(v.update_equation(&omml(&tex, &was), true));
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
        assert!(v.update_equation(&omml("a+d", &now), true));
        assert_eq!(v.frame(id).unwrap().description, None);
        assert!(v.begin_edit(&mut m, id, None));
        let [_, shape, _] = wrapped(&v.save().unwrap(), SLIDE);
        assert!(shape.descendant(ns::M, "oMathPara").is_some() && shape.to_xml_string().contains(">d<"));
    }
}
