//! Alt text: what a picture, shape, chart, table or group is described as to someone who can't see
//! it, or that it's only decoration. All three formats keep it in the object's non-visual properties
//! (`p:cNvPr`, `xdr:cNvPr`, `wp:docPr`).

use serde::{Deserialize, Serialize};

use crate::units::parse_bool;
use crate::xml::{ns, Element, Node};

const DECORATIVE: &str = "http://schemas.microsoft.com/office/drawing/2017/decorative";
const DECORATIVE_URI: &str = "{C183D7F6-B498-43B3-948B-1728B52AA6E4}";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AltText {
    pub text: String,
    /// Only there for its looks, so a screen reader passes over it. It has no text then.
    pub decorative: bool,
}

impl AltText {
    pub fn new(text: Option<&str>, decorative: bool) -> AltText {
        AltText { text: text.unwrap_or_default().to_string(), decorative }
    }

    pub fn is_none(&self) -> bool {
        self.text.is_empty() && !self.decorative
    }

    /// The text to keep, tidied: none for a decoration, or for only spaces.
    pub fn description(&self) -> Option<String> {
        let text = self.text.trim();
        (!self.decorative && !text.is_empty()).then(|| text.to_string())
    }

    /// Reads an object's non-visual properties.
    pub fn read(props: &Element) -> AltText {
        AltText::new(props.attr("descr"), is_decorative(props))
    }
}

/// Whether non-visual properties mark their object as decorative.
pub fn is_decorative(props: &Element) -> bool {
    props.descendant(DECORATIVE, "decorative").is_some_and(|e| e.attr("val").and_then(parse_bool).unwrap_or(false))
}

/// Puts a description in non-visual properties, and marks them decorative or not, touching only what
/// changed.
pub fn patch(props: &mut Element, description: Option<&str>, decorative: bool) {
    match description {
        Some(d) if props.attr("descr") == Some(d) => {}
        Some(d) => props.set_attr("", "descr", d),
        None => {
            props.remove_attr("", "descr");
        }
    }
    if is_decorative(props) == decorative {
        return;
    }
    let mut list = props.child(ns::A, "extLst").cloned().unwrap_or_else(|| Element::new(ns::A, "extLst"));
    list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr("uri") == Some(DECORATIVE_URI)));
    props.remove_children(ns::A, "extLst");
    if decorative {
        let mut mark = Element::new(DECORATIVE, "decorative").with_attr("", "val", "1");
        mark.prefix = Some("adec".into());
        mark.declare(Some("adec"), DECORATIVE);
        list.push(Element::new(ns::A, "ext").with_attr("", "uri", DECORATIVE_URI).with_child(mark));
    }
    if list.elements().next().is_some() {
        // The last of their children, after what a click does.
        props.push(list);
    }
}

/// Puts alt text on a Word drawing (`wp:inline`, `wp:anchor`). A picture can say it in its own
/// properties too, which then goes along.
pub fn patch_drawing(drawing: &mut Element, description: Option<&str>, decorative: bool) {
    if let Some(props) = drawing.child_mut(ns::WP, "docPr") {
        patch(props, description, decorative);
    }
    let picture = [(ns::A, "graphic"), (ns::A, "graphicData"), (ns::PIC, "pic"), (ns::PIC, "nvPicPr"), (ns::PIC, "cNvPr")];
    let props = picture.iter().try_fold(drawing, |el, (ns, local)| el.child_mut(ns, local));
    if let Some(props) = props.filter(|p| !AltText::read(p).is_none()) {
        patch(props, description, decorative);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse_element;

    #[test]
    fn marks_and_unmarks_as_office_does() {
        let id = r#"<a:ext uri="{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}"><a16:creationId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" id="{1}"/></a:ext>"#;
        let source = format!(
            r#"<p:cNvPr xmlns:p="{}" xmlns:a="{}" id="4" name="Picture 3" descr="A dog" title="Old title"><a:extLst>{id}</a:extLst></p:cNvPr>"#,
            ns::P,
            ns::A
        );
        let was = parse_element(&source).unwrap();
        assert_eq!(AltText::read(&was), AltText { text: "A dog".into(), decorative: false });
        let mut el = was.clone();
        patch(&mut el, Some("A dog"), false);
        assert_eq!(el, was, "nothing changed, nothing written");

        patch(&mut el, None, true);
        let xml = el.to_xml_string();
        assert!(xml.contains(r#"<a:ext uri="{C183D7F6-B498-43B3-948B-1728B52AA6E4}"><adec:decorative val="1" xmlns:adec="http://schemas.microsoft.com/office/drawing/2017/decorative"/></a:ext></a:extLst>"#), "{xml}");
        assert!(xml.contains("creationId") && xml.contains("Old title") && !xml.contains("descr"), "{xml}");
        assert_eq!(AltText::read(&parse_element(&xml).unwrap()), AltText { text: String::new(), decorative: true });

        patch(&mut el, Some("A dog"), false);
        assert!(el.same_content(&was));
        // Without anything else in it, the list goes with the mark.
        let mut plain = Element::new(ns::P, "cNvPr");
        patch(&mut plain, None, true);
        patch(&mut plain, None, false);
        assert_eq!(plain, Element::new(ns::P, "cNvPr"));
    }
}
