#!/usr/bin/env python3
"""Makes legacy.xls and legacy.ods, the same small workbook as LibreOffice saves it. Needs LibreOffice and python3-openpyxl."""

import datetime
import pathlib
import subprocess
import tempfile

import openpyxl
from openpyxl.chart import BarChart, Reference
from openpyxl.comments import Comment
from openpyxl.formatting.rule import CellIsRule
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.datavalidation import DataValidation

HERE = pathlib.Path(__file__).parent

book = openpyxl.Workbook()
sheet = book.active
sheet.title = "Budget"
for row in [("Region", "Plan", "Actual", "Change"), ("North", 1200, 1350.5), ("South", 980, 910.25), ("East", 1430, 1502)]:
    sheet.append(row)
for row in (2, 3, 4):
    sheet.cell(row, 4, f"=C{row}/B{row}-1").number_format = "0.0%"
cells = {
    "A5": "Total", "B5": "=SUM(B2:B4)", "C5": "=SUM(C2:C4)",
    "A7": "Checked", "B7": datetime.date(2024, 2, 29), "A8": "Rate", "B8": 0.175,
    "A9": "Best", "B9": "=INDEX(A2:A4,MATCH(MAX(C2:C4),C2:C4,0))",
    "A10": "Over plan", "B10": '=IF(C5>B5,"yes","no")', "A11": "From notes", "B11": "='Notes & more'!B2*Rate",
    "A12": "Long text that wraps", "A14": "Merged across", "A17": "Site",
}
for place, value in cells.items():
    sheet[place] = value
sheet["B7"].number_format, sheet["B8"].number_format = "yyyy-mm-dd", "0.0%"
for cell in sheet[1]:
    cell.font, cell.fill = Font(bold=True, color="FFFFFF"), PatternFill("solid", fgColor="1F3864")
for cell in sheet[5]:
    cell.font, cell.border = Font(bold=True), Border(top=Side("thin"))
for row in range(2, 6):
    for column in "BC":
        sheet[f"{column}{row}"].number_format = "#,##0.00"
sheet.column_dimensions["A"].width = 16
sheet["A12"].alignment = Alignment(wrap_text=True, horizontal="center")
sheet.merge_cells("A14:C14")
choices = DataValidation(type="list", formula1='"North,South,East"', allow_blank=True)
choices.add("A16")
sheet.add_data_validation(choices)
sheet.conditional_formatting.add("D2:D4", CellIsRule(operator="lessThan", formula=["0"], font=Font(color="C00000")))
sheet["C2"].comment = Comment("Includes the late order", "Sam")
sheet["A17"].hyperlink = "https://example.com/a?b=1"
chart = BarChart()
chart.title, chart.width, chart.height = "Plan and actual", 11, 6
chart.add_data(Reference(sheet, min_col=2, max_col=3, min_row=1, max_row=4), titles_from_data=True)
chart.set_categories(Reference(sheet, min_col=1, min_row=2, max_row=4))
sheet.add_chart(chart, "F2")
sheet.oddFooter.center.text = "Page &P of &N"
sheet.page_setup.orientation = "landscape"
sheet.print_title_rows = "1:1"

notes = book.create_sheet("Notes & more")
for row in [("Item", "Cost"), ("Paper", 40), ("Ink", 62.5)]:
    notes.append(row)
notes.auto_filter.ref = "A1:B3"
hidden = book.create_sheet("Hidden")
hidden["A1"], hidden.sheet_state = True, "hidden"
book.defined_names["Rate"] = DefinedName("Rate", attr_text="Budget!$B$8")
book.properties.title, book.properties.creator = "Budget", "Writan tests"

with tempfile.TemporaryDirectory() as folder:
    book.save(f"{folder}/legacy.xlsx")
    for kind in ("xls:MS Excel 97", "ods"):
        command = ["soffice", f"-env:UserInstallation=file://{folder}/profile", "--headless", "--convert-to", kind, "--outdir", str(HERE)]
        subprocess.run([*command, f"{folder}/legacy.xlsx"], check=True)
