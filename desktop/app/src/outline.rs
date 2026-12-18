// PDF bookmarks are read from the current page tree. Never execute outline
// actions or resolve remote destinations, even when they have a local D key.
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, String as PdfString},
};
use std::collections::{HashMap, HashSet};

pub struct Bookmark {
    pub title: String,
    pub depth: usize,
    pub page: Option<usize>,
    /// Where on the page, in points from its top.
    pub y: Option<f32>,
    /// A web or mail address, opened like a link.
    pub url: Option<String>,
}

const LIMIT: usize = 5000;

fn named<'a>(catalog: &Dict<'a>) -> HashMap<Vec<u8>, Array<'a>> {
    let mut entries = HashMap::new();
    let Some(names) = catalog
        .get::<Dict>(b"Names")
        .and_then(|n| n.get::<Dict>(b"Dests"))
    else {
        return entries;
    };
    let mut stack = vec![names];
    let mut seen = HashSet::new();
    let mut budget = LIMIT;
    while let Some(node) = stack.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if node.obj_id().is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        if let Some(pairs) = node.get::<Array>(b"Names") {
            let mut iter = pairs.flex_iter();
            while budget > 0 {
                let Some(name) = iter.next::<PdfString>() else {
                    break;
                };
                budget -= 1;
                let Some(value) = iter.next::<hayro::hayro_syntax::object::Object>() else {
                    break;
                };
                use hayro::hayro_syntax::object::Object;
                let dest = match value {
                    Object::Array(a) => Some(a),
                    Object::Dict(d) => d.get::<Array>(b"D"),
                    _ => None,
                };
                if let Some(dest) = dest
                    && name.as_bytes().len() < 4096
                {
                    entries.insert(name.as_bytes().to_vec(), dest);
                }
            }
        }
        if let Some(kids) = node.get::<Array>(b"Kids") {
            stack.extend(
                kids.filter_iter::<Dict>()
                    .take(budget.saturating_sub(stack.len())),
            );
        }
    }
    entries
}
// Resolves local destinations: an array, a named destination or a name in
// the catalog's Dests dictionary. Remote destinations stay unresolved.
pub struct Targets<'a> {
    pdf: &'a Pdf,
    catalog: Dict<'a>,
    pages: HashMap<hayro::hayro_syntax::object::ObjectIdentifier, usize>,
    names: Option<HashMap<Vec<u8>, Array<'a>>>,
    dests: Option<Dict<'a>>,
}
impl<'a> Targets<'a> {
    pub fn new(pdf: &'a Pdf) -> Option<Self> {
        let xref = pdf.xref();
        let catalog = xref.get::<Dict>(xref.root_id())?;
        let pages = pdf
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((p.raw().obj_id()?, i)))
            .collect();
        let dests = catalog.get::<Dict>(b"Dests");
        Some(Self {
            pdf,
            catalog,
            pages,
            names: None,
            dests,
        })
    }
    /// The page a destination goes to, and how far down it in points from the
    /// top of the page as shown, for /XYZ, /FitH, /FitBH and /FitR.
    pub fn place(&mut self, source: &Dict<'a>, key: &[u8]) -> Option<(usize, Option<f32>)> {
        let dest = source
            .get::<Array>(key)
            .or_else(|| {
                let name = source.get::<PdfString>(key)?;
                self.names
                    .get_or_insert_with(|| named(&self.catalog))
                    .get(name.as_bytes())
                    .cloned()
            })
            .or_else(|| {
                let key = source.get::<Name>(key)?;
                let dict = self.dests.as_ref()?;
                dict.get::<Array>(key.as_str())
                    .or_else(|| dict.get::<Dict>(key.as_str())?.get::<Array>(b"D"))
            })?;
        let id = dest.flex_iter().next::<Dict>()?.obj_id()?;
        let page = self.pages.get(&id).copied()?;
        use hayro::hayro_syntax::object::Object;
        let rest = dest.iter::<Object>().skip(1).take(6).collect::<Vec<_>>();
        let number = |i: usize| match rest.get(i) {
            Some(Object::Number(n)) => Some(n.as_f32()),
            _ => None,
        };
        let (x, y) = match rest.first() {
            Some(Object::Name(n)) => match n.as_str() {
                "XYZ" => (number(1).unwrap_or(0.), number(2)),
                "FitH" | "FitBH" => (0., number(1)),
                "FitR" => (number(1).unwrap_or(0.), number(4)),
                _ => (0., None),
            },
            _ => (0., None),
        };
        let y = y.and_then(|y| {
            let p = self.pdf.pages().get(page)?;
            let [_, b, _, d, _, f] = p.initial_transform(true).as_coeffs();
            let shown = (b * f64::from(x) + d * f64::from(y) + f) as f32;
            let (_, h) = p.render_dimensions();
            (shown.is_finite() && (0.0..=h).contains(&shown)).then_some(shown)
        });
        Some((page, y))
    }
}
pub fn read(pdf: &Pdf) -> Vec<Bookmark> {
    let mut items = vec![];
    let Some(mut targets) = Targets::new(pdf) else {
        return items;
    };
    let Some(first) = targets
        .catalog
        .get::<Dict>(b"Outlines")
        .and_then(|d| d.get::<Dict>(b"First"))
    else {
        return items;
    };
    let mut stack = vec![(first, 0)];
    let mut seen = HashSet::new();
    while let Some((item, depth)) = stack.pop() {
        if items.len() >= LIMIT {
            break;
        }
        if item.obj_id().is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        if let Some(next) = item.get::<Dict>(b"Next") {
            stack.push((next, depth))
        }
        if depth < 32
            && let Some(child) = item.get::<Dict>(b"First")
        {
            stack.push((child, depth + 1))
        }
        let title = item
            .get::<PdfString>(b"Title")
            .filter(|s| s.as_bytes().len() < 8192)
            .and_then(|s| {
                lopdf::decode_text_string(&lopdf::Object::string_literal(s.as_bytes())).ok()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Untitled".into());
        let action = item.get::<Dict>(b"A");
        let kind = action
            .as_ref()
            .and_then(|a| a.get::<Name>(b"S"))
            .map(|s| s.as_str().to_string());
        let place = if item.contains_key(b"Dest") {
            targets.place(&item, b"Dest")
        } else if kind.as_deref() == Some("GoTo") {
            action.as_ref().and_then(|a| targets.place(a, b"D"))
        } else {
            None
        };
        // Main opens only web and mail addresses from the outline.
        let url = (kind.as_deref() == Some("URI"))
            .then(|| action.as_ref()?.get::<PdfString>(b"URI"))
            .flatten()
            .and_then(|u| String::from_utf8(u.as_bytes().to_vec()).ok())
            .filter(|u| crate::pdf_links::safe(u));
        items.push(Bookmark {
            title,
            depth,
            page: place.map(|p| p.0),
            y: place.and_then(|p| p.1),
            url,
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::{Pdf, read};
    use lopdf::{Document, Object, dictionary};
    #[test]
    fn resolves_local_bookmarks_only_and_stops_on_cycles() -> anyhow::Result<()> {
        let mut d = Document::with_version("1.7");
        let pages = d.new_object_id();
        let page=d.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()]});
        d.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
        );
        let first = d.new_object_id();
        let second = d.new_object_id();
        let third = d.new_object_id();
        let name = Object::string_literal("top");
        let target = Object::Array(vec![page.into(), Object::Name(b"Fit".to_vec())]);
        d.objects.insert(first,dictionary!{"Title"=>Object::string_literal("Direct"),"Dest"=>target.clone(),"First"=>second,"Next"=>third}.into());
        d.objects.insert(second,dictionary!{"Title"=>Object::string_literal("Named"),"A"=>dictionary!{"S"=>"GoTo","D"=>name.clone()},"Next"=>first}.into());
        let fourth = d.new_object_id();
        let fifth = d.new_object_id();
        d.objects.insert(third,dictionary!{"Title"=>Object::string_literal("Remote"),"A"=>dictionary!{"S"=>"GoToR","D"=>target.clone()},"Next"=>fourth}.into());
        let spot = Object::Array(vec![
            page.into(),
            Object::Name(b"XYZ".to_vec()),
            Object::Null,
            692.into(),
            Object::Null,
        ]);
        d.objects.insert(
            fourth,
            dictionary! {"Title"=>Object::string_literal("Spot"),"Dest"=>spot,"Next"=>fifth}.into(),
        );
        d.objects.insert(fifth,dictionary!{"Title"=>Object::string_literal("Site"),"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://example.com")}}.into());
        let root=d.add_object(dictionary!{"Type"=>"Catalog","Pages"=>pages,"Outlines"=>dictionary!{"First"=>first},"Names"=>dictionary!{"Dests"=>dictionary!{"Names"=>vec![name,target]}}});
        d.trailer.set("Root", root);
        let mut data = Vec::new();
        d.save_to(&mut data)?;
        let entries = read(&Pdf::new(data).unwrap());
        assert_eq!(
            entries
                .iter()
                .map(|e| (e.title.as_str(), e.depth, e.page))
                .collect::<Vec<_>>(),
            [
                ("Direct", 0, Some(0)),
                ("Named", 1, Some(0)),
                ("Remote", 0, None),
                ("Spot", 0, Some(0)),
                ("Site", 0, None),
            ]
        );
        // 692 points up a 792-point page is 100 points from its top.
        assert_eq!(entries[3].y, Some(100.));
        assert_eq!(entries[4].url.as_deref(), Some("https://example.com"));
        assert!(entries[2].url.is_none() && entries[0].y.is_none());
        Ok(())
    }
}
