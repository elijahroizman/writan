// Checks Office files with Microsoft's Open XML SDK, and fails if one breaks Office's formats.
//   dotnet run --project tests/office-validator -- file.docx file.pptx file.xlsx
// It doesn't know everything Office checks: a file without errors here can still need a repair there.
using DocumentFormat.OpenXml;
using DocumentFormat.OpenXml.Packaging;
using DocumentFormat.OpenXml.Validation;

var failed = false;
foreach (var file in args) {
    using OpenXmlPackage package = Path.GetExtension(file) switch {
        ".docx" => WordprocessingDocument.Open(file, false),
        ".pptx" => PresentationDocument.Open(file, false),
        _ => SpreadsheetDocument.Open(file, false),
    };
    var errors = new OpenXmlValidator(FileFormatVersions.Microsoft365).Validate(package)
        // Office opens files that repeat a drawing's id, and Excel saves some: what stands in for each slicer in
        // older versions has id 0.
        .Where(e => !(e.Id == "Sem_UniqueAttributeValue" && e.Node?.LocalName is "cNvPr" or "docPr"))
        .ToList();
    foreach (var e in errors) Console.WriteLine($"{Path.GetFileName(file)}: {e.Part?.Uri} {e.Path?.XPath}: {e.Description}");
    failed |= errors.Count > 0;
}
return failed ? 1 : 0;
