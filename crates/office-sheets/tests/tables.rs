use office_core::model::CellRef;
use office_core::opc::Package;
use office_core::xml::{ns, Element, Node};
use office_sheets::view::SheetsView;

const FIXTURE: &[u8] = include_bytes!("v111-table-row-base.xlsx");
const TABLE: &str = "xl/tables/table1.xml";

fn table_column(table: &Element) -> &Element {
    table.child(ns::X, "tableColumns").unwrap().children_named(ns::X, "tableColumn").nth(1).unwrap()
}

#[test]
fn lookups_and_aggregates_use_table_columns_and_defined_names() {
    let mut pkg = Package::read(FIXTURE).unwrap();
    let mut workbook = pkg.xml("xl/workbook.xml").unwrap();
    let names = workbook.root.child_mut(ns::X, "definedNames").unwrap();
    for (name, formula) in [
        ("Items", "Sheet2!$G$2:$G$3"),
        ("Amounts", "RefTable[Reference]"),
        ("Prices", "Sheet2!$G$2:$H$3"),
        ("Alias", "Items"),
        ("Constant", "3+4"),
        ("Both", "(Sheet2!$G$2,Sheet2!$G$3)"),
        ("LoopName", "LoopName"),
    ] {
        names.push(Element::new(ns::X, "definedName").with_attr("", "name", name).with_text(formula));
    }
    pkg.replace("xl/workbook.xml", workbook.to_bytes()).unwrap();
    let mut view = SheetsView::open(&pkg.to_bytes().unwrap(), "table.xlsx").unwrap();
    view.set_input(1, CellRef::parse("H2").unwrap(), "10");
    view.set_input(1, CellRef::parse("H3").unwrap(), "20");
    for (i, (formula, expected)) in [
        ("VLOOKUP(2,RefTable,2,FALSE)", "20"),
        ("VLOOKUP(1,Prices,2,FALSE)", "10"),
        ("XLOOKUP(2,RefTable[Item],RefTable[Reference])", "20"),
        ("XLOOKUP(1,Alias,Amounts)", "10"),
        ("SUMIF(Items,2,Amounts)", "20"),
        ("SUMIF(RefTable[Item],1,RefTable[Reference])", "10"),
        ("COUNTIF(Items,2)", "1"),
        ("COUNTIF(RefTable[Item],1)", "1"),
        ("AVERAGEIF(Items,2,RefTable[Reference])", "20"),
        ("SUMIFS(RefTable[Reference],Items,2)", "20"),
        ("COUNTIFS(RefTable[Item],1,Amounts,10)", "1"),
        ("AVERAGEIFS(Amounts,Alias,1)", "10"),
        ("MAXIFS(Amounts,RefTable[Item],2)", "20"),
        ("MINIFS(RefTable[Reference],Items,1)", "10"),
        ("HLOOKUP(10,Prices,2,FALSE)", "20"),
        ("INDEX(Amounts,MATCH(2,Items,0))", "20"),
        ("XMATCH(2,RefTable[Item])", "2"),
        ("ROWS(Amounts)", "2"),
        ("COLUMNS(Prices)", "2"),
        ("COUNTBLANK(Items)", "0"),
        ("SUM(INDEX(Prices,,2))", "30"),
        ("MATCH(2,INDEX(Prices,,1),0)", "2"),
        ("SUM(Amounts,RefTable[Item])", "33"),
        ("SUM(Constant,Both)", "10"),
        ("COUNTIF(Both,2)", "1"),
        ("SUM(LoopName)", "#REF!"),
        ("SUM(RefTable[Missing])", "#REF!"),
        ("COUNTIF(NotDefined,2)", "#NAME?"),
    ]
    .iter()
    .enumerate()
    {
        let at = CellRef::new(i as u32, 3);
        view.set_input(0, at, &format!("={formula}"));
        assert_eq!(view.cell_info(0, at).display, *expected, "{formula}");
    }
    view.set_input(1, CellRef::parse("H3").unwrap(), "42");
    for row in [0, 2, 4, 9] {
        assert_eq!(view.cell_info(0, CellRef::new(row, 3)).display, "42");
    }
}
