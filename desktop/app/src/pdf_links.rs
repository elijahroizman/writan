// Link annotations on a PDF page. Follow only local pages and web or mail
// addresses. Never run JavaScript, launch files or open remote documents.
use crate::outline::Targets;
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Rect, String as PdfString},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page, and a spot on it in points from its top.
    Page(usize, Option<f32>),
    Web(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    // Left, top, right and bottom as fractions of the page as shown.
    pub rect: [f32; 4],
    pub target: Target,
}

const LIMIT: usize = 1000;

// Schemes the system may open. Anything else, like file: or javascript:, is
// dropped, matching main's PDF viewer.
pub fn safe(uri: &str) -> bool {
    let lower = uri.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| lower.starts_with(s))
        && uri.len() < 4096
        && !uri.chars().any(char::is_control)
}

pub fn read(pdf: &Pdf, index: usize) -> Vec<Link> {
    let mut links = vec![];
    let Some(page) = pdf.pages().get(index) else {
        return links;
    };
    let Some(annots) = page.raw().get::<Array>(b"Annots") else {
        return links;
    };
    let (width, height) = page.render_dimensions();
    let matrix = page.initial_transform(true).as_coeffs();
    let mut targets = Targets::new(pdf);
    for annot in annots.filter_iter::<Dict>().take(LIMIT) {
        if annot
            .get::<Name>(b"Subtype")
            .is_none_or(|s| s.as_str() != "Link")
        {
            continue;
        }
        let Some(Rect { x0, y0, x1, y1 }) = annot.get::<Rect>(b"Rect") else {
            continue;
        };
        let action = annot.get::<Dict>(b"A");
        let kind = action.as_ref().and_then(|a| a.get::<Name>(b"S"));
        let target = match kind.as_ref().map(|s| s.as_str()) {
            Some("URI") => action
                .as_ref()
                .and_then(|a| a.get::<PdfString>(b"URI"))
                .and_then(|u| String::from_utf8(u.as_bytes().to_vec()).ok())
                .filter(|u| safe(u))
                .map(Target::Web),
            Some("GoTo") => targets
                .as_mut()
                .and_then(|t| t.place(action.as_ref()?, b"D"))
                .map(|(p, y)| Target::Page(p, y)),
            Some(_) => None,
            None => targets
                .as_mut()
                .and_then(|t| t.place(&annot, b"Dest"))
                .map(|(p, y)| Target::Page(p, y)),
        };
        let Some(target) = target else { continue };
        let [a, b, c, d, e, f] = matrix;
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
            (
                (a * x + c * y + e) as f32 / width,
                (b * x + d * y + f) as f32 / height,
            )
        });
        let l = corners.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let r = corners.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let t = corners.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let bottom = corners.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        let rect = [l.max(0.), t.max(0.), r.min(1.), bottom.min(1.)];
        if rect.iter().all(|v| v.is_finite()) && rect[0] < rect[2] && rect[1] < rect[3] {
            links.push(Link { rect, target });
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::{Link, Target, read, safe};
    use hayro::hayro_syntax::Pdf;
    use lopdf::{Document, Object, dictionary};
    #[test]
    fn reads_page_and_web_links_and_drops_unsafe_ones() -> anyhow::Result<()> {
        let mut d = Document::with_version("1.7");
        let pages = d.new_object_id();
        let media = vec![0.into(), 0.into(), 200.into(), 100.into()];
        let second =
            d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>media.clone()});
        let rect = |x: i64| Object::Array(vec![x.into(), 50.into(), (x + 20).into(), 100.into()]);
        let annots = vec![
            dictionary! {"Subtype"=>"Link","Rect"=>rect(0),"Dest"=>vec![second.into(), Object::Name(b"Fit".to_vec())]},
            dictionary! {"Subtype"=>"Link","Rect"=>rect(40),"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://example.com/a")}},
            dictionary! {"Subtype"=>"Link","Rect"=>rect(80),"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("file:///etc/passwd")}},
            dictionary! {"Subtype"=>"Link","Rect"=>rect(120),"A"=>dictionary!{"S"=>"JavaScript","JS"=>Object::string_literal("app.alert(1)")}},
            dictionary! {"Subtype"=>"Link","Rect"=>rect(160),"A"=>dictionary!{"S"=>"GoToR","F"=>Object::string_literal("other.pdf"),"D"=>vec![0.into()]}},
        ]
        .into_iter()
        .map(|a| Object::Reference(d.add_object(a)))
        .collect::<Vec<_>>();
        // The first page is turned a quarter, so links move with it.
        let first = d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>media,"Rotate"=>90,"Annots"=>annots});
        d.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Kids"=>vec![first.into(), second.into()],"Count"=>2}
                .into(),
        );
        let root = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        d.trailer.set("Root", root);
        let mut data = Vec::new();
        d.save_to(&mut data)?;
        let links = read(&Pdf::new(data).unwrap(), 0);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].target, Target::Page(1, None));
        assert_eq!(links[1].target, Target::Web("https://example.com/a".into()));
        let Link {
            rect: [l, t, r, b], ..
        } = links[0];
        // A 200 x 100 page turned right shows as 100 x 200. Its top half
        // becomes the right half, and x from 0 to 20 the top tenth.
        assert!((l - 0.5).abs() < 1e-4 && (r - 1.).abs() < 1e-4, "{l} {r}");
        assert!(t.abs() < 1e-4 && (b - 0.1).abs() < 1e-4, "{t} {b}");
        assert!(safe("MAILTO:a@b.c") && !safe("javascript:x") && !safe("https://a\nb"));
        Ok(())
    }
}
