// Errors and warnings from a TeX log. TeX runs with -file-line-error, so an error in a file
// reads `path:line: message`; warnings say only `on input line N`, so the file they're in comes
// from the log's own record of files opening and closing, `(./chapters/intro.tex … )`. The Rust
// side sets max_print_line so a message isn't wrapped over several lines (TeX Live honours it;
// MiKTeX may still wrap long ones, which only shortens the message).

export interface Problem {
  severity: 'error' | 'warning'
  message: string
  /** 1-based line in `file`, or in the document itself without one. */
  line?: number
  /** Another file (an \input chapter, a package) the problem is in, as TeX wrote its path. */
  file?: string
}

const FILE_LINE = /^(.+?\.(?:tex|sty|cls|bib|ltx|dtx|def|cfg|clo|fd)):(\d+): (.*)$/
const INPUT_LINE = /on input line (\d+)\.?/
/** What TeX says after the error that matters. */
const NOISE = /^\s*(?:Emergency stop|==> Fatal error|Job aborted)/
const WARNING = /^(?:LaTeX|Package [\w-]+|Class [\w-]+|pdfTeX) warning: (.*)$/i
/** Lines that quote the document, whose brackets don't say anything about files. */
const QUOTES_TEXT = /^(?:Overfull|Underfull) \\[hv]box/
/** `(./my chapter.tex`, `("C:\a b\c.tex"` or `(chapters\c.tex`: a path with spaces starts like a path. */
const OPENS_FILE = /\((?:"([^"]+\.\w{1,5})"|((?:\.{1,2}[\\/]|[\\/]|[A-Za-z]:[\\/])(?:[^()<>"{}[\]]|\([^()<>"{}[\]]*\))*?\.\w{1,5}|[^\s()<>"{}[\]]+\.\w{1,5})(?=$|[\s()[\]{}<>]))/y

/**
 * `file` is the path TeX compiled (TexResult.file): errors in it are the document's own. `source`
 * is what was compiled, to find the line that asks for a file TeX doesn't have.
 */
export function parseLog(log: string, file: string, source = ''): Problem[] {
  const problems: Problem[] = []
  const seen = new Set<string>()
  const add = (problem: Problem) => {
    if (NOISE.test(problem.message)) return
    // Writan runs Biber itself, and says so when it can't.
    if (/^Please \(re\)run Biber/.test(problem.message)) return
    if (!problem.file) problem.line = askingLine(problem, source)
    const key = `${problem.severity}:${problem.line}:${problem.file}:${problem.message}`
    if (seen.has(key)) return
    seen.add(key)
    problems.push(problem)
  }
  /** Where a line number belongs: the document's own file is left out. */
  const at = (path: string | null | undefined, line: number | undefined) => (path && !samePath(path, file) ? { line, file: path } : { line })
  /** The files TeX has open, innermost last; null for a bracket that isn't a file's. */
  const open: (string | null)[] = []
  const current = () => open.findLast((path) => path !== null)
  const lines = log.split(/\r?\n/)
  /** Lines up to this one quote the document. */
  let quoted = -1
  for (let i = 0; i < lines.length; i++) {
    const text = lines[i]
    const located = FILE_LINE.exec(text)
    if (located) {
      const [, path, line, message] = located
      add({ severity: 'error', message: withDetail(message, lines, i), ...at(path, Number(line)) })
      quoted = quoteEnd(lines, i)
      continue
    }
    if (text.includes('no legal \\end found')) {
      add({ severity: 'error', message: 'The document stops before \\end{document}.' })
      continue
    }
    if (text.startsWith('! ')) {
      add({ severity: 'error', message: withDetail(text.slice(2), lines, i), ...at(current(), errorLine(lines, i)) })
      quoted = quoteEnd(lines, i)
      continue
    }
    const warning = WARNING.exec(text)
    if (warning) {
      // A package warning carries on over lines that start with `(package)`.
      let message = warning[1]
      for (let j = i + 1; j < lines.length && /^\([\w-]+\)\s/.test(lines[j]); j++) message += ' ' + lines[j].replace(/^\([\w-]+\)\s+/, '')
      const line = INPUT_LINE.exec(message)
      add({ severity: 'warning', message: message.replace(INPUT_LINE, '').replace(/\s+/g, ' ').trim(), ...(line ? at(current(), Number(line[1])) : {}) })
      continue
    }
    if (i <= quoted) continue
    if (QUOTES_TEXT.test(text)) {
      quoted = i
      while (quoted + 1 < lines.length && quoted < i + 6 && lines[quoted + 1].trim()) quoted++
      continue
    }
    followFiles(text, open)
  }
  // Errors first; each kind in the order TeX met them.
  return [...problems.filter((p) => p.severity === 'error'), ...problems.filter((p) => p.severity === 'warning')]
}

/** Updates `open` with the files a line of the log says TeX opened and closed. */
function followFiles(text: string, open: (string | null)[]) {
  for (let i = 0; i < text.length; i++) {
    if (text[i] === ')') open.pop()
    else if (text[i] === '(') {
      OPENS_FILE.lastIndex = i
      const file = OPENS_FILE.exec(text)
      open.push(file ? (file[1] ?? file[2]) : null)
      if (file) i += file[0].length - 1
    }
  }
}

/**
 * What a compile that came up short may lack: the file or program its errors name and, since TeX
 * stops at the first missing package, every other package the document asks for.
 */
export function wantedFiles(problems: Problem[], source: string): string[] {
  const wanted = new Set<string>()
  let packages = false
  for (const { message } of problems) {
    const file = /File [`']([^']+\.(?:sty|cls|def|fd|ldf))' not found/.exec(message)
    if (file) wanted.add(file[1])
    if (file && /\.(?:sty|cls)$/.test(file[1])) packages = true
    const program = /^Your TeX doesn't have (\w+),/.exec(message)
    if (program) wanted.add(program[1])
  }
  if (packages) {
    const code = source.replace(/(^|[^\\])%.*/gm, '$1')
    for (const [, names] of code.matchAll(/\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}/g)) {
      for (const name of names.split(',')) if (name.trim()) wanted.add(`${name.trim()}.sty`)
    }
  }
  return [...wanted]
}

/** The last line TeX quotes after an error: `l.12 …`, and the rest of that line under it. */
function quoteEnd(lines: string[], i: number) {
  for (let j = i + 1; j < Math.min(lines.length, i + 12); j++) if (/^l\.\d+/.test(lines[j])) return j + 1
  return i
}

/**
 * The line that names a file TeX couldn't find. TeX has often read on by the time it says so: a
 * missing package is reported on the line after its \usepackage. `source` is the file's the problem is in.
 */
export function askingLine(problem: Problem, source: string): number | undefined {
  const missing = /File [`']([^']+)' not found/.exec(problem.message)
  if (!missing || !problem.line || !source) return problem.line
  const name = missing[1].replace(/\.\w+$/, '')
  const lines = source.split('\n', problem.line)
  const asks = new RegExp(`(?<![\\w\\\\-])${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\w-])`)
  for (let n = lines.length; n > Math.max(0, lines.length - 40); n--) {
    if (asks.test(lines[n - 1].replace(/(^|[^\\])%.*/, '$1'))) return n
  }
  return problem.line
}

/** "Undefined control sequence" says which: TeX shows the offending text on the next line. */
function withDetail(message: string, lines: string[], i: number) {
  const next = lines[i + 1] ?? ''
  const shown = /^l\.\d+ (.*)$/.exec(next)
  if (/Undefined control sequence/.test(message) && shown) {
    const command = /\\[A-Za-z@]+$/.exec(shown[1].trimEnd())
    if (command) return `${message.replace(/\.$/, '')}: ${command[0]}`
  }
  return message
}

/** Without -file-line-error's prefix (a fatal error), TeX still prints `l.12 …` after it. */
function errorLine(lines: string[], i: number): number | undefined {
  for (let j = i + 1; j < Math.min(lines.length, i + 12); j++) {
    const at = /^l\.(\d+)/.exec(lines[j])
    if (at) return Number(at[1])
  }
  return undefined
}

export const normalize = (path: string) => path.replace(/\\/g, '/').replace(/^\.\//, '')
export const basename = (path: string) => normalize(path).split('/').pop() ?? path
const samePath = (a: string, b: string) => normalize(a) === normalize(b) || (basename(a) === basename(b) && !normalize(a).includes('/'))
