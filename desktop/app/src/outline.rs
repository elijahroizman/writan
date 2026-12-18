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
            catalog,
            pages,
            names: None,
            dests,
        })
    }
    pub fn page(&mut self, source: &Dict<'a>, key: &[u8]) -> Option<usize> {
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
        self.pages.get(&id).copied()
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
        let action = item
            .get::<Dict>(b"A")
            .filter(|a| a.get::<Name>(b"S").is_some_and(|s| s.as_str() == "GoTo"));
        let page = if item.contains_key(b"Dest") {
            targets.page(&item, b"Dest")
        } else {
            action.and_then(|a| targets.page(&a, b"D"))
        };
        items.push(Bookmark { title, depth, page });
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
        d.objects.insert(third,dictionary!{"Title"=>Object::string_literal("Remote"),"A"=>dictionary!{"S"=>"GoToR","D"=>target.clone()}}.into());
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
                ("Remote", 0, None)
            ]
        );
        Ok(())
    }
}
