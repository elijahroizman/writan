// Run against a VITE_TEST_HOOKS build with WRITAN_URL set to its preview URL.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { inflateSync } from 'node:zlib'
import JSZip from 'jszip'
import { BASE, launch } from './harness.mjs'

const office = 'http://schemas.openxmlformats.org'
const relNs = office + '/officeDocument/2006/relationships'
const drawingNs = office + '/drawingml/2006'
const wordNs = office + '/wordprocessingml/2006/main'
const sheetNs = office + '/spreadsheetml/2006/main'
const presentationNs = office + '/presentationml/2006/main'
const fixedDate = new Date(Date.UTC(2000, 0, 1))
const letter = [612, 792]
const wideSlide = [960, 540]
const landscape = [792, 612]
const jpeg = readFileSync(new URL('../../../crates/office-pdf/tests/fixtures/pixels.jpg', import.meta.url))
// A 32x24 RGB PNG with a red-orange left half and a blue right half.
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAACAAAAAYCAIAAAAUMWhjAAAAKUlEQVR4nGN44aNAErKpuEESYhi1YNSCUQtGLRi1YNSCUQtGLRgaFgAAUNNQPf/p/PoAAAAASUVORK5CYII=', 'base64')
const escapeXml = (value) => value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;')

function relationships(entries) {
  return `<Relationships xmlns="${office}/package/2006/relationships">
    ${entries.map(([id, kind, target, external]) =>
      `<Relationship Id="${id}" Type="${relNs}/${kind}" Target="${escapeXml(target)}"${external ? ' TargetMode="External"' : ''}/>`).join('')}
  </Relationships>`
}

async function packageFile(main, parts) {
  const zip = new JSZip()
  const add = (name, content) => zip.file(name, content, { date: fixedDate, createFolders: false })
  add('_rels/.rels', relationships([['rId1', 'officeDocument', main]]))
  add('[Content_Types].xml', `<Types xmlns="${office}/package/2006/content-types">
    <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
    <Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/>
    <Default Extension="svg" ContentType="image/svg+xml"/>
    ${parts.filter(([, , type]) => type).map(([name, , type]) =>
      `<Override PartName="/${name}" ContentType="application/vnd.openxmlformats-officedocument.${type}+xml"/>`).join('')}
  </Types>`)
  for (const [name, content] of parts) add(name, content)
  return await zip.generateAsync({ type: 'base64' })
}

const run = (text) => `<w:r><w:t xml:space="preserve">${escapeXml(text)}</w:t></w:r>`
const paragraph = (text) => `<w:p>${run(text)}</w:p>`

function word(body, refs = '', parts = []) {
  return packageFile('word/document.xml', [
    ['word/document.xml', `<w:document xmlns:w="${wordNs}" xmlns:r="${relNs}"
      xmlns:m="${office}/officeDocument/2006/math" xmlns:wp="${drawingNs}/wordprocessingDrawing"
      xmlns:a="${drawingNs}/main" xmlns:pic="${drawingNs}/picture">
      <w:body>${body}<w:sectPr>${refs}<w:pgSz w:w="12240" w:h="15840"/>
        <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>
      </w:sectPr></w:body></w:document>`, 'wordprocessingml.document.main'],
    ...parts,
  ])
}

function table() {
  const borders = ['top', 'left', 'bottom', 'right', 'insideH', 'insideV'].map((side) =>
    `<w:${side} w:val="single" w:sz="12" w:color="CC0000"/>`).join('')
  const cell = (label, shade) => `<w:tc><w:tcPr><w:tcW w:w="2700" w:type="dxa"/>
    ${shade ? '<w:shd w:val="clear" w:fill="00CC00"/>' : ''}</w:tcPr>${paragraph(label)}</w:tc>`
  return word(`<w:tbl><w:tblPr><w:tblW w:w="5400" w:type="dxa"/><w:tblBorders>${borders}</w:tblBorders></w:tblPr>
    <w:tblGrid><w:gridCol w:w="2700"/><w:gridCol w:w="2700"/></w:tblGrid>
    <w:tr>${cell('Shaded cell', true)}${cell('Bordered cell', false)}</w:tr></w:tbl>`)
}

function wordFurniture() {
  return word(
    `<w:p>${run('Note anchor')}<w:r><w:footnoteReference w:id="1"/></w:r></w:p>`,
    '<w:headerReference w:type="default" r:id="header"/><w:footerReference w:type="default" r:id="footer"/>',
    [
      ['word/_rels/document.xml.rels', relationships([
        ['header', 'header', 'header1.xml'], ['footer', 'footer', 'footer1.xml'], ['notes', 'footnotes', 'footnotes.xml'],
      ])],
      ['word/header1.xml', `<w:hdr xmlns:w="${wordNs}">${paragraph('Header sentinel')}</w:hdr>`, 'wordprocessingml.header'],
      ['word/footer1.xml', `<w:ftr xmlns:w="${wordNs}">${paragraph('Footer sentinel')}</w:ftr>`, 'wordprocessingml.footer'],
      ['word/footnotes.xml', `<w:footnotes xmlns:w="${wordNs}"><w:footnote w:id="1">
        <w:p><w:r><w:footnoteRef/></w:r>${run('Footnote sentinel')}</w:p>
      </w:footnote></w:footnotes>`, 'wordprocessingml.footnotes'],
    ],
  )
}

function wordPictures() {
  const picture = (id, rel, crop = '') => `<w:p><w:r><w:drawing><wp:inline>
    <wp:extent cx="1219200" cy="914400"/><wp:docPr id="${id}" name="Picture ${id}"/>
    <a:graphic><a:graphicData uri="${drawingNs}/picture"><pic:pic>
      <pic:nvPicPr><pic:cNvPr id="${id}" name="Picture ${id}"/><pic:cNvPicPr/></pic:nvPicPr>
      <pic:blipFill><a:blip r:embed="${rel}"/>${crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill>
      <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1219200" cy="914400"/></a:xfrm>
      <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
    </pic:pic></a:graphicData></a:graphic>
  </wp:inline></w:drawing></w:r></w:p>`
  const link = (id, text) => `<w:p><w:hyperlink r:id="${id}">${run(text)}</w:hyperlink></w:p>`
  return word(
    picture(1, 'png') + picture(2, 'jpg', '<a:srcRect l="25000" t="12500"/>') +
    link('safe', 'Writan homepage') + link('script', 'Script link label') + link('local', 'Local link label'),
    '',
    [
      ['word/_rels/document.xml.rels', relationships([
        ['png', 'image', 'media/chart.png'], ['jpg', 'image', 'media/pixels.jpg'],
        ['safe', 'hyperlink', 'https://writan.app', true], ['script', 'hyperlink', 'javascript:alert(1)', true],
        ['local', 'hyperlink', 'file:///etc/passwd', true],
      ])],
      ['word/media/chart.png', png],
      ['word/media/pixels.jpg', jpeg],
    ],
  )
}

function mathWord() {
  const mathRun = (text) => `<m:r><m:t>${text}</m:t></m:r>`
  const tag = 'writan:latex:' + JSON.stringify({
    v: 1, latex: String.raw`\sqrt{x^2+1}`, display: false, fontSizePt: 16, color: '#CC00CC', w: 90, h: 28,
  })
  return word(`<w:p>${run('Native equation')}
    <m:oMath><m:f><m:num>${mathRun('317')}</m:num><m:den>${mathRun('23')}</m:den></m:f></m:oMath></w:p>
    <w:p>${run('LaTeX equation')}<w:sdt><w:sdtPr><w:tag w:val="${escapeXml(tag)}"/></w:sdtPr>
    <w:sdtContent><m:oMath>${mathRun('0')}</m:oMath></w:sdtContent></w:sdt></w:p>`)
}

function chart(title) {
  return `<c:chartSpace xmlns:c="${drawingNs}/chart" xmlns:a="${drawingNs}/main"><c:chart>
    <c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>${title}</a:t></a:r></a:p></c:rich></c:tx></c:title>
    <c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>
      <c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Volume</c:v></c:tx>
        <c:spPr><a:solidFill><a:srgbClr val="0000CC"/></a:solidFill></c:spPr>
        <c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>Harbor</c:v></c:pt><c:pt idx="1"><c:v>Summit</c:v></c:pt></c:strLit></c:cat>
        <c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="2"/>
          <c:pt idx="0"><c:v>5</c:v></c:pt><c:pt idx="1"><c:v>12</c:v></c:pt>
        </c:numLit></c:val>
      </c:ser><c:axId val="10"/><c:axId val="20"/>
    </c:barChart>
    <c:catAx><c:axId val="10"/><c:scaling/><c:axPos val="b"/><c:crossAx val="20"/></c:catAx>
    <c:valAx><c:axId val="20"/><c:scaling/><c:axPos val="l"/><c:crossAx val="10"/></c:valAx>
    </c:plotArea></c:chart></c:chartSpace>`
}

function frame(prefix, id, x, y, w, h) {
  return `<${prefix}:graphicFrame><${prefix}:nvGraphicFramePr>
    <${prefix}:cNvPr id="4" name="Volume chart"/><${prefix}:cNvGraphicFramePr/>
    ${prefix === 'p' ? '<p:nvPr/>' : ''}
    </${prefix}:nvGraphicFramePr><${prefix}:xfrm><a:off x="${x}" y="${y}"/><a:ext cx="${w}" cy="${h}"/></${prefix}:xfrm>
    <a:graphic><a:graphicData uri="${drawingNs}/chart">
      <c:chart xmlns:c="${drawingNs}/chart" r:id="${id}"/>
    </a:graphicData></a:graphic></${prefix}:graphicFrame>`
}

function slides() {
  const shape = (text, linked) => `<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title ellipse"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
    <p:spPr><a:xfrm><a:off x="457200" y="457200"/><a:ext cx="5334000" cy="1143000"/></a:xfrm>
      <a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFCC00"/></a:solidFill>
    </p:spPr><p:txBody><a:bodyPr anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/>
      <a:r><a:rPr sz="3000">${linked ? '<a:hlinkClick r:id="site"/>' : ''}</a:rPr><a:t>${text}</a:t></a:r></a:p></p:txBody></p:sp>`
  const picture = `<p:pic><p:nvPicPr><p:cNvPr id="3" name="Sample PNG"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
    <p:blipFill><a:blip r:embed="picture"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
    <p:spPr><a:xfrm><a:off x="9144000" y="457200"/><a:ext cx="1219200" cy="914400"/></a:xfrm>
      <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>`
  const labels = ['Visible slide alpha', 'Hidden slide sentinel', 'Visible slide omega']
  return packageFile('ppt/presentation.xml', [
    ['ppt/presentation.xml', `<p:presentation xmlns:p="${presentationNs}" xmlns:r="${relNs}">
      <p:sldIdLst>${labels.map((_, i) => `<p:sldId id="${256 + i}" r:id="slide${i}"/>`).join('')}</p:sldIdLst>
      <p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>`, 'presentationml.presentation.main'],
    ['ppt/_rels/presentation.xml.rels', relationships(labels.map((_, i) => [`slide${i}`, 'slide', `slides/slide${i + 1}.xml`]))],
    ...labels.map((label, i) => [`ppt/slides/slide${i + 1}.xml`, `<p:sld xmlns:p="${presentationNs}"
      xmlns:a="${drawingNs}/main" xmlns:r="${relNs}"${i === 1 ? ' show="0"' : ''}>
      <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
        <p:grpSpPr/>${shape(label, i === 2)}${picture}${i === 0 ? frame('p', 'chart', 457200, 1828800, 6096000, 3810000) : ''}
      </p:spTree></p:cSld></p:sld>`, 'presentationml.slide']),
    ['ppt/slides/_rels/slide1.xml.rels', relationships([
      ['picture', 'image', '../media/chart.png'], ['chart', 'chart', '../charts/chart1.xml'],
    ])],
    ['ppt/slides/_rels/slide2.xml.rels', relationships([['picture', 'image', '../media/hidden.png']])],
    ['ppt/slides/_rels/slide3.xml.rels', relationships([
      ['site', 'hyperlink', 'https://writan.app', true], ['picture', 'image', '../media/icon.svg'],
    ])],
    ['ppt/media/hidden.png', png],
    ['ppt/media/icon.svg', '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24"><rect width="32" height="24" fill="#00cc99"/></svg>'],
    ['ppt/media/chart.png', png],
    ['ppt/charts/chart1.xml', chart('Slide volume chart'), 'drawingml.chart'],
  ])
}

function workbook(chartTitle = 'Workbook volume chart') {
  const textCell = (address, text, style = 0) =>
    `<c r="${address}" s="${style}" t="inlineStr"><is><t>${text}</t></is></c>`
  const edges = ['left', 'right', 'top', 'bottom'].map((edge) =>
    `<${edge} style="thick"><color rgb="FFCC0000"/></${edge}>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Metrics" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
      <fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>
        <fill><patternFill patternType="solid"><fgColor rgb="FF00CC00"/><bgColor indexed="64"/></patternFill></fill></fills>
      <borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border>${edges}<diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="4" fontId="0" fillId="2" borderId="1" xfId="0" applyNumberFormat="1" applyFill="1" applyBorder="1"/></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}" xmlns:r="${relNs}">
      <dimension ref="A1:B2"/><cols><col min="1" max="2" width="24" customWidth="1"/></cols>
      <sheetData><row r="1">${textCell('A1', 'Workbook sentinel', 1)}${textCell('B1', 'Revenue')}</row>
      <row r="2"><c r="A2" s="1"><v>1234.5</v></c></row></sheetData><drawing r:id="drawing"/>
    </worksheet>`, 'spreadsheetml.worksheet'],
    ['xl/worksheets/_rels/sheet1.xml.rels', relationships([['drawing', 'drawing', '../drawings/drawing1.xml']])],
    ['xl/drawings/drawing1.xml', `<xdr:wsDr xmlns:xdr="${drawingNs}/spreadsheetDrawing" xmlns:a="${drawingNs}/main" xmlns:r="${relNs}">
      <xdr:oneCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:ext cx="4572000" cy="2667000"/>${frame('xdr', 'chart', 0, 0, 0, 0)}<xdr:clientData/>
      </xdr:oneCellAnchor></xdr:wsDr>`, 'drawing'],
    ['xl/drawings/_rels/drawing1.xml.rels', relationships([['chart', 'chart', '../charts/chart1.xml']])],
    ['xl/charts/chart1.xml', chart(chartTitle), 'drawingml.chart'],
  ])
}

/** A sheet of 80 short rows, which prints on three landscape pages. */
function tallWorkbook(resized = false) {
  const rows = Array.from({ length: 80 }, (_, i) =>
    `<row r="${i + 1}"${resized && i === 0 ? ' ht="60" customHeight="1"' : ''}><c r="A${i + 1}" t="inlineStr"><is><t>${tallLabel(i + 1)}</t></is></c></row>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Tall" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml']])],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}"><sheetFormatPr defaultRowHeight="15" customHeight="1"/>
      <sheetData>${rows}</sheetData></worksheet>`, 'spreadsheetml.worksheet'],
  ])
}

/**
 * Forty columns, twice what fits across a page at a size that can be read, and a formatted cell far
 * below that shows nothing. With `merged`, the export goes through the whole workbook, not the open one.
 */
function wideWorkbook(merged) {
  const cells = (r) => Array.from({ length: 40 }, (_, i) => {
    const at = `${i < 26 ? '' : 'A'}${String.fromCharCode(65 + (i % 26))}${r}`
    return `<c r="${at}" t="inlineStr"><is><t>${wideLabel(r, i + 1)}</t></is></c>`
  }).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Wide" sheetId="1" r:id="sheet"/><sheet name="Area" sheetId="2" r:id="area"/></sheets>
      <definedNames><definedName name="_xlnm.Print_Area" localSheetId="1">Area!$B$2:$C$3</definedName></definedNames></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['area', 'worksheet', 'worksheets/sheet2.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
      <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
      <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="2" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}"><sheetData><row r="1">${cells(1)}</row><row r="2">${cells(2)}</row>
      <row r="900"><c r="BZ900" s="1"/></row></sheetData>${merged ? '<mergeCells count="1"><mergeCell ref="A3:B3"/></mergeCells>' : ''}</worksheet>`, 'spreadsheetml.worksheet'],
    ['xl/worksheets/sheet2.xml', `<worksheet xmlns="${sheetNs}"><sheetData>${[1, 2, 3, 4].map((r) => `<row r="${r}">${cells(r)}</row>`).join('')}</sheetData></worksheet>`, 'spreadsheetml.worksheet'],
  ])
}
const wideLabel = (row, col) => `r${row}c${String(col).padStart(2, '0')}`
const tallLabel = (n) => `Line ${String(n).padStart(3, '0')}`

const mergedFirst = 'Merged alpha sentinel'
const mergedSecond = 'Merged omega sentinel'
const afterMerged = 'After merged sentinel'
const mergedLower = 'Merged lower sentinel'

function mergedWorkbook() {
  const lines = [mergedFirst, mergedSecond, ...Array.from({ length: 6 }, (_, i) => `Merged filler ${i + 1}`), mergedLower, 'Merged filler last'].join('&#10;')
  const fillerRows = Array.from({ length: 38 }, (_, i) => `<row r="${i + 2}"/>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Merged" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
      <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
      <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="bottom" wrapText="1"/></xf></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}">
      <dimension ref="A1:A41"/><sheetFormatPr defaultRowHeight="15" customHeight="1"/><cols><col min="1" max="1" width="40" customWidth="1"/></cols>
      <sheetData>
        <row r="1"><c r="A1" s="1" t="inlineStr"><is><t xml:space="preserve">${lines}</t></is></c></row>
        ${fillerRows}
        <row r="40"/>
        <row r="41"><c r="A41" t="inlineStr"><is><t>${afterMerged}</t></is></c></row>
      </sheetData>
      <mergeCells count="1"><mergeCell ref="A1:A40"/></mergeCells>
    </worksheet>`, 'spreadsheetml.worksheet'],
  ])
}

const overflowTop = 'Overflow top sentinel'
const overflowBottom = 'Overflow bottom sentinel'
const beforeOverflow = 'Before overflow sentinel'
const afterOverflow = 'After overflow sentinel'

// Ten bottom-aligned lines in A37:A38, two 15pt rows across the break after row 37 (a landscape
// page holds 37 rows). The top lines sit above the merged cell, so its clip hides them on both pages.
function overflowWorkbook() {
  const lines = [overflowTop, ...Array.from({ length: 8 }, (_, i) => `Overflow filler ${i + 1}`), overflowBottom].join('&#10;')
  const fillerRows = Array.from({ length: 35 }, (_, i) => `<row r="${i + 1}"/>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Overflow" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
      <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
      <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="bottom" wrapText="1"/></xf></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}">
      <dimension ref="A1:A39"/><sheetFormatPr defaultRowHeight="15" customHeight="1"/><cols><col min="1" max="1" width="40" customWidth="1"/></cols>
      <sheetData>
        ${fillerRows}
        <row r="36"><c r="A36" t="inlineStr"><is><t>${beforeOverflow}</t></is></c></row>
        <row r="37"><c r="A37" s="1" t="inlineStr"><is><t xml:space="preserve">${lines}</t></is></c></row>
        <row r="38"/>
        <row r="39"><c r="A39" t="inlineStr"><is><t>${afterOverflow}</t></is></c></row>
      </sheetData>
      <mergeCells count="1"><mergeCell ref="A37:A38"/></mergeCells>
    </worksheet>`, 'spreadsheetml.worksheet'],
  ])
}

const beforeUnderline = 'Before underline sentinel'
const afterUnderline = 'After underline sentinel'

// One top-aligned, double-underlined 300pt letter merged across A15:A44. Its glyphs end above the
// page break after row 37, and its second underline crosses it, so page 2 must still draw that line.
function underlineWorkbook() {
  const fillerRows = (from, to) => Array.from({ length: to - from + 1 }, (_, i) => `<row r="${from + i}"/>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Underline" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="2"><font><sz val="11"/><name val="Arial"/></font><font><u val="double"/><sz val="300"/><name val="Arial"/></font></fonts>
      <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
      <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top"/></xf></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}">
      <dimension ref="A1:A46"/><sheetFormatPr defaultRowHeight="15" customHeight="1"/><cols><col min="1" max="1" width="60" customWidth="1"/></cols>
      <sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>${beforeUnderline}</t></is></c></row>
        ${fillerRows(2, 14)}
        <row r="15"><c r="A15" s="1" t="inlineStr"><is><t>U</t></is></c></row>
        ${fillerRows(16, 45)}
        <row r="46"><c r="A46" t="inlineStr"><is><t>${afterUnderline}</t></is></c></row>
      </sheetData>
      <mergeCells count="1"><mergeCell ref="A15:A44"/></mergeCells>
    </worksheet>`, 'spreadsheetml.worksheet'],
  ])
}

const beforeItalic = 'Before italic sentinel'
const afterItalic = 'After italic sentinel'

// One top-aligned, italic 300pt "j" merged across A15:A44, in a column narrower than its indent of
// 4. The run starts right of the cell's clip, but the j's hook swings back left into the cell above
// the page break after row 37, so page 1 must draw it.
function italicWorkbook() {
  const fillerRows = (from, to) => Array.from({ length: to - from + 1 }, (_, i) => `<row r="${from + i}"/>`).join('')
  return packageFile('xl/workbook.xml', [
    ['xl/workbook.xml', `<workbook xmlns="${sheetNs}" xmlns:r="${relNs}"><sheets>
      <sheet name="Italic" sheetId="1" r:id="sheet"/></sheets></workbook>`, 'spreadsheetml.sheet.main'],
    ['xl/_rels/workbook.xml.rels', relationships([['sheet', 'worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles', 'styles.xml']])],
    ['xl/styles.xml', `<styleSheet xmlns="${sheetNs}">
      <fonts count="2"><font><sz val="11"/><name val="Arial"/></font><font><i/><sz val="300"/><name val="Arial"/></font></fonts>
      <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
      <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
      <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
        <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment horizontal="left" indent="4" vertical="top"/></xf></cellXfs>
    </styleSheet>`, 'spreadsheetml.styles'],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${sheetNs}">
      <dimension ref="A1:B46"/><sheetFormatPr defaultRowHeight="15" customHeight="1"/><cols><col min="1" max="1" width="4" customWidth="1"/><col min="2" max="2" width="40" customWidth="1"/></cols>
      <sheetData>
        <row r="1"><c r="B1" t="inlineStr"><is><t>${beforeItalic}</t></is></c></row>
        ${fillerRows(2, 14)}
        <row r="15"><c r="A15" s="1" t="inlineStr"><is><t>j</t></is></c></row>
        ${fillerRows(16, 45)}
        <row r="46"><c r="B46" t="inlineStr"><is><t>${afterItalic}</t></is></c></row>
      </sheetData>
      <mergeCells count="1"><mergeCell ref="A15:A44"/></mergeCells>
    </worksheet>`, 'spreadsheetml.worksheet'],
  ])
}

function wordSvg(svg) {
  return word(
    paragraph('Unsupported SVG sentinel') +
    `<w:p><w:r><w:drawing><wp:inline>
      <wp:extent cx="914400" cy="685800"/><wp:docPr id="9" name="Svg"/>
      <a:graphic><a:graphicData uri="${drawingNs}/picture"><pic:pic>
        <pic:nvPicPr><pic:cNvPr id="9" name="Svg"/><pic:cNvPicPr/></pic:nvPicPr>
        <pic:blipFill><a:blip r:embed="svg"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
        <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="685800"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
      </pic:pic></a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>`,
    '',
    [
      ['word/_rels/document.xml.rels', relationships([['svg', 'image', 'media/picture.svg']])],
      ['word/media/picture.svg', Buffer.from(svg)],
    ],
  )
}

// These files use ordinary indirect objects and direct stream lengths. Advance by byte
// length so compressed data cannot be mistaken for a dictionary, object, or end marker.
function pdfObjects(bytes) {
  const raw = bytes.toString('latin1')
  assert.match(raw, /^%PDF-1\.\d\r?\n/)
  assert.match(raw, /%%EOF\s*$/)
  const objects = new Map()
  const header = /^(\d+)\s+\d+\s+obj\b/gm
  const boundary = /\b(?:stream\r?\n|endobj\b)/g
  for (let match; (match = header.exec(raw)); ) {
    boundary.lastIndex = header.lastIndex
    const end = boundary.exec(raw)
    assert.ok(end, `Unterminated PDF object ${match[1]}`)
    const dict = raw.slice(header.lastIndex, end.index)
    let stream
    if (end[0] !== 'endobj') {
      const length = dict.match(/\/Length\s+(\d+)\b(?!\s+\d+\s+R)/)
      assert.ok(length, `Missing direct stream length on object ${match[1]}`)
      const streamEnd = boundary.lastIndex + Number(length[1])
      stream = bytes.subarray(boundary.lastIndex, streamEnd)
      const terminator = raw.slice(streamEnd, streamEnd + 40).match(/^\s*endstream\s*endobj\b/)
      assert.ok(terminator, `Incorrect stream length on object ${match[1]}`)
      header.lastIndex = streamEnd + terminator[0].length
    } else {
      header.lastIndex = boundary.lastIndex
    }
    objects.set(Number(match[1]), { dict, stream })
  }
  return objects
}

function streamText(object) {
  assert.ok(object?.stream, 'Missing PDF stream')
  if (/\/FlateDecode\b/.test(object.dict)) return inflateSync(object.stream).toString('latin1')
  assert.doesNotMatch(object.dict, /\/Filter\b/, 'Unexpected page content filter')
  return object.stream.toString('latin1')
}

function inspectBinary(bytes, sizes, imageCount, smaskCount = 0, imageBound = 180) {
  const objects = pdfObjects(bytes)
  const entries = [...objects.values()]
  const pages = entries.filter(({ dict }) => /\/Type\s*\/Page\b/.test(dict))
  assert.equal(pages.length, sizes.length, 'Raw PDF page count')
  // PDFium can renumber or reorder the indirect objects when saving the bundle.
  const mediaBoxes = pages.map(({ dict }) => {
    const box = dict.match(/\/MediaBox\s*\[([^\]]+)\]/)
    assert.ok(box, 'Missing page MediaBox')
    const [x1, y1, x2, y2] = box[1].trim().split(/\s+/).map(Number)
    return [x2 - x1, y2 - y1]
  })
  assert.deepEqual(mediaBoxes.sort(), [...sizes].sort(), 'Raw PDF MediaBox dimensions')
  const content = pages.map(({ dict }) => {
    const refs = dict.match(/\/Contents\s*(\[[^\]]+\]|\d+\s+\d+\s+R)/)
    assert.ok(refs, 'Missing page contents')
    const commands = [...refs[1].matchAll(/(\d+)\s+\d+\s+R/g)]
      .map(([, id]) => streamText(objects.get(Number(id)))).join('\n')
    assert.match(commands, /(?:^|\s)BT\s[\s\S]*?\sET(?:\s|$)/, 'Missing selectable vector text operators')
    assert.doesNotMatch(commands, /(?:^|\s)BI(?:\s|$)/, 'Unexpected inline raster image')
    return commands
  }).join('\n')

  const images = entries.filter(({ dict }) => /\/Subtype\s*\/Image\b/.test(dict))
  assert.equal(images.length, imageCount + smaskCount, 'Unexpected raster image XObjects')
  const draws = [...content.matchAll(/\/\S+\s+Do\b/g)]
  assert.equal(draws.length, imageCount, 'Unexpected raster draw count')
  for (const draw of draws) {
    const transform = content.slice(Math.max(0, draw.index - 150), draw.index)
      .match(/(-?[\d.]+) 0 0 (-?[\d.]+) -?[\d.]+ -?[\d.]+ cm\s*$/)
    assert.ok(transform, 'Missing image placement transform')
    assert.ok(Math.abs(Number(transform[1])) <= imageBound && Math.abs(Number(transform[2])) <= imageBound, `Image exceeds fixture bounds: ${transform[1]} x ${transform[2]}`)
  }
  return { entries, images, content }
}

/**
 * A PNG XObject's pixels. An opaque PNG keeps its own compressed rows, each starting with a PNG
 * filter type (/DecodeParms with /Predictor 10 to 15), which are undone here as a PDF reader does.
 */
function pngPixels({ dict, stream }) {
  const raw = inflateSync(stream)
  const parms = dict.match(/\/DecodeParms\s*<<([\s\S]*?)>>/)?.[1]
  if (!parms || !/\/Predictor\s+1[0-5]\b/.test(parms)) return raw
  const bpp = Number(parms.match(/\/Colors\s+(\d+)/)?.[1] ?? 1)
  const row = Number(parms.match(/\/Columns\s+(\d+)/)?.[1] ?? 1) * bpp
  const rows = raw.length / (row + 1)
  assert.ok(Number.isInteger(rows), 'PNG rows should fill the stream')
  const out = Buffer.alloc(rows * row)
  for (let y = 0; y < rows; y++) {
    const filter = raw[y * (row + 1)]
    for (let i = 0; i < row; i++) {
      const at = y * row + i
      const left = i >= bpp ? out[at - bpp] : 0
      const up = y ? out[at - row] : 0
      const corner = i >= bpp && y ? out[at - row - bpp] : 0
      const p = left + up - corner
      const [pa, pb, pc] = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - corner)]
      const paeth = pa <= pb && pa <= pc ? left : pb <= pc ? up : corner
      out[at] = raw[y * (row + 1) + 1 + i] + [0, left, up, (left + up) >> 1, paeth][filter]
    }
  }
  return out
}

function checkTextMasks(images) {
  const ink = images.filter(({ dict }) => /\/SMask\b/.test(dict))
  const masks = images.filter(({ dict }) => /\/DeviceGray\b/.test(dict))
  assert.equal(ink.length, 2)
  assert.equal(masks.length, 2)
  for (const { dict, stream } of ink) {
    assert.match(dict, /\/Width 1\b/)
    assert.match(dict, /\/Height 1\b/)
    assert.equal(stream.length, 3)
  }
  for (const { dict, stream } of masks) {
    assert.match(dict, /\/FlateDecode\b/)
    assert.ok(inflateSync(stream).some((a) => a > 0 && a < 255), 'Missing antialiased glyph edges')
  }
}

function checkPngImage(images) {
  const png = images.find(({ dict }) => /\/FlateDecode\b/.test(dict))
  assert.ok(png, 'Missing losslessly compressed PNG XObject')
  assert.match(png.dict, /\/Width\s+32\b/)
  assert.match(png.dict, /\/Height\s+24\b/)
  const left = Buffer.from([232, 76, 32])
  const right = Buffer.from([60, 120, 216])
  const row = Buffer.concat([...Array(16).fill(left), ...Array(16).fill(right)])
  assert.deepEqual(pngPixels(png), Buffer.concat(Array(24).fill(row)), 'PNG pixels should survive export')
}

async function palette(page, label) {
  const modifier = await page.evaluate(() => navigator.platform.startsWith('Mac') ? 'Meta' : 'Control')
  // An editor that finishes loading can take focus from the palette while it is open (the app
  // does this on main). Check the query is still in the focused palette input before running it.
  for (let attempt = 0; attempt < 3; attempt++) {
    await page.keyboard.press(`${modifier}+k`)
    const input = page.locator('.palette input')
    await input.fill(label)
    const ready = await input.evaluate((el, want) => document.activeElement === el && el.value === want, label).catch(() => false)
    if (ready) {
      await page.keyboard.press('Enter')
      return
    }
    if (await page.locator('.palette').count()) await page.keyboard.press('Escape')
  }
  throw new Error(`The palette lost focus before running "${label}"`)
}

async function openFixture(page, file, base64) {
  const id = await page.evaluate(({ file, base64 }) =>
    window.__workspace.useWorkspace.getState().openUnsaved(Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)), file),
  { file, base64 })
  assert.ok(id, `Could not open fixture ${file}`)
  // Let the editor load and take focus before the palette opens, so it can't take the palette's.
  await page.waitForFunction((tab) => !!window.__workspace.getEditor(tab), id, { timeout: 30000 })
  await page
    .waitForFunction(() => !!document.activeElement?.closest('.view[data-active=true]'), null, { timeout: 3000 })
    .catch(() => {})
}

async function inspectExport(page, { sizes, expected, contiguous = [], imageCount = 0, smaskCount = 0, imageBound, absent = [], annotations = false, zoom = false, searchEverywhere = [] }) {
  const view = page.locator('.view[data-active=true] .pdf-pages [data-page-number="1"]')
  await view.waitFor()
  const result = await page.evaluate(async ({ expected, absent, annotations, zoom, searchEverywhere }) => {
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    const tab = tabs.find((candidate) => candidate.id === activeId)
    if (tab?.kind !== 'pdf' || !tab.bytes?.length) throw new Error('No exported PDF in the active tab')
    const viewerEngine = [...window.__pdfEngines][0]
    if (!viewerEngine) throw new Error('No PDFium test engine')
    // Use the same worker API as the viewer and open the exact bytes inspected on the Node side.
    const engine = await viewerEngine.constructor.create()
    const signal = AbortSignal.timeout(15000)
    const call = (method, ...args) => engine.call(method, args, { signal })
    const { buildPageText, textOf } = (await window.__loadPdfOcrTestApi()).pdfText
    try {
      const { pages } = await call('open', tab.bytes.slice().buffer, '')
      const details = []
      for (const [index, info] of pages.entries()) {
        // The page's lines in reading order, as selecting and copying reads them.
        const model = buildPageText(await call('glyphs', info.key), [], info.width, info.height)
        const runs = model.lines.map((l) => ({ text: textOf(model, l.start, l.end), ids: Array.from(model.ids.slice(l.start, l.end)), codes: Array.from(model.codes.slice(l.start, l.end)), box: l.box }))
        const hits = {}
        const counts = {}
        for (const phrase of [...(expected[index] ?? []), ...searchEverywhere, ...absent]) {
          const matches = await call('search', info.key, phrase, true)
          hits[phrase] = matches.some(({ boxes }) => boxes.some(({ w, h }) => w > 0 && h > 0))
          counts[phrase] = matches.length
        }
        const links = annotations ? (await call('annotations', info.key)).filter((annot) => annot.link) : []
        details.push({ info, runs, hits, counts, links })
      }
      let tile
      if (zoom) {
        const { page = 0, rect = { x: 36, y: 36, w: 440, h: 92 } } = zoom === true ? {} : zoom
        const { width, height, bands } = await call('render', pages[page].key, 4, rect)
        const canvas = new OffscreenCanvas(width, height)
        const ctx = canvas.getContext('2d', { willReadFrequently: true })
        for (const { y, height: rows, image, data } of bands) {
          if (image) {
            ctx.drawImage(image, 0, y)
            image.close()
          } else {
            ctx.putImageData(new ImageData(new Uint8ClampedArray(data), width, rows), 0, y)
          }
        }
        const { data } = ctx.getImageData(0, 0, width, height)
        let ink = 0
        let gold = 0
        let white = 0
        for (let i = 0; i < data.length; i += 4) {
          const r = data[i]
          const g = data[i + 1]
          const b = data[i + 2]
          if (r < 30 && g < 30 && b < 30) ink++
          if (r === 255 && g === 204 && b === 0) gold++
          if (r === 255 && g === 255 && b === 255) white++
        }
        tile = { width, height, ink, gold, white }
      }
      return { details, tile, bytes: Array.from(tab.bytes) }
    } finally {
      engine.destroy()
    }
  }, { expected, absent, annotations, zoom, searchEverywhere })
  const bytes = Buffer.from(result.bytes)
  const binary = inspectBinary(bytes, sizes, imageCount, smaskCount, imageBound)
  assert.deepEqual(result.details.map(({ info }) => [info.width, info.height]), sizes, 'PDFium page dimensions and count')
  for (const [i, { runs, hits }] of result.details.entries()) {
    const missing = {
      search: expected[i].filter((phrase) => !hits[phrase]),
      text: (contiguous[i] ?? []).filter((phrase) => !runs.some(({ text }) => text.includes(phrase))),
    }
    assert.deepEqual(missing, { search: [], text: [] },
      `PDFium search and text on page ${i + 1}. Extracted runs: ${JSON.stringify(runs.map(({ text }) => text))}`)
    for (const phrase of absent) assert.equal(hits[phrase], false, `Found unexpected "${phrase}" on page ${i + 1}`)
  }
  return { ...binary, details: result.details, tile: result.tile, bytes }
}

const basicLabel = 'Selectable vector PDF text'
const wordFirst = 'First page sentinel'
const wordSecond = 'Second page sentinel'
const pageBreak = '<w:p><w:r><w:br w:type="page"/></w:r></w:p>'
const slideLabels = ['Visible slide alpha', 'Visible slide omega']
const sheetLabel = 'Workbook sentinel'
const rtlPhrases = ['שלום עולם', 'مرحبا بالعالم']
const rtl = (text) => `<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>${text}</w:t></w:r></w:p>`

const { browser, page, logs } = await launch()
let failures = 0
try {
  await page.goto(BASE)
  await page.waitForFunction(() => !!window.__workspace)
  const paginated = word(paragraph(wordFirst) + pageBreak + paragraph(wordSecond))
  const deck = slides()
  const book = workbook()
  const cases = [
    {
      name: 'Basic Word', file: 'basic.docx', source: word(paragraph(basicLabel)),
      sizes: [letter], expected: [[basicLabel]],
      check({ bytes, details, entries }) {
        assert.match(bytes.toString('latin1', 0, 10), /^%PDF-1\.7\r?\n/)
        assert.ok(!entries.some(({ dict }) => dict.includes('/DCTDecode')), 'Unexpected JPEG fallback')
        assert.deepEqual(details[0].runs.map(({ text }) => text), [basicLabel])
        for (const { ids, codes, box } of details[0].runs) {
          assert.ok(ids.every((id, i) => id >= 0 || codes[i] === 32), 'Missing selectable character indices')
          assert.ok(box.w > 0 && box.h > 0, 'Missing selectable text rectangle')
        }
      },
    },
    {
      name: 'Word page break', file: 'pages.docx', source: paginated,
      sizes: [letter, letter], expected: [[wordFirst], [wordSecond]],
      check({ details }) {
        assert.deepEqual(details.map(({ runs }) => runs.map(({ text }) => text)), [[wordFirst], [wordSecond]])
      },
    },
    {
      name: 'Word table borders and shading', file: 'table.docx', source: table(),
      sizes: [letter], expected: [['Shaded cell', 'Bordered cell']],
      check({ content }) {
        assert.match(content, /0 0\.8 0 rg\s+[\d.\s]+ re\s+f\b/, 'Missing green vector cell fill')
        assert.match(content, /0\.8 0 0 RG\b/, 'Missing red vector border stroke')
        assert.match(content, /\bm\s+[\d.\s]+ l\s+S\b/, 'Missing stroked border path')
      },
    },
    {
      name: 'Word headers, footers and footnotes', file: 'notes.docx', source: wordFurniture(),
      sizes: [letter], expected: [['Header sentinel', 'Footer sentinel', 'Footnote sentinel']],
      check({ entries }) {
        for (const { dict } of entries.filter(({ dict }) => /\/Type\s*\/ExtGState\b/.test(dict))) {
          for (const [, alpha] of dict.matchAll(/\/(?:ca|CA)\s+([\d.]+)/g)) {
            assert.equal(Number(alpha), 1, 'Header/footer dimming leaked into export')
          }
        }
      },
    },
    {
      name: 'Word pictures, crop and links', file: 'pictures.docx', source: wordPictures(),
      sizes: [letter], expected: [['Writan homepage', 'Script link label', 'Local link label']],
      imageCount: 2, annotations: true,
      check({ entries, images, content, details }) {
        checkPngImage(images)
        const embedded = images.find(({ dict }) => /\/DCTDecode\b/.test(dict))
        assert.ok(embedded, 'Missing JPEG XObject')
        assert.deepEqual(embedded.stream, jpeg, 'JPEG must be embedded byte for byte')
        assert.match(content, /\bre\s+W\s+n\s+[^qQ]+\bcm\s+\/\S+ Do\b/, 'Missing cropped image clip')
        const links = entries.filter(({ dict }) => /\/Subtype\s*\/Link\b/.test(dict))
        assert.ok(links.length > 0, 'Missing raw link annotations')
        assert.ok(links.every(({ dict }) => /\/URI\s*\(https:\/\/writan\.app\)/.test(dict)), 'Unexpected raw link annotation')
        assert.ok(details[0].links.length > 0, 'PDFium did not expose the link')
        assert.ok(details[0].links.every(({ box, link }) => box.w > 0 && box.h > 0 && link.url === 'https://writan.app'),
          'Expected only clickable HTTPS link annotations')
      },
    },
    {
      name: 'Hebrew, Arabic and mixed direction', file: 'bidi.docx',
      source: word(rtlPhrases.map(rtl).join('') + paragraph('Hello שלום 2026') + rtl('Hello שלום 2026')),
      sizes: [letter], expected: [[...rtlPhrases, 'Hello שלום 2026', 'Hello', '2026']],
      contiguous: [rtlPhrases],
      check({ entries, details }) {
        const texts = details[0].runs.map(({ text }) => text)
        // PDFium's text turns the English words round in the right-to-left paragraph; the
        // selection's reading order and search have them as written in both paragraphs.
        assert.deepEqual(texts, [...rtlPhrases, 'Hello שלום 2026', 'Hello שלום 2026'])
        assert.equal(details[0].counts['Hello שלום 2026'], 2, 'Both paragraphs found')
        assert.ok(entries.some(({ dict }) => /\/ToUnicode\b/.test(dict)), 'Missing Unicode mapping')
      },
    },
    {
      name: 'Word OMML and LaTeX equations', file: 'equations.docx', source: mathWord(),
      sizes: [letter], expected: [['Native equation', 'LaTeX equation']],
      check({ content, details }) {
        // Both equations are built-up math drawn as the math font's outlines, as on screen: Word's
        // in the text colour, with its fraction bar, and the tagged one in its own magenta.
        assert.ok(!details[0].runs.some(({ text }) => text.includes('317/23')), 'Native fraction left as linear text')
        assert.match(content, /0 0 0 rg[^qQ]*\bc\s[^qQ]*\bf\b/, 'Missing native equation outlines')
        assert.match(content, /0\.8 0 0\.8 rg[^qQ]*\bc\s[^qQ]*\bf\b/, 'Missing LaTeX glyph outlines')
      },
    },
    {
      name: 'PowerPoint vectors, chart, image and hidden slide', file: 'deck.pptx', source: deck,
      sizes: [wideSlide, wideSlide], expected: [[slideLabels[0], 'Slide volume chart', 'Harbor', 'Summit'], [slideLabels[1]]],
      absent: ['Hidden slide sentinel'], imageCount: 1, zoom: true,
      check({ content, images, tile }) {
        assert.match(content, /1 0\.8 0 rg[\s\S]*?\bc\s/, 'Missing cubic ellipse path')
        assert.match(content, /0 0 0\.8 rg\s+[\d.\s]+ re\s+f\b/, 'Missing vector slide chart bars')
        checkPngImage(images)
        assert.deepEqual([tile.width, tile.height], [1760, 368], 'Expected a 4x render crop')
        assert.ok(tile.ink > 500 && tile.gold > 10000 && tile.white > 10000, `Missing text, ellipse fill, or background at 4x: ${JSON.stringify(tile)}`)
      },
    },
    {
      name: 'Edited PowerPoint matches saved bytes while text is selected',
      sizes: [wideSlide, wideSlide], expected: [['東京', 'Slide volume chart', 'Harbor', 'Summit'], [slideLabels[1]]],
      absent: ['Hidden slide sentinel', 'Later edit'], imageCount: 2, smaskCount: 1,
      async export() {
        await openFixture(page, 'editing.pptx', await deck)
        await page.evaluate(async () => {
          const { convert, exporter } = await window.__loadPdfOcrTestApi()
          const ws = window.__workspace.useWorkspace.getState()
          const tab = ws.tabs.find((t) => t.id === ws.activeId)
          const editor = window.__workspace.getEditor(tab.id)
          const engine = window.__slides
          engine.run({ cmd: 'beginEdit', id: 2, x: null, y: null })
          engine.run({ cmd: 'insertText', text: '東京' })
          engine.run({ cmd: 'selectAllText' })
          const selected = engine.doc.state()
          if ((await editor.slidesPdfSnapshot()).media.size !== 2) throw Error('Expected only the visible PNG and SVG')
          const saved = await editor.getBytes()
          const getBytes = editor.getBytes
          editor.getBytes = () => { throw Error('Live export saved the presentation') }
          try {
            const pending = convert.tabToPdf(tab, 'Quarterly review')
            if (!engine.state.editing || engine.doc.state() !== selected) throw Error('Export changed the text selection')
            engine.run({ cmd: 'insertText', text: 'Later edit' })
            const live = await pending
            const reopened = await exporter.exportSlidesToPdf(saved, 'Quarterly review')
            if (live.length !== reopened.length || live.some((byte, i) => byte !== reopened[i])) {
              throw Error(`Live and reopened PDFs differ (${live.length} and ${reopened.length} bytes)`)
            }
            engine.run({ cmd: 'toggleHidden', indexes: [0, 2] })
            const error = await convert.tabToPdf(tab).then(() => null, (e) => e.message)
            if (error !== 'This presentation has no visible slides.') throw Error('Expected all slides to be hidden')
            ws.openUnsaved(live, 'editing.pdf')
          } finally {
            editor.getBytes = getBytes
            editor.markSaved()
          }
        })
      },
      check({ bytes, images, content }) {
        checkPngImage(images.filter(({ dict }) => dict.includes('/DeviceRGB')))
        assert.match(content, /\b3 Tr\b/, 'Missing searchable text under the CJK mask')
        assert.match(content, /0 0\.8 0\.6 rg/, 'Missing vector SVG on the last slide')
        assert.match(bytes.toString('latin1'), /\/Title\s*\(Quarterly review\)/)
        assert.match(bytes.toString('latin1'), /\/Creator\s*\(Writan\)/)
      },
    },
    {
      name: 'Excel styled cells and vector chart', file: 'book.xlsx', source: book,
      sizes: [landscape], expected: [[sheetLabel, '1,234.50', 'Workbook volume chart', 'Harbor', 'Summit']],
      check({ content }) {
        assert.match(content, /0 0\.8 0 rg\s+[\d.\s]+ re\s+f\b/, 'Missing cell fill')
        assert.match(content, /0\.8 0 0 (?:rg|RG)\b/, 'Missing colored cell border')
        // Square, as Excel draws them: a color, then a shape and its fill.
        const bars = content.match(/0 0 0\.8 rg\s+(?:(?!\brg\b)[\s\S])*?\b(?:re|l|c)\s(?:(?!\brg\b)[\s\S])*?\bf\b/g) ?? []
        assert.equal(bars.length, 2, 'Expected two vector chart bars')
      },
    },
    {
      name: 'Word CJK hybrid text renders crisp glyphs cleanly', file: 'cjk.docx',
      source: word(`<w:p><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>東京 売上 𠮷</w:t></w:r></w:p>` + paragraph('안녕하세요')),
      // PDFium leaves 𠮷 (beyond U+FFFF) out of its text; it comes back from /ActualText.
      sizes: [letter], expected: [['東京 売上', '안녕하세요', '𠮷']], contiguous: [['東京 売上', '안녕하세요', '𠮷']],
      imageCount: 2, smaskCount: 2, zoom: true,
      check({ content, images, tile }) {
        checkTextMasks(images)
        assert.match(content, /\b3 Tr\b/, 'Expected invisible searchable text layer alongside CJK masks')
        assert.match(content, /\/ActualText\s*<FEFFD842DFB7>/i, 'Expected UTF-16BE /ActualText for supplementary CJK U+20BB7')
        assert.match(content, /\bm\s+[\d.\s]+ l\s+S\b/, 'Expected vector underline stroke on underlined CJK run')
        assert.ok(tile.ink > 100, `Expected visible dark CJK ink pixels at 4x: ${JSON.stringify(tile)}`)
      },
    },
    {
      name: 'Word SVG with hyphenated namespace element triggers raster fallback', file: 'svg-ext.docx',
      source: word(
        paragraph('Hyphenated SVG namespace sentinel') +
        `<w:p><w:r><w:drawing><wp:inline>
          <wp:extent cx="914400" cy="685800"/><wp:docPr id="9" name="ExtSvg"/>
          <a:graphic><a:graphicData uri="${drawingNs}/picture"><pic:pic>
            <pic:nvPicPr><pic:cNvPr id="9" name="ExtSvg"/><pic:cNvPicPr/></pic:nvPicPr>
            <pic:blipFill><a:blip r:embed="svgext"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
            <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="685800"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
          </pic:pic></a:graphicData></a:graphic>
        </wp:inline></w:drawing></w:r></w:p>`,
        '',
        [
          ['word/_rels/document.xml.rels', relationships([['svgext', 'image', 'media/ext.svg']])],
          ['word/media/ext.svg', Buffer.from(
            `<svg xmlns="http://www.w3.org/2000/svg" xmlns:svg-ext="http://www.w3.org/2000/svg" width="32" height="24" viewBox="0 0 32 24">` +
            `<svg-ext:image href="data:image/png;base64,${png.toString('base64')}" width="32" height="24"/></svg>`,
          )],
        ],
      ),
      sizes: [letter], expected: [['Hyphenated SVG namespace sentinel']], imageCount: 1,
      check({ images }) {
        const raster = images.find(({ dict }) => /\/FlateDecode\b/.test(dict))
        assert.ok(raster, 'Expected <svg-ext:image> to trigger raster PNG fallback instead of being dropped')
        assert.match(raster.dict, /\/Width\s+128\b/)
        assert.match(raster.dict, /\/Height\s+96\b/)
      },
    },
    {
      name: 'Excel rows split across pages are searchable on one page each', file: 'tall.xlsx', source: tallWorkbook(),
      sizes: [landscape, landscape, landscape], expected: [[tallLabel(1)], [], [tallLabel(80)]],
      check({ details }) {
        const pages = details.map(({ runs }) => runs.map(({ text }) => text).join('\n'))
        for (let n = 1; n <= 80; n++) {
          const found = pages.flatMap((text, page) => text.includes(tallLabel(n)) ? [page + 1] : [])
          assert.equal(found.length, 1, `${tallLabel(n)} is on pages ${JSON.stringify(found)}`)
        }
      },
    },
    {
      name: 'Excel resized rows keep their page breaks on live export', file: 'resized.xlsx', source: tallWorkbook(true),
      sizes: [landscape, landscape, landscape], expected: [[tallLabel(1), tallLabel(34)], [tallLabel(35), tallLabel(71)], [tallLabel(72), tallLabel(80)]],
      check({ content }) {
        assert.equal(content.match(/^S$/gm)?.length, 3, 'Expected one grid stroke per page')
      },
    },
    ...[false, true].map((merged) => ({
      name: `Excel wide sheet goes on over more pages, and a print area alone is printed${merged ? ', with a merged cell' : ''}`,
      file: `wide-${merged}.xlsx`, source: wideWorkbook(merged),
      sizes: [landscape, landscape, landscape], expected: [[wideLabel(1, 1), wideLabel(2, 1)], [wideLabel(1, 40), wideLabel(2, 40)], [wideLabel(2, 2), wideLabel(3, 3)]],
      absent: [wideLabel(4, 1)],
      check({ details }) {
        const pages = details.map(({ runs }) => runs.map(({ text }) => text).join('\n'))
        const count = (page) => pages[page].match(/r\dc\d\d/g).length
        assert.equal(count(0) + count(1), 80, 'Every cell of the wide sheet is on one page')
        assert.equal(count(2), 4, 'Only the print area is printed')
      },
    })),
    {
      name: 'Excel merged cell text is searchable once across pages', file: 'merged.xlsx', source: mergedWorkbook(),
      sizes: [landscape, landscape], expected: [[mergedFirst, mergedSecond], [mergedLower, afterMerged]], searchEverywhere: [mergedFirst, mergedSecond, mergedLower],
      check({ details }) {
        assert.equal(details[1].hits[mergedFirst], false, 'Merged first line searched on the clipped continuation page')
        assert.equal(details[1].hits[mergedSecond], false, 'Merged second line searched on the clipped continuation page')
        assert.equal(details[0].hits[mergedLower], false, 'Merged lower line searched on the preceding page')
      },
    },
    {
      name: 'Excel merged cell text above its clip is not searchable on either page', file: 'overflow.xlsx', source: overflowWorkbook(),
      sizes: [landscape, landscape], expected: [[beforeOverflow], [afterOverflow, overflowBottom]], absent: [overflowTop],
      check({ details }) {
        for (const [i, { runs }] of details.entries()) {
          const text = runs.map(({ text }) => text).join('\n')
          assert.ok(!text.includes(overflowTop), `The clipped top line is in page ${i + 1}'s text`)
        }
      },
    },
    {
      name: 'Excel underline below a merged cell\'s glyphs still paints across a page break', file: 'underline.xlsx', source: underlineWorkbook(),
      sizes: [landscape, landscape], expected: [[beforeUnderline, 'U'], [afterUnderline]],
      // The top of page 2's content, where the second underline continues from page 1.
      zoom: { page: 1, rect: { x: 28, y: 28, w: 300, h: 12 } },
      check({ tile }) {
        assert.ok(tile.ink > 1000, `Expected the double underline's second line at the top of page 2: ${JSON.stringify(tile)}`)
      },
    },
    {
      name: 'Excel italic overhang left of its run still paints in a merged cell across a page break', file: 'italic.xlsx', source: italicWorkbook(),
      sizes: [landscape, landscape], expected: [[beforeItalic], [afterItalic]],
      // Column A from row 15 to the break, on page 1: only the j can paint there.
      zoom: { page: 0, rect: { x: 28, y: 236, w: 26, h: 344 } },
      check({ tile }) {
        assert.ok(tile.ink > 200, `Expected the italic j's hook in column A on page 1: ${JSON.stringify(tile)}`)
      },
    },
    {
      name: 'Excel chart with CJK labels is drawn by the browser', file: 'cjk-chart.xlsx', source: workbook('売上 chart'),
      sizes: [landscape], expected: [[sheetLabel]], imageCount: 1, imageBound: 500,
      check({ content, images }) {
        assert.ok(images.every(({ dict }) => /\/FlateDecode\b/.test(dict)), 'Expected a lossless PNG chart')
        assert.doesNotMatch(content, /0 0 0\.8 rg\s+[\s\S]*?\bc\s[\s\S]*?\bf\b/, 'Chart bars should not also be vectors')
      },
    },
    {
      name: 'Word text the bundled fonts lack is drawn by the browser', file: 'scripts.docx',
      source: word('<w:p><w:r><w:rPr><w:color w:val="FFCC00"/></w:rPr><w:t>สวัสดี</w:t></w:r></w:p>' + paragraph('Hindi नमस्ते')),
      sizes: [letter], expected: [['สวัสดี', 'नमस्ते']], imageCount: 2, smaskCount: 2, zoom: true,
      check({ content, images, tile }) {
        checkTextMasks(images)
        assert.ok(tile.gold > 100 && tile.gold < 20000, `Expected gold Thai glyphs at 4x: ${JSON.stringify(tile)}`)
        assert.match(content, /\b3 Tr\b/, 'Expected invisible searchable text under the overlays')
      },
    },
    {
      name: 'Word SVG with a DOCTYPE and a polygon is rasterized', file: 'svg-doctype.docx',
      source: wordSvg('<?xml version="1.0"?><!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">' +
        '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24"><polygon points="0,0 32,0 16,24" fill="#0000cc"/></svg>'),
      sizes: [letter], expected: [['Unsupported SVG sentinel']], imageCount: 1, smaskCount: 1,
      check({ images }) {
        const raster = images.find(({ dict }) => /\/Width\s+128\b/.test(dict))
        assert.ok(raster, 'Expected the polygon SVG as a 4x PNG')
      },
    },
    {
      name: 'Bundle Word, PowerPoint and Excel',
      sizes: [letter, letter, wideSlide, wideSlide, landscape],
      expected: [[wordFirst], [wordSecond], [slideLabels[0]], [slideLabels[1]], [sheetLabel]],
      imageCount: 1,
      async export() {
        await openFixture(page, 'pages.docx', await paginated)
        await openFixture(page, 'deck.pptx', await deck)
        await openFixture(page, 'book.xlsx', await book)
        await palette(page, 'Bundle open files')
        const dialog = page.getByRole('dialog', { name: 'Bundle open files into one PDF' })
        await dialog.getByRole('button', { name: 'Merge 3 into PDF', exact: true }).click()
      },
      check({ images }) {
        checkPngImage(images)
      },
    },
  ]

  // Some Linux runners only have monochrome fonts. Exercise color glyphs where available.
  const colorEmoji = await page.evaluate(() => {
    const ctx = new OffscreenCanvas(80, 80).getContext('2d')
    ctx.font = '48px sans-serif'
    ctx.fillText('😀', 0, 54)
    const pixels = ctx.getImageData(0, 0, 80, 80).data
    return pixels.some((r, i) => i % 4 === 0 && r > pixels[i + 2] + 64)
  })
  if (colorEmoji) {
    cases.push({
      name: 'Word color emoji keep their original colors', file: 'emoji.docx', source: word(paragraph('😀')),
      sizes: [letter], expected: [['😀']], imageCount: 1, smaskCount: 1,
      check({ images }) {
        const rgb = images.find(({ dict }) => dict.includes('/DeviceRGB'))
        const pixels = pngPixels(rgb)
        assert.ok(pixels.some((r, i) => i % 3 === 0 && r > pixels[i + 2] + 64), 'The color emoji lost its yellow fill')
      },
    })
  }

  for (const scenario of cases) {
    try {
      if (scenario.export) {
        await scenario.export()
      } else {
        await openFixture(page, scenario.file, await scenario.source)
        await page.evaluate((path) => (window.__fake.savePath = path), `/exports/${scenario.file}.pdf`)
        await palette(page, 'Export as PDF')
      }
      const result = await inspectExport(page, scenario)
      scenario.check(result)
      console.log(`PASS ${scenario.name}`)
    } catch (error) {
      failures++
      const dialog = await page.locator('.convert-error, [role="alertdialog"]').allTextContents()
      console.error(`FAIL ${scenario.name}`, error, ...dialog)
      await page.keyboard.press('Escape')
    } finally {
      await page.evaluate(async () => {
        const { tabs, closeTab } = window.__workspace.useWorkspace.getState()
        for (const tab of [...tabs].reverse()) await closeTab(tab.id)
      })
    }
  }
  try {
    // A photo converts to a plain PDF without OCR: no language packs, no text layer, and an opaque WebP stays JPEG-sized.
    const photo = await page.evaluate(async () => {
      const canvas = new OffscreenCanvas(64, 48)
      const ctx = canvas.getContext('2d')
      ctx.fillStyle = '#336699'
      ctx.fillRect(0, 0, 64, 48)
      const webp = new Uint8Array(await (await canvas.convertToBlob({ type: 'image/webp', quality: 0.9 })).arrayBuffer())
      const { convert } = await window.__loadPdfOcrTestApi()
      const ws = window.__workspace.useWorkspace.getState()
      ws.openUnsaved(webp, 'photo.webp')
      const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.title === 'photo')
      const hint = convert.targetsForKind('image').find((t) => t.format === 'pdf')?.hint
      const { bytes } = await convert.convertTab(tab, 'pdf', { onProgress: (message) => { throw new Error(`Unexpected OCR: ${message}`) } })
      await ws.closeTab(tab.id)
      return { kind: tab.kind, hint, pdf: new TextDecoder('latin1').decode(bytes) }
    })
    assert.equal(photo.kind, 'image')
    assert.doesNotMatch(photo.hint, /OCR|recogni|searchable/i, 'Image to PDF should not promise OCR')
    assert.match(photo.pdf, /\/DCTDecode\b/, 'Expected the opaque WebP photo as JPEG')
    assert.doesNotMatch(photo.pdf, /\/Type\s*\/Font\b/, 'Expected no OCR text layer')
    console.log('PASS Image to PDF is a plain JPEG page')
  } catch (error) {
    failures++
    console.error('FAIL Image to PDF is a plain JPEG page', error)
  }
  assert.ok(!logs.some((line) => line.startsWith('[pageerror]')), logs.join('\n'))
  console.log(`Vector PDF export: ${cases.length + 1 - failures} passed, ${failures} failed`)
  process.exitCode = failures ? 1 : 0
} finally {
  await browser.close()
}
