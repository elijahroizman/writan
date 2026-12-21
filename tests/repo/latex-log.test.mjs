// The LaTeX plugin's log reader: which file and line each error and warning is given. The logs are
// cut from TeX Live 2026's.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseLog, wantedFiles } from '../../plugins/latex/log.ts'

const FILE = '/cache/tex/tab/main.tex'

test('an error or warning in an included file keeps its file and line', () => {
  const log = String.raw`**/cache/tex/tab/main.tex
(/cache/tex/tab/main.tex
LaTeX2e <2026-11-01>
(/usr/share/texlive/article.cls
Document Class: article 2026/01/01 v1.4n Standard LaTeX document class
(/usr/share/texlive/size11.clo
File: size11.clo 2026/01/01 (size option)
)
\c@part=\count275
)
(./chapters/my intro (old).tex
Overfull \hbox (12.3pt too wide) in paragraph at lines 3--4
[]\T1/lmr/m/n/10.95 An open bracket ( in the text
 []

LaTeX Warning: Reference 'eq:a' on page 1 undefined on input line 9.

) (./chapters/methods.tex [1

{/usr/share/texlive/pdftex.map}] [2]
./chapters/methods.tex:4: Undefined control sequence.
l.4 \sectoin
            {One) of (them (}
The control sequence at the end of the top line
of your error message was never \def'ed.

LaTeX Warning: Citation 'nobody' on page 2 undefined on input line 5.

)
LaTeX Warning: Reference 'fig:b' on page 3 undefined on input line 28.

(/cache/tex/tab/main.aux)
LaTeX Warning: There were undefined references.

 )`
  assert.deepEqual(parseLog(log, FILE), [
    { severity: 'error', message: 'Undefined control sequence: \\sectoin', line: 4, file: './chapters/methods.tex' },
    { severity: 'warning', message: "Reference 'eq:a' on page 1 undefined", line: 9, file: './chapters/my intro (old).tex' },
    { severity: 'warning', message: "Citation 'nobody' on page 2 undefined", line: 5, file: './chapters/methods.tex' },
    { severity: 'warning', message: "Reference 'fig:b' on page 3 undefined", line: 28 },
    { severity: 'warning', message: 'There were undefined references.', line: undefined },
  ])
})

test("the document's own errors have no file", () => {
  assert.deepEqual(parseLog(`(${FILE}\n${FILE}:4: Undefined control sequence.\nl.4 \\foo\n`, FILE), [
    { severity: 'error', message: 'Undefined control sequence: \\foo', line: 4 },
  ])
})

test('a missing package points at the line that asks for it', () => {
  const source = '\\documentclass{article}\n% siunitx\n\\usepackage{amsmath,\n  siunitx}\n\\siunitx{a}\n\\usepackage{siunitx-extra}\n\\begin{document}\n'
  const log = `(${FILE}\n! LaTeX Error: File \`siunitx.sty' not found.\n\nType X to quit or <RETURN> to proceed,\n\nEnter file name: \n${FILE}:6: Emergency stop.\n<read *> \n         \nl.6 \\usepackage\n               {siunitx-extra}^^M\n`
  assert.deepEqual(parseLog(log, FILE, source), [{ severity: 'error', message: "LaTeX Error: File `siunitx.sty' not found.", line: 4 }])
})

test('a missing package asks for every package the document uses, since TeX stops at the first', () => {
  const source = '\\documentclass{article}\n\\usepackage[a,\n b]{siunitx} % \\usepackage{gone}\n\\usepackage{amsmath, cleveref}\n'
  assert.deepEqual(wantedFiles([{ severity: 'error', message: "LaTeX Error: File `siunitx.sty' not found." }], source), ['siunitx.sty', 'amsmath.sty', 'cleveref.sty'])
  assert.deepEqual(wantedFiles([{ severity: 'error', message: "Your TeX doesn't have biber, which makes this document's bibliography." }], source), ['biber'])
  assert.deepEqual(wantedFiles([{ severity: 'error', message: "Package pdftex.def Error: File `plot.png' not found" }], source), [])
})

test('an error in the bibliography is in the .bib file', () => {
  const log = `(${FILE})\nPackage biblatex Warning: Please (re)run Biber on the file:\n(biblatex)                main\n\nrefs.bib:5: syntax error: found "x"\n`
  assert.deepEqual(parseLog(log, FILE), [{ severity: 'error', message: 'syntax error: found "x"', line: 5, file: 'refs.bib' }])
})
