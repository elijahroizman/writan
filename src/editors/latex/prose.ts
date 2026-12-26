// Which parts of LaTeX source are prose, for spelling: the text with commands, comments, math,
// and arguments that name things (labels, files, packages, colors, lengths) turned into spaces.

/** Commands whose bracketed arguments, and this many braced ones, aren't prose. */
const ARGS: Record<string, number> = {
  label: 1, ref: 1, eqref: 1, pageref: 1, autoref: 1, nameref: 1, cref: 1, Cref: 1, vref: 1,
  cite: 1, citep: 1, citet: 1, citealp: 1, citeauthor: 1, citeyear: 1, parencite: 1, textcite: 1, autocite: 1, footcite: 1, nocite: 1, bibitem: 1,
  documentclass: 1, usepackage: 1, RequirePackage: 1, input: 1, include: 1, includeonly: 1, includegraphics: 1, includepdf: 1, graphicspath: 1,
  bibliography: 1, bibliographystyle: 1, addbibresource: 1, url: 1, href: 1, hyperref: 0, hypersetup: 1,
  color: 1, textcolor: 1, colorbox: 1, fcolorbox: 2, pagecolor: 1, definecolor: 3,
  hspace: 1, vspace: 1, setlength: 2, addtolength: 2, newlength: 1, settowidth: 2, setcounter: 2, addtocounter: 2, stepcounter: 1, refstepcounter: 1, newcounter: 1,
  newcommand: 1, renewcommand: 1, providecommand: 1, newenvironment: 1, renewenvironment: 1, newtheorem: 1, theoremstyle: 1, DeclareMathOperator: 2,
  pagestyle: 1, thispagestyle: 1, pagenumbering: 1, geometry: 1, captionsetup: 1, lstset: 1, setstretch: 1, fontsize: 2,
  setmainfont: 1, setsansfont: 1, setmonofont: 1, selectlanguage: 1, foreignlanguage: 1, usetikzlibrary: 1, tikzset: 1,
  multicolumn: 2, multirow: 2, rule: 2, raisebox: 1, resizebox: 2, scalebox: 1, rotatebox: 1, parbox: 1,
  lstinputlisting: 1, inputminted: 2, mintinline: 2,
}

/** Environments whose content isn't prose: math, code and drawings. */
const SKIP_ENVS = new Set([
  'equation', 'equation*', 'align', 'align*', 'alignat', 'alignat*', 'flalign', 'flalign*', 'gather', 'gather*', 'multline', 'multline*',
  'eqnarray', 'eqnarray*', 'displaymath', 'math', 'verbatim', 'verbatim*', 'Verbatim', 'lstlisting', 'minted', 'comment', 'alltt',
  'tikzpicture', 'pgfpicture', 'filecontents', 'filecontents*',
])

/** Of those, the ones whose content TeX reads as it's written, where `%` starts no comment. */
const VERBATIM_ENVS = new Set(['verbatim', 'verbatim*', 'Verbatim', 'lstlisting', 'minted', 'comment', 'alltt', 'filecontents', 'filecontents*'])

/** Commands whose argument is an address, where `%` is part of it. */
const ADDRESS = new Set(['url', 'href'])

/** Environments with braced arguments after their name that aren't prose (a table's columns). */
const ENV_ARGS: Record<string, number> = { tabular: 1, 'tabular*': 2, tabularx: 2, tabulary: 2, array: 1, longtable: 1, minipage: 1, multicols: 1, wrapfigure: 2, thebibliography: 1 }

const COMMAND = /[A-Za-z@]+\*?/y

/**
 * `text` from `from` on, with everything that isn't prose turned into spaces so offsets still
 * match. It reads from the start, since math or a code environment can begin before `from`.
 */
export function latexProse(text: string, from = 0): string {
  const n = text.length
  const masks: [number, number][] = []
  const mask = (a: number, b: number) => {
    if (b > from && b > a) masks.push([Math.max(a, from), Math.min(b, n)])
  }
  /** After spaces and at most one line break, as TeX reads between a command and its arguments. */
  const skipSpace = (j: number) => {
    let line = false
    while (j < n) {
      const c = text[j]
      if (c === ' ' || c === '\t' || c === '\r') j++
      else if (c === '\n' && !line) {
        line = true
        j++
      } else break
    }
    return j
  }
  /** The end of the comment starting at `j`, at its line break. */
  const comment = (j: number) => {
    const line = text.indexOf('\n', j)
    return line < 0 ? n : line
  }
  /** After spaces, line breaks and comments, as between a command and its arguments. */
  const skipGap = (j: number) => {
    let s = skipSpace(j)
    while (text[s] === '%') s = skipSpace(comment(s))
    return s
  }
  /** The end of the group opening at `j`, past its closing bracket. `%` is literal in an address. */
  const group = (j: number, open: string, close: string, comments = true) => {
    let depth = 0
    for (let k = j; k < n; k++) {
      const c = text[k]
      if (c === '\\') k++
      else if (c === '%' && comments) k = comment(k)
      else if (c === open) depth++
      else if (c === close && --depth === 0) return k + 1
    }
    return n
  }
  /** Past any bracketed arguments and the first `braces` braced ones, and comments between them. */
  const args = (j: number, braces: number, comments = true) => {
    for (;;) {
      const s = skipGap(j)
      if (text[s] === '[') j = group(s, '[', ']')
      else if (braces > 0 && text[s] === '{') {
        j = group(s, '{', '}', comments)
        braces--
      } else return j
    }
  }
  /** Past the math that ends with `close`. */
  const mathEnd = (j: number, close: string) => {
    for (let k = j; k < n; k++) {
      if (text.startsWith(close, k)) return k + close.length
      if (text[k] === '\\') k++
      else if (text[k] === '%') k = comment(k)
    }
    return n
  }

  let i = 0
  while (i < n) {
    const c = text[i]
    if (c === '%') {
      const end = comment(i)
      mask(i, end)
      i = end
    } else if (c === '$') {
      const display = text[i + 1] === '$'
      const end = mathEnd(i + (display ? 2 : 1), display ? '$$' : '$')
      mask(i, end)
      i = end
    } else if (c === '\\') {
      COMMAND.lastIndex = i + 1
      const m = COMMAND.exec(text)
      let end: number
      if (!m) {
        // \( and \[ open math; any other backslash and the character after it are a symbol.
        const next = text[i + 1]
        end = next === '(' ? mathEnd(i + 2, '\\)') : next === '[' ? mathEnd(i + 2, '\\]') : i + 2
      } else {
        const name = m[0].replace(/\*$/, '')
        end = i + 1 + m[0].length
        if ((name === 'verb' || name === 'lstinline') && end < n && !/[[{\s]/.test(text[end])) {
          // \verb|code|: up to the same character again.
          const close = text.indexOf(text[end], end + 1)
          end = close < 0 ? n : close + 1
        } else if (name === 'begin' || name === 'end') {
          const s = skipGap(end)
          if (text[s] === '{') {
            end = group(s, '{', '}')
            const env = text.slice(s + 1, end - 1).trim()
            if (name === 'begin' && VERBATIM_ENVS.has(env)) {
              const close = text.indexOf(`\\end{${env}}`, end)
              end = close < 0 ? n : close + env.length + 6
            } else if (name === 'begin' && SKIP_ENVS.has(env)) {
              // Math: up to its \end, where comments are still comments.
              end = mathEnd(end, `\\end{${env}}`)
            } else if (name === 'begin') {
              end = args(end, Object.hasOwn(ENV_ARGS, env) ? ENV_ARGS[env] : 0)
            }
          }
        } else if (Object.hasOwn(ARGS, name)) {
          end = args(end, ARGS[name], !ADDRESS.has(name))
        }
      }
      mask(i, end)
      i = end
    } else {
      i++
    }
  }

  let out = ''
  let at = from
  for (const [a, b] of masks) {
    out += text.slice(at, a) + ' '.repeat(b - a)
    at = b
  }
  return out + text.slice(at)
}
